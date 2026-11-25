#!/usr/bin/env python3
"""Barrido periódico del núcleo: despierta buzones y ejecuta vigilancia.

El despertar lo decide el núcleo una sola vez por buzón (`despertar.despertar`):
mismo bucle, candado por buzón, dedup de anunciados y espera ante ocupada. Así
el kick de `inbox send` y esta pasada comparten las líneas `woke` del log y no
envían dos veces. El adapter solo aporta sus pasos propios (reap, pty):
`wake.sweep` no se llama desde aquí porque volvería a despertar. Con
`inbox/.pausa` con dueño, solo se despierta a ese PM y al PO.
"""
from __future__ import annotations

import json
from pathlib import Path
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import despertar
import costo_fondo
import gestion
import harness
import inbox
import pm_sessions
import proyectos
import roles
import skill_al_dia
import vigilar
import wake_nucleo


# LINEA-CIERRE-LIMPIO punto 3: una línea open sin commits propios sobre main
# (solo sincronizaciones) más vieja que esto es un resto: nadie la reclama.
LINEA_ABANDONADA_DIAS = 3

_RESTOS_AVISO = ".barrido-restos"

# FONDO-UNICO f3: el plugin deja `<buzon>/.correo-<PM>` («hay correo en <buzón>»)
# en vez de lanzar un Python por escritura. Prefijo único, sin carpeta nueva:
# un archivo directo en el buzón no dispara el watcher del plugin (filtro *.md).
MARCA_CORREO = ".correo-"


def _git(project: str, *args: str) -> str | None:
    """`git -C project ...` o None si falla (best-effort: un proyecto roto no tumba el barrido)."""
    import subprocess
    done = subprocess.run(["git", "-C", project, *args], capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else None


def _proyectos_con_lineas(root: str, repo: str) -> list[str]:
    """Proyectos con líneas que vigilar: el del barrido más los del buzón."""
    proyectos: set[str] = set()

    def _es_repo(candidato: str) -> str | None:
        """Candidato a repo git, solo por filesystem (sin procesos).

        Los tests unitarios del barrido corren `barrer()` con repos falsos y el
        protocolo prohibe lanzar procesos reales en ellos: `git rev-parse`
        aquí los ponía en rojo. Un checkout (o worktree) siempre trae `.git`
        como dir o archivo; sin eso no es repo y se ignora.
        """
        try:
            real = os.path.realpath(candidato)
        except (OSError, TypeError):
            return None
        if not isinstance(real, str) or not real:
            return None
        gitdir = os.path.join(real, ".git")
        if os.path.isdir(gitdir) or os.path.isfile(gitdir):
            return real
        return None

    for candidato in [repo]:
        if candidato and _es_repo(candidato):
            proyectos.add(_es_repo(candidato))
    try:
        for e in inbox.launch_records(root):
            project = (e or {}).get("project")
            real = project and _es_repo(project)
            if real:
                proyectos.add(real)
    except Exception:
        pass
    try:
        import glob
        import json
        for path in glob.glob(os.path.join(root, ".lineas", "*.json")):
            try:
                with open(path, encoding="utf-8") as f:
                    project = json.load(f).get("project")
                real = project and _es_repo(project)
                if real:
                    proyectos.add(real)
            except (OSError, ValueError):
                continue
    except Exception:
        pass
    return sorted(proyectos)


def _registros_lineas(root: str) -> dict[str, dict]:
    """Registros `.lineas/*.json` por nombre de línea (cualquier estado)."""
    import glob
    import json
    registros = {}
    try:
        rutas = glob.glob(os.path.join(root, ".lineas", "*.json"))
    except OSError:
        return registros
    for path in sorted(rutas):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict) and datos.get("linea"):
            registros[datos["linea"]] = datos
    return registros


def _commits_propios(project: str, branch: str, main: str) -> list[str]:
    """Subjects propios de la rama sobre main (primera ascendencia, sin sincronizaciones)."""
    log = _git(project, "log", "--first-parent", "--format=%s", f"{main}..{branch}")
    if log is None:
        return []
    return [s for s in log.splitlines() if s and not s.startswith("Sincroniza ")]


def _dias_quieta(root: str, name: str, project: str, branch: str) -> float | None:
    """Días desde la última actividad de la línea (tip de la rama o registro)."""
    import time
    momentos = []
    tip = _git(project, "log", "-1", "--format=%ct", branch)
    if tip is not None:
        try:
            momentos.append(float(tip.splitlines()[0]))
        except (ValueError, IndexError):
            pass
    try:
        momentos.append(os.path.getmtime(os.path.join(root, ".lineas", f"{name}.json")))
    except OSError:
        pass
    return (time.time() - max(momentos)) / 86400 if momentos else None


def restos_de_lineas(root: str, repo: str) -> list[str]:
    """Restos del ciclo de líneas (LINEA-CIERRE-LIMPIO punto 3): ramas `pm/*`
    sin registro; registros closed o discarded con rama o worktree vivos;
    registros open quietos sin commits propios sobre main. Solo detecta: no
    borra nada. Cada línea trae el comando exacto para retirarla a mano.
    """
    dev_worktree = os.path.join(os.path.dirname(os.path.abspath(__file__)), "dev_worktree.py")
    registros = _registros_lineas(root)
    por_rama = {}
    for name, datos in registros.items():
        if datos.get("branch"):
            por_rama[datos["branch"]] = name
    restos = []
    for project in _proyectos_con_lineas(root, repo):
        ramas = _git(project, "branch", "--list", "--format=%(refname:short)", "pm/*")
        if ramas is None:
            continue
        vivas = {r.strip() for r in ramas.splitlines() if r.strip()}
        remotas = _git(project, "branch", "--remotes", "--list", "origin/pm/*")
        remotas_vivas = {r.strip().removeprefix("origin/") for r in (remotas or "").splitlines() if r.strip()}
        main = _git(project, "rev-parse", "--verify", "refs/heads/main")
        for branch in sorted(vivas):
            name = por_rama.get(branch)
            if name is None:
                restos.append(
                    f"rama huerfana {branch} en {project} (sin registro de linea): "
                    f"retirala con `git -C {project} branch -D {branch}` "
                    f"(si esta en un worktree, retiralo primero: `git -C {project} worktree list`)")
                continue
            datos = registros[name]
            estado = datos.get("status", "open")
            if estado in ("closed", "discarded"):
                detalle = []
                if os.path.isdir(datos.get("directory") or ""):
                    detalle.append("worktree vivo")
                if branch in remotas_vivas:
                    detalle.append("rama remota viva")
                else:
                    detalle.append("rama local viva")
                restos.append(
                    f"linea {name} ({estado}) con restos ({', '.join(detalle)}): "
                    f"completa el retiro con `python3 {dev_worktree} linea descartar "
                    f"{root} --linea {name} --motivo \"retiro de restos\"`")
            elif estado == "open" and main is not None:
                if not _commits_propios(project, branch, main):
                    quieta = _dias_quieta(root, name, project, branch)
                    if quieta is not None and quieta > LINEA_ABANDONADA_DIAS:
                        restos.append(
                            f"linea {name} (open) sin commits propios sobre main desde hace "
                            f"{quieta:.0f} dias: descartala con `python3 {dev_worktree} linea "
                            f"descartar {root} --linea {name} --motivo \"linea quieta sin commits propios\"`")
        for name, datos in sorted(registros.items()):
            if datos.get("status") != "open":
                continue
            if (datos.get("branch") or "") in vivas:
                continue
            if datos.get("project") != project and os.path.realpath(datos.get("project") or "") != project:
                continue
            if os.path.isdir(datos.get("directory") or ""):
                continue
            restos.append(
                f"linea {name} (open) sin rama ni worktree: el registro quedo a medias; "
                f"complétalo con `python3 {dev_worktree} linea descartar "
                f"{root} --linea {name} --motivo \"registro sin rama ni worktree\"`")
    return restos


def items_nuevos(vistos: dict, buzon: str, claves: list[str]) -> list[str]:
    """De `claves`, solo las que no estaban en el aviso anterior a `buzón`.

    El dedup pasa a ser por ítem: se guarda la lista actual, no una firma de la
    lista, así un ítem nuevo se nombra sin arrastrar los fijos. Si un ítem
    desaparece, deja de contar como avisado (igual que el dedup de lista).
    """
    actuales = list(dict.fromkeys(claves))
    anteriores = set(vistos.get(buzon) or ())
    nuevos = [c for c in actuales if c not in anteriores]
    vistos[buzon] = actuales
    return nuevos






_TOPE_AVISO_PR = 300  # AVISOS-CORTOS: una línea, con la URL incluida


def _gate_resumen(project: str, pr: int, head: str) -> str:
    """`gate <resultado> <corridos>/<fallidos>/<errores>` de la fila del head.

    Sin fila legible, `gate sin fila`: el aviso nunca inventa un resultado.
    """
    import gestion
    ruta = Path(gestion.raiz_gestion(project), ".sesiones", "gates.jsonl")
    try:
        filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines() if l.strip()]
    except (OSError, ValueError):
        return "gate sin fila"
    nombre = os.path.basename(os.path.abspath(project))
    fila = next((f for f in reversed(filas)
                 if f.get("proyecto") == nombre and f.get("pr") == pr
                 and f.get("sha", f.get("head")) == head and isinstance(f.get("tests"), dict)), None)
    if fila is None:
        return "gate sin fila"
    t = fila["tests"]
    return (f"gate {fila.get('resultado') or '?'} "
            f"{t.get('corridos', 0)}/{t.get('fallidos', 0)}/{t.get('errores', 0)}")


def linea_aviso_pr(entry: dict, data: dict, *, firmas: list[str], reporte: Path | None,
                    decisiones: str | None, atrasada: str | None, token: str, alcance: str,
                    mirar: str | None = None, root: str | None = None) -> str:
    """El cuerpo de la línea; el `[encargo]` lo pone quien llama (AST del gate)."""
    url = f"https://github.com/{data['pr_repo']}/pull/{data['pr']}"
    head = data["pr_head"][:12]
    ticket = entry.get("ticket") or entry["id"].split("--")[0]
    partes = [f"PR #{data['pr']}", head, ticket, f"PM {entry.get('pm') or '?'}",
              _gate_resumen(entry.get("project") or "", data["pr"], data["pr_head"]),
              f"firma {'+'.join(firmas)}", alcance, f"ver reporte {reporte or '?'}", url]
    if decisiones:
        partes.append(f"{'Decisiones fuera del ticket' if mirar else 'decisiones'}: {decisiones}")
    if atrasada:
        partes.append(atrasada)
    if mirar:  # heredado: conserva las tres citas, sin tope de 300
        partes[:0] = ["PR listo para revisión:"]
        partes.append(f"Qué mirar con sesión: {mirar}")
        if root is not None:
            partes.append(f"Preview: python3 {Path(__file__).resolve()} preview {root} --pr {data['pr']}")
    partes.append(token)
    texto = " ".join(partes)
    if not mirar:
        for viejo, nuevo in ((f" {alcance}", ""),
                             (str(reporte), reporte.name) if reporte else ("\0", "\0"),
                             (f" decisiones: {decisiones}", ""), (head, head[:7])):
            if len(texto) > _TOPE_AVISO_PR:
                texto = texto.replace(viejo, nuevo, 1)
        if len(texto) > _TOPE_AVISO_PR:
            cola = f"{url} {token}"
            texto = texto[:max(0, _TOPE_AVISO_PR - len(cola) - 1)].rstrip() + " " + cola
    return texto[:_TOPE_AVISO_PR] if not mirar else texto


def _avisar_restos(root: str, repo: str) -> list[str]:
    """Avisa al PO solo de los restos de líneas nuevos desde el aviso anterior.

    El barrido corre cada 2 min: sin dedup por ítem, el mismo aviso llegaría
    cientos de veces y uno nuevo arrastraría todos los fijos. La marca guarda
    la lista anterior por buzón (`items_nuevos`), no el texto completo.
    """
    restos = restos_de_lineas(root, repo)
    marca = os.path.join(root, _RESTOS_AVISO)
    buzon = roles.po(root)
    vistos: dict = {}
    try:
        with open(marca, encoding="utf-8") as f:
            datos = json.loads(f.read())
        if isinstance(datos, dict):
            vistos = datos
    except (OSError, ValueError):
        pass
    nuevos = items_nuevos(vistos, buzon, restos)
    try:
        if restos:
            with open(marca, "w", encoding="utf-8") as f:
                json.dump(vistos, f)
        elif os.path.isfile(marca):
            os.remove(marca)
    except OSError:
        pass
    if not nuevos:
        return []
    texto = ("[aviso] restos del ciclo de lineas (no se borra solo):\n"
             + "\n".join(f"- {r}" for r in nuevos))
    inbox.send(root, buzon, "barrido", texto)
    return restos


def _sincronizar_skill(root: str) -> list[str]:
    """SKILL-SIGUE-MAIN: una sola vez por pasada, best-effort, con línea en el log.

    Sin buzón real no hay avisos que dedup ni sesiones que despertar: los
    candados con roots falsos no lanzan git (protocolo-tests M-49).
    """
    if not os.path.isdir(root):
        return []
    try:
        aviso = skill_al_dia.sincronizar(raiz_buzon=root)
    except Exception as exc:
        aviso = "falló: %s" % exc
    return [f"skill-al-dia: {aviso}"] if aviso else []


def _commitear_pendiente(repo: str) -> list[str]:
    """GESTION-COMMITEADA: una pasada deja la gestión sin cambios sin commitear.

    Best-effort: el barrido nunca se cae por un commit fallido (`commitear` ya
    dejó la línea en el log). Con un repo falso de tests no hay `.git` y no se
    lanza ningún proceso.
    """
    try:
        gr = gestion.raiz_gestion(repo)
        rutas = gestion.pendientes(gr)
    except Exception:
        return []
    if not rutas:
        return []
    sha = gestion.commitear(gr, rutas,
                            f"gestion: snapshot del barrido ({len(rutas)} rutas)")
    if sha:
        return [f"gestion: {len(rutas)} rutas commiteadas en {sha[:8]}"]
    return ["gestion: commit pendiente sin lograr (ver inbox/commitear.log)"]


def marcas_correo(root: str) -> list[str]:
    """Buzones marcados por el plugin: `os.listdir`, sin procesos (FONDO-SUB10)."""
    try:
        nombres = os.listdir(root)
    except OSError:
        return []
    return sorted(n[len(MARCA_CORREO):] for n in nombres
                  if n.startswith(MARCA_CORREO) and len(n) > len(MARCA_CORREO))


def atender_marcas_correo(root: str) -> list[str]:
    """Atiende en la vuelta barata las marcas «hay correo en <buzón>».

    Sin marca cuesta un `listdir` y 0 procesos (meta FONDO-SUB10: decidir no
    hacer nada < 10 ms). Con marca, aplica la misma regla barata que el resto
    del fondo (`despertar.debe_despertar`) antes de despertar **en este
    proceso**: sin sesión o sin no-leídos no se lanza nada. La marca se consume
    siempre, así una marca vieja no se reintenta en cada vuelta. Best-effort:
    un buzón roto no tumba la vuelta ni el drenaje del gate.
    """
    atendidas = []
    for buzon in marcas_correo(root):
        marca = os.path.join(root, MARCA_CORREO + buzon)
        try:
            if despertar.debe_despertar(root, buzon):
                despertar.despertar(root, buzon)
                atendidas.append(buzon)
        except (Exception, SystemExit):
            pass
        finally:
            try:
                os.remove(marca)
            except OSError:
                pass
    return atendidas


def barrer(repo: str) -> list[str]:
    repo = wake_nucleo.repo_arg(repo)
    root = wake_nucleo.mailbox_root(repo)
    adapters = os.path.abspath(os.path.join(os.path.dirname(__file__), "../adapters"))
    registros = pm_sessions.registry(root)
    pausa = inbox.pause(root)
    permitidos = None if pausa is None else (
        {pausa["owner"], roles.po(root)} if pausa["owner"] else {roles.po(root)})

    por_harness: dict[str, list[str]] = {}
    for pm, entry in registros.items():
        if not isinstance(entry, dict) or not entry.get("id") or entry.get("creating"):
            continue
        # El núcleo no nombra ningún harness: solo enruta lo que el registro dice.
        nombre = entry.get("harness")
        if not nombre:
            continue
        por_harness.setdefault(nombre, []).append(pm)

    salidas = _sincronizar_skill(root)  # una vez por pasada, no por proyecto
    for nombre, buzones in sorted(por_harness.items()):
        modulo = harness.cargar(adapters, nombre)
        h = modulo.crear(root)
        for pm in buzones:
            if permitidos is not None and pm not in permitidos:
                continue
            if not any(m.unread for m in inbox.messages(root, pm)):
                continue
            _rc, linea = despertar.despertar(root, pm)
            if linea is not None:
                salidas.append(linea)
        propios = getattr(modulo, "propios_barrido", lambda _repo: ())(repo)
        vigilar.ciclo(h, root, propios=propios)
    # FONDO-UNICO f3: las marcas del plugin se atienden aquí, en la misma
    # vuelta barata, sin lanzar Python por cada escritura de buzón.
    atendidas = atender_marcas_correo(root)
    if atendidas:
        salidas.append("correo: " + ", ".join(atendidas))
    salidas.extend(f"restos: {r}" for r in _avisar_restos(root, repo))
    # GESTION-COMMITEADA: al final de la pasada, después de todos los escritos.
    salidas.extend(_commitear_pendiente(repo))
    return salidas


def marcar_barrido(repo: str, casa: str | None = None) -> None:
    """Esta pasada barrió el proyecto: cuenta para el candado sin-barrido.

    Best-effort: un error al escribir el estado nunca tumba el barrido.
    """
    try:
        turno = proyectos.turno_actual(casa)
        proyectos.marcar(repo, turno=max(turno, 0), casa=casa)
    except Exception:
        pass


# FONDO-RECARGA: foto del HEAD de la skill instalada al arrancar el proceso. La
# fija `main` una sola vez; cada pasada la compara con el HEAD actual y, si el
# código cambió, se re-ejecuta antes de cualquier trabajo. Un solo punto: al
# comienzo de la pasada, nunca a mitad de un gate.
_HEAD_SKILL_ARRANQUE: str | None = None


def _head_skill_instalada() -> str | None:
    """HEAD de la skill instalada en este instante; None si no se puede leer."""
    try:
        return skill_al_dia._corre(skill_al_dia._skill_dir(), "rev-parse", "HEAD")
    except Exception:
        return None


def _recargar_si_cambio_la_skill() -> bool:
    """Al comienzo de una pasada, re-ejecuta el proceso si la skill cambió.

    `os.execv` con los mismos argumentos: el proceso nuevo carga el código
    nuevo desde cero (sin recargar módulos uno por uno). Devuelve True si mandó
    re-ejecutar; en producción execv no vuelve. Sin foto de arranque (llamada
    directa a la pasada, no el job del fondo) no comprueba nada.
    """
    if _HEAD_SKILL_ARRANQUE is None:
        return False
    actual = _head_skill_instalada()
    if actual is None or actual == _HEAD_SKILL_ARRANQUE:
        return False
    os.execv(sys.executable, [sys.executable, *sys.argv])
    return True


def barrer_fondo(casa: str | None = None) -> list[str]:
    """Una vuelta del job único: barre y drena el gate de todo lo registrado.

    Por proyecto decide barato (lo mismo que `barrer`: solo despierta
    buzones con no-leídos) y anota la vuelta que lo barrió (candado
    «sin barrido en N vueltas»). M-204: registra `hizo` por proyecto en
    `costo-fondo.jsonl` (best-effort, nunca tumba la vuelta). Fase 2: al final
    drena en este mismo proceso la cola del gate de cada gestion registrada,
    sin workers por gestion, con el tope global `gate_concurrencia` (un solo
    drenador, una gestion detras de otra). Fase 3: en la misma pasada atiende
    las marcas `.correo-<PM>` del plugin, sin Python por escritura de buzón.
    Sin liderazgo de máquina, sale sin barrer dos veces (dos jobs a la vez).
    """
    # FONDO-RECARGA: primer acto de la pasada, antes de cualquier trabajo. Si la
    # skill cambió desde el arranque, execv reemplaza este proceso (no vuelve).
    _recargar_si_cambio_la_skill()
    import barrido_lider
    if not barrido_lider.soy_lider_fondo():
        return ["no es líder del fondo, se omite esta vuelta"]
    turno = proyectos.avanzar_turno(casa=casa)
    salidas = []
    registrados = proyectos.lista(casa=casa)
    if not registrados:
        return [f"vuelta {turno}: sin proyectos registrados"]
    for entry in registrados:
        repo = entry.get("repo", "")
        if not repo or not os.path.isdir(os.path.join(repo, ".git")):
            salidas.append(f"{repo or '?'}: sin repo, se salta")
            continue
        t0 = costo_fondo.ahora_ms()
        try:
            hechos = barrer(repo)
        except (Exception, SystemExit) as exc:
            try:
                costo_fondo.anotar("sweep", wake_nucleo.mailbox_root(repo),
                                   t0, "error")
            except (Exception, SystemExit):
                pass
            salidas.append(f"{repo}: error ({exc})")
            continue
        proyectos.marcar(repo, turno=turno, casa=casa)
        try:
            costo_fondo.anotar("sweep", wake_nucleo.mailbox_root(repo),
                               t0, "hizo")
        except (Exception, SystemExit):
            pass
        salidas.append(f"{repo}: " + ("; ".join(hechos) if hechos else "sin novedades"))
    # Fase 2: el proceso único drena el gate de cada gestion registrada. No se
    # lanza ningun worker: `gate_cola.drenar` corre en este proceso, una gestion
    # detras de otra, con `gate_concurrencia` como tope global. Best-effort: una
    # gestion rota no tumba la vuelta ni el drenaje de las demas.
    import gate_cola
    drenados = gate_cola.drenar(proyectos.gestiones(casa=casa))
    salidas.append(f"gate: {len(drenados)} drenados")
    return salidas


def main(argv: list[str] | None = None) -> int:
    global _HEAD_SKILL_ARRANQUE
    argv = sys.argv[1:] if argv is None else argv
    if argv == ["--fondo"]:
        _HEAD_SKILL_ARRANQUE = _head_skill_instalada()  # foto al arrancar el job
        print("\n".join(barrer_fondo()) or "sin proyectos registrados")
        return 0
    if len(argv) != 1:
        print("uso: barrido.py [--fondo | <repo>]", file=sys.stderr)
        return 2
    print("\n".join(barrer(argv[0])) or "sin buzones con mensajes sin leer")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

# Guard del reap incremental. Vive aqui y no en wake.py porque el puerto
# opencode carga su propia instancia de wake.py: las dos comparten este modulo
# (importado por nombre), así que la restricción de lectura llega al
# `find_all_sessions` que usa `h.sesiones()` en producción.
CANDIDATAS_REAP: dict = {}


def avisar_reap_lento(root, duracion_s, umbral_s, buzon=None, send=None):
    """Avisa al PO si la pasada tardo mas del umbral; sino no escribe nada.

    `send(root, roles.po(root), "barrido", texto)` es el unico efecto. Retorna el texto
    del aviso, o None cuando la pasada esta dentro del umbral.
    """
    if duracion_s <= umbral_s:
        return None
    destino = buzon or root
    texto = (f"[bloqueo] reap de {destino} tardo {duracion_s:.0f} s "
             f"(umbral {umbral_s:g} s): la maquina quedo al 100% de CPU. "
             f"Revisa <gestion>/.sesiones/reap.jsonl antes de bajar el intervalo a 60 s.")
    (send or inbox.send)(root, roles.po(root), "barrido", texto)
    return texto
