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

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import despertar
import costo_fondo
import harness
import inbox
import pm_sessions
import proyectos
import vigilar
import wake_nucleo


def _gestiones_de(root: str) -> list:
    """Gestiones con cola de gates que este barrido debe mantener viva.

    El padre del buzon (disposicion prod: <gestion>/inbox) mas la gestion de
    cada proyecto con lanzamiento registrado. Best-effort: lo irresoluble se
    salta sin ruido.
    """
    vistas = set()
    try:
        padre = os.path.dirname(os.path.abspath(root))
        if os.path.isdir(os.path.join(padre, ".sesiones")):
            vistas.add(padre)
    except OSError:
        pass
    try:
        for e in inbox.launch_records(root):
            project = (e or {}).get("project")
            if not project:
                continue
            try:
                import gestion
                vistas.add(gestion.raiz_gestion(project))
            except Exception:
                continue
    except Exception:
        pass
    return sorted(vistas)


def _asegurar_gates(root: str) -> list[str]:
    """GATE-COLA disposicion 7: el barrido asegura el worker vivo (un solo dueno).

    Best-effort: si no se puede asegurar, una linea lo dice (los gates quedan
    en espera hasta el proximo barrido).
    """
    import gate_cola
    salidas = []
    for gestion in _gestiones_de(root):
        try:
            estado = gate_cola.asegurar(gestion)
        except Exception as exc:
            salidas.append(f"cola-gates: sin worker en {gestion} ({exc})")
            continue
        if estado == "arrancado":
            salidas.append(f"cola-gates: worker arrancado en {gestion}")
    return salidas


# LINEA-CIERRE-LIMPIO punto 3: una línea open sin commits propios sobre main
# (solo sincronizaciones) más vieja que esto es un resto: nadie la reclama.
LINEA_ABANDONADA_DIAS = 3

_RESTOS_AVISO = ".barrido-restos"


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
        ramas = _git(project, "branch", "--list", "pm/*")
        if ramas is None:
            continue
        vivas = {r.strip().removeprefix("* ").strip() for r in ramas.splitlines() if r.strip()}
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


def _avisar_restos(root: str, repo: str) -> list[str]:
    """Avisa al PO con los restos de líneas, una sola vez por conjunto.

    El barrido corre cada 2 min: sin firma, el mismo aviso llegaría cientos de
    veces. Solo se re-avisa cuando la lista cambia (igual que `[oportunidades]`
    con `.check-estado.json`).
    """
    restos = restos_de_lineas(root, repo)
    marca = os.path.join(root, _RESTOS_AVISO)
    texto = "[aviso] restos del ciclo de lineas (no se borra solo):\n" + "\n".join(f"- {r}" for r in restos) if restos else ""
    try:
        previo = open(marca, encoding="utf-8").read()
    except OSError:
        previo = None
    if texto == (previo or ""):
        return []
    try:
        if texto:
            with open(marca, "w", encoding="utf-8") as f:
                f.write(texto)
        elif previo is not None:
            os.remove(marca)
    except OSError:
        pass
    if not restos:
        return []
    inbox.send(root, "PO", "barrido", texto)
    return restos


def barrer(repo: str) -> list[str]:
    repo = wake_nucleo.repo_arg(repo)
    root = wake_nucleo.mailbox_root(repo)
    adapters = os.path.abspath(os.path.join(os.path.dirname(__file__), "../adapters"))
    registros = pm_sessions.registry(root)
    pausa = inbox.pause(root)
    permitidos = None if pausa is None else (
        {pausa["owner"], "PO"} if pausa["owner"] else {"PO"})

    por_harness: dict[str, list[str]] = {}
    for pm, entry in registros.items():
        if not isinstance(entry, dict) or not entry.get("id") or entry.get("creating"):
            continue
        # El núcleo no nombra ningún harness: solo enruta lo que el registro dice.
        nombre = entry.get("harness")
        if not nombre:
            continue
        por_harness.setdefault(nombre, []).append(pm)

    salidas = []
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
    salidas.extend(_asegurar_gates(root))
    salidas.extend(f"restos: {r}" for r in _avisar_restos(root, repo))
    return salidas


def barrer_fondo(casa: str | None = None) -> list[str]:
    """Una vuelta del job único: barre todos los proyectos registrados.

    Por proyecto decide barato (lo mismo que `barrer`: solo despierta
    buzones con no-leídos) y anota la vuelta que lo barrió (candado
    «sin barrido en N vueltas»). M-204: registra `hizo` por proyecto en
    `costo-fondo.jsonl` (best-effort, nunca tumba la vuelta). Sin liderazgo de máquina, sale sin
    barrer dos veces (dos jobs cargados a la vez).
    """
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
    return salidas


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv == ["--fondo"]:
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

    `send(root, "PO", "barrido", texto)` es el unico efecto. Retorna el texto
    del aviso, o None cuando la pasada esta dentro del umbral.
    """
    if duracion_s <= umbral_s:
        return None
    destino = buzon or root
    texto = (f"[bloqueo] reap de {destino} tardo {duracion_s:.0f} s "
             f"(umbral {umbral_s:g} s): la maquina quedo al 100% de CPU. "
             f"Revisa <gestion>/.sesiones/reap.jsonl antes de bajar el intervalo a 60 s.")
    (send or inbox.send)(root, "PO", "barrido", texto)
    return texto
