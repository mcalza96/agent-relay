#!/usr/bin/env python3
"""Gate de verificación (candado, rojo-sin-fix, selección incremental)."""
from __future__ import annotations

from pathlib import Path
from datetime import datetime, timedelta
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from .nucleo import _ancestor, _commit, _link_modules, git
from .origen import _registrar_gate  # re-export: cierre.py y registro.py lo importan de aquí
from .fallos import _RAN_RE, _RESUMEN_RE, _fallos_unittest  # re-export: cierre.py lo importa de aquí
from .rojo import (_correr_rojo_sin_fix, _m_p_compartidos, _responde_cache_rojo, _soltar_candado_rojo,  # re-export: los tests usan dw_gate.*
                   _tomar_candado_rojo, _veredicto_rojo_reutilizable)


GATE_LOCK = "/private/tmp/verificar-commit.lock"
ENTORNO_SUITE = ("PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE")
# Only stable execution context crosses into the suite.
# Management, harness and test controls stay outside this allowlist.
# The incremental selector injects its import path as an explicit argument.
# The gate-cola turno mark and lock directory are explicit runtime values too.
# Keep the allowlist closed when adding test-specific controls.


# DREAM-UMBRALES §0 (dueño, M-189): el gate deja una fila por corrida en
# `<gestion>/.sesiones/gates.jsonl` (NUNCA en metricas.jsonl: dream la lee por
# posición y cada fila es una sesión; mezclar tipos rompe `_agregar` y el cursor).
GATES = "gates.jsonl"

# GATE-SALIDA-POR-HILO R2: e937d03 (15:37:17-03:00) dejó de mezclar la salida
# entre hilos. Una completa anterior al fix con el intervalo cruzado puede tener
# el conteo de otra suite; no sirve de caché ni por árbol ni por sin-regate.
VERDE_CORTE_FIX = "2026-11-25T15:37:17-03:00"


def _intervalo_gate(fila: dict):
    """[inicio, inicio + duracion_s] de una fila, o None si no se puede calcular."""
    inicio, dur = fila.get("inicio"), fila.get("duracion_s")
    if not inicio or dur is None:
        return None
    try:
        a = datetime.fromisoformat(inicio)
        return a, a + timedelta(seconds=float(dur))
    except (ValueError, TypeError, OverflowError):
        return None


def _cruza_completa_pre_fix(fila: dict) -> bool:
    """¿La fila es completa anterior al fix y cruza el intervalo de otra completa?

    Lee gates.jsonl (ruta que la fila conoce); nunca lo reescribe. La propia
    corrida se excluye por sha + inicio.
    """
    intervalo = _intervalo_gate(fila)
    if intervalo is None or fila.get("modo") != "completa":
        return False
    try:
        if intervalo[0] >= datetime.fromisoformat(VERDE_CORTE_FIX):
            return False
    except ValueError:
        return False
    gestion_dir = fila.get("gestion")
    if not gestion_dir:
        return False
    try:
        with open(os.path.join(gestion_dir, ".sesiones", GATES), encoding="utf-8") as f:
            filas = [f for f in (json.loads(l) for l in f if l.strip())
                     if isinstance(f, dict) and f.get("modo") == "completa"]
    except (OSError, ValueError):
        return False
    a, b = intervalo
    for otra in filas:
        if (otra.get("sha") == fila.get("sha")
                and otra.get("inicio") == fila.get("inicio")):
            continue
        otro_iv = _intervalo_gate(otra)
        if otro_iv and a <= otro_iv[1] and otro_iv[0] <= b:
            return True
    return False


def verde(fila: dict, *, exige_conteo: bool = True) -> bool:
    """Único predicado de verde; una completa sin conteo no sirve de caché (M-566).

    GATE-SALIDA-POR-HILO R2: tampoco sirve una completa anterior al fix cuyo
    intervalo se cruza con otra completa (el conteo pudo venir de esa suite).
    """
    return (fila.get("resultado") in ("ok", "ok-incremental") and bool(fila.get("sha"))
            and not (exige_conteo and fila.get("modo", "completa") == "completa"
                     and "tests" in fila and fila["tests"] is None)
            and not _cruza_completa_pre_fix(fila))


def _gate_sabe_contar(project: str) -> bool:
    """Decisión B (M-566): solo `_forma_descubrimiento` unittest sabe contar."""
    import gestion
    return _forma_descubrimiento(gestion.gate(project)) is not None


def _filas_gate(project: str) -> list:
    """Filas del proyecto en gates.jsonl; único lector (solo lectura)."""
    import gestion
    nombre = os.path.basename(os.path.abspath(project))
    raiz = gestion.raiz_gestion(project)
    ruta = os.path.join(raiz, ".sesiones", GATES)
    try:
        with open(ruta, encoding="utf-8") as f:
            filas = [f for f in (json.loads(l) for l in f if l.strip())
                     if isinstance(f, dict) and f.get("proyecto") == nombre]
        for fila in filas:
            fila.setdefault("gestion", raiz)  # en memoria: gates.jsonl no se reescribe
        return filas
    except (OSError, ValueError):
        return []


def _guardar_log(project: str, fila: dict, salida: str) -> None:
    """Toda corrida deja su salida en gate-logs/<sha12>.log; la fila la cita solo en rojo/tope."""
    if not salida:
        return
    import gestion
    sha = (fila.get("sha") or "sin-sha")[:12]
    base = os.path.join(gestion.raiz_gestion(project), ".sesiones", "gate-logs")
    try:
        os.makedirs(base, exist_ok=True)
        ruta = os.path.join(base, f"{sha}.log")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(salida)
    except Exception as exc:
        print(f"aviso: no se pudo guardar el log del gate: {exc}", file=sys.stderr)
        return
    if fila.get("resultado") not in ("rojo", "tope"): return  # el log queda; la fila verde no lo cita
    fila["log"] = ruta
    tests = fila.get("tests")
    if tests is None:
        if _RAN_RE.search(salida) or _RESUMEN_RE.search(salida):
            fila.setdefault("motivo", "conteo-ambiguo")
    elif (fila["resultado"] == "rojo" and not tests.get("fallidos")
            and not tests.get("errores") and re.search(r"^FAILED\b", salida, re.MULTILINE)):
        fila["tests"] = None  # el 0/0 no es del mismo flujo que ese FAILED
        fila.setdefault("motivo", "conteo-ambiguo")


_guardar_log_rojo = _guardar_log


def _detalle_rechazo(codigo: int, fallos: list | None, incremental: bool) -> str:
    nombre = "gate incremental rechazado" if incremental else "gate rechazado"
    detalle = f"{nombre} ({codigo}); se conserva el worktree"
    return detalle + ("; tests fallidos: " + ", ".join(str(f) for f in fallos[:3]) if fallos else "")


def _candado_ruta() -> str:
    return os.environ.get("VERIFICAR_COMMIT_LOCK_DIR", GATE_LOCK)


def _tomar_candado() -> None:
    """Candado global de máquina (mkdir atómico), el mismo de verificar-commit.sh."""
    from pid_vivo import pid_vivo
    lock = _candado_ruta()
    pid_path = os.path.join(lock, "pid")
    while True:
        try:
            os.mkdir(lock)
            try:
                with open(pid_path, "w", encoding="utf-8") as f:
                    f.write(str(os.getpid()))
            except OSError:
                pass
            return
        except FileExistsError:
            pass
        try:
            with open(pid_path, encoding="utf-8") as f:
                dueno = int(f.read().strip())
        except (OSError, ValueError):
            dueno = 0
        if dueno == os.getpid():
            return
        if not dueno:
            # Candado ajeno recién nacido (aún sin PID): se espera sin borrarlo.
            time.sleep(2)
            continue
        if not pid_vivo(dueno):
            # Huérfano: se recupera solo, como verificar-commit.sh.
            try:
                os.remove(pid_path)
            except OSError:
                pass
            try:
                os.rmdir(lock)
            except OSError:
                pass
            continue
        time.sleep(5)


def _soltar_candado() -> None:
    lock = _candado_ruta()
    pid_path = os.path.join(lock, "pid")
    try:
        with open(pid_path, encoding="utf-8") as f:
            propio = f.read().strip() == str(os.getpid())
    except (OSError, ValueError):
        propio = False
    if propio:
        try:
            os.remove(pid_path)
        except OSError:
            pass
    try:
        os.rmdir(lock)
    except OSError:
        pass


class TopeExcedido(ValueError):
    """El gate no terminó antes del tope: ya está muerto y el gate queda rojo."""


def _tope_gate(project: str) -> int:
    """Tope del gate en segundos: `gate_tope_s` de umbrales (900 por defecto).

    Única lectura: `_verificar_gate` y `_correr_en_temporal` pasan por aquí;
    el parcial del proyecto (`<gestion>/umbrales.json`) lo ajusta."""
    import umbrales
    return umbrales.leer(project)["gate_tope_s"]


def _correr_con_tope(args: list, cwd: str, env: dict | None, tope: int) -> tuple:
    """Corre `args` con tope en segundos; devuelve (código, salida combinada).

    Pasado el tope mata el process group completo (start_new_session + killpg, sin
    huérfanos) y lanza TopeExcedido con la cola del log, para que el gate quede rojo."""
    proc = subprocess.Popen(args, cwd=cwd, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, errors="replace",
                            start_new_session=True)
    try:
        salida, _ = proc.communicate(timeout=tope)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            salida, _ = proc.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            # Un hijo en sesión propia (setsid) hereda el stdout y killpg no lo
            # alcanza: esperar el EOF colgaría el gate. Se descarta la parcial,
            # se cosecha el sh ya muerto (poll no bloquea) y se cierra el pipe.
            salida = ""
            proc.poll()
            try:
                proc.stdout.close()
            except OSError:
                pass
        cola = "\n".join((salida or "").splitlines()[-20:])
        raise TopeExcedido(f"gate excedio el tope de {tope} s; probable test colgado"
                           + (f"\n{cola}" if cola else ""))
    return proc.returncode, salida or ""


def _verdes(project: str, tree: str, marcar: bool = False, *, git=None) -> bool:
    """Caché por árbol con el mismo `verde` que la vía sin regate."""
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    ruta = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    en_arbol = ruta.is_file() and tree in ruta.read_text().split()
    if en_arbol:
        exige, propias = _gate_sabe_contar(project), [f for f in _filas_gate(project) if f.get("tree") == tree]
        if propias and not any(verde(f, exige_conteo=exige) for f in propias):
            en_arbol = False
    if marcar and not en_arbol:
        with ruta.open("a") as f:
            f.write(tree + "\n")
    return en_arbol


def gate(project: str, sha: str, ticket: str | None = None, pr: int | None = None, *,
         etapa: str | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
         motivo: str | None = None) -> str:
    """Veredicto del gate sobre el SHA exacto; verde retorna el SHA, rojo es ValueError.

    `motivo` deja constancia en la fila de por qué se corrió la completa.

    Con `gate = "<comando>"` en .scrum.toml corre el comando con `sh -c` en un
    worktree temporal limpio de ese SHA (con node_modules enlazados) y lo retira
    siempre. Sin `gate` corre `scripts/verificar-commit.sh <sha>` en el
    checkout principal, igual que hoy.

    GATE-COLA: la concurrencia la pone la cola visible (el worker corre un pedido a la
    vez por defecto); el gate ya no pide cupo. `espera` es lo esperado en la cola.

    DREAM-UMBRALES §0: cada corrida que corre deja 1 fila en `<gestion>/.sesiones/gates.jsonl` (`inicio`, `proyecto`, `ticket`, `pr`,
    `sha` del head gateado, `gate_base` (G: merge-base del main pedido con `sha`,
    MERGE-SIN-REGATE / GATE-BASE-REAL), `tree`, `fallos` (FAIL/ERROR o módulos
    si hay JUnit; [] si verde; None si no se identificaron), `clase` (GATE-COLA: prioridad en la cola),
    `espera_s`, `duracion_s`, `resultado` ok|rojo|tope, `carga_1m` al partir).
    `espera_s` es lo esperado en la cola y `duracion_s` la corrida sola (QTEST-6 paso 7: antes la duración incluía la espera).
    El registro es best-effort (ver `_registrar_gate`); con caché verde no corre la suite
    y, si recibe `etapa`, deja fila `cache` (cubre a la entrega).
    MERGE-ETAPAS: `etapa` (p. ej. "fusionado") marca la fila del gate que corre
    dentro de mergear, sin cambiar el veredicto.
    Punto 6: las incrementales (`ok-incremental`, etapa "incremental") no marcan
    la caché verde ni sirven de base: solo la completa pasó en este árbol.
    """
    tip = _commit(project, sha)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    # GATE-BASE-REAL: anota el main que el árbol probado contiene, no el tip del momento.
    base = gate_base or ("refs/remotes/origin/main" if etapa == "entrega" else None)
    if base:
        gate_base = git(project, "merge-base", base, tip)
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr, "clase": clase, "sha": tip, "tree": tree,
            **({"etapa": etapa} if etapa else {}),
            **({"gate_base": gate_base} if gate_base else {}),
            **({"motivo": motivo} if motivo else {})}
    if _verdes(project, tree):
        # Sin etapa no se audita: 0 filas nuevas. Con etapa (entrega sobre un
        # árbol que ya pasó la completa) deja la fila `cache`.
        if etapa is not None:
            fila.update(resultado="cache", fallos=[], espera_s=0, duracion_s=0,
                        carga_1m=_carga_1m(), modo="completa", tests=None)
            _registrar_gate(project, fila)
        return tip  # mismo árbol ya verde: no se recompila
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado, fallos, politica, salida, fases = "rojo", None, None, "", {}
    try:
        try:
            codigo, politica, salida = _verificar_gate(project, tip, fases=fases)
        except TopeExcedido:
            resultado = "tope"
            raise
        if salida:
            sys.stdout.write(salida)
        if codigo:
            resultado = "rojo"
            fallos = _fallos_unittest(salida)
            raise ValueError(_detalle_rechazo(codigo, fallos, incremental=False))
        # Decisión B (M-566): solo quien sabe contar se rechaza por no contar.
        if _gate_sabe_contar(project) and _conteo_unittest(salida) is None:
            causa = "salida vacía del gate" if not salida else "no se pudo leer el conteo de tests de la salida"
            repetido = any(f.get("resultado") == "sin-conteo" and f.get("tree") == tree
                           for f in _filas_gate(project))
            prefijo = f"{fila['motivo']}; " if fila.get("motivo") else ""
            fila["motivo"] = prefijo + ("sin-conteo-repetido: " if repetido else "sin-conteo: ") + causa
            resultado = "rojo" if repetido else "sin-conteo"
            raise ValueError(f"gate sin conteo de tests: {causa}"
                             + ("; segunda vez sobre el mismo árbol" if repetido else "; se re-encola una vez"))
        resultado = "ok"
        fallos = []
    finally:
        total = time.monotonic() - t0
        fila.update(fallos=fallos, espera_s=round(espera, 2), duracion_s=round(total, 2),
                    resultado=resultado, carga_1m=carga, modo="completa", **({"fases": fases} if fases else {}))
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
            fila["avisos"] = avisos
        _anotar_conteo(fila, salida)
        _guardar_log(project, fila, salida)
        _registrar_gate(project, fila)
        if resultado == "sin-conteo":
            import gestion, gate_cola
            gest = gestion.raiz_gestion(project)
            for pedido in gate_cola._leer(gest):
                if (pedido.get("sha") == sha and pedido.get("estado") in gate_cola.VIVOS
                        and not pedido.get("reencolado")):
                    try:
                        gate_cola._reencolar(gest, pedido)
                    except OSError as exc:
                        print(f"aviso: no se pudo re-encolar el gate sin conteo: {exc}", file=sys.stderr)
                    break
    _verdes(project, tree, marcar=verde(fila, exige_conteo=_gate_sabe_contar(project)))
    return tip


def _verificar_gate(project: str, tip: str, fases=None):
    """(codigo, politica, salida): corre el gate y devuelve la salida combinada.

    No lanza por rojo (codigo != 0; el llamador decide con `fallos`); el
    TopeExcedido se propaga (el gate queda rojo por tope). Punto 6: la salida
    vuelve para identificar los módulos que fallaron (antes se imprimía y se
    perdía); `gate()` la reemite tal cual por stdout. GATE-SALIDA-POR-HILO: la
    salida se toma del valor devuelto, nunca de un `redirect_stdout` de proceso
    (dos gates en hilos se pisaban el `sys.stdout`).
    """
    import gestion, frontera  # import perezoso: el puente vive en frontera.py
    tope = _tope_gate(project)
    comando = gestion.gate(project)
    if comando is None:
        verifier = Path(project) / "scripts/verificar-commit.sh"
        if not verifier.is_file():
            raise ValueError('sin gate para el proyecto: declara gate = "<comando>" en .scrum.toml '
                             "o agrega scripts/verificar-commit.sh")
        codigo, salida = _correr_con_tope(["bash", str(verifier), tip], project, None, tope)
        politica = None
    else:
        codigo, salida, politica = _correr_en_temporal(
            project, tip, comando, tope=tope, extra_env=frontera.entorno_duraciones(project),
            despues=lambda temporal: _politica_tests(project, temporal), fases=fases)
    return codigo, politica, salida


def _conteo_unittest(salida: str) -> dict | None:
    """{corridos, fallidos, errores, saltados} de la principal: la `Ran N` mayor
    con su resumen en el mismo flujo (Ran intercalada = sin conteo)."""
    ran = list(_RAN_RE.finditer(salida or ""))
    if not ran:
        return None
    principal = max(ran, key=lambda m: int(m.group(1)))
    resumen = _RESUMEN_RE.search(salida, principal.end())
    if resumen is None or _RAN_RE.search(salida, principal.end(), resumen.start()):
        return None  # anidada intercalada: el resumen no es del mismo flujo
    cuentas = dict(re.findall(r"(\w+)=(\d+)", resumen.group(1) or ""))
    return {"corridos": int(principal.group(1)), "fallidos": int(cuentas.get("failures", 0)),
            "errores": int(cuentas.get("errors", 0)), "saltados": int(cuentas.get("skipped", 0))}


def _anotar_conteo(fila: dict, salida: str) -> None:
    """Agrega `tests` (conteo de la principal); la causa del sin-conteo va en `motivo`."""
    fila["tests"] = _conteo_unittest(salida)
    if fila["tests"] is None and salida:
        fila.setdefault("avisos", []).append("no se pudo leer el conteo de tests de la salida")


def _forma_descubrimiento(comando: str | None) -> tuple | None:
    """(python, banderas, dir_s) si el gate es discovery plano reescribible.

    Solo `python -m unittest discover -s DIR` (con banderas `-q`/`-v`/`-f`/`-b`)
    se reescribe a `python -m unittest mod...`. Cualquier otra forma
    (verifier-script, `-t`, `-p`/`-k` ya filtrado, ruta absoluta, flags
    desconocidos) → None: el re-registro corre suite completa.
    """
    import shlex
    if not comando:
        return None
    try:
        partes = shlex.split(comando)
    except ValueError:
        return None
    if len(partes) < 4 or partes[1:4] != ["-m", "unittest", "discover"]:
        return None
    dirdesc = None
    banderas = []
    i = 4
    while i < len(partes):
        a = partes[i]
        if a in ("-q", "-v", "-f", "-b"):
            banderas.append(a)
            i += 1
        elif a == "-s" and dirdesc is None and i + 1 < len(partes):
            dirdesc = partes[i + 1]
            i += 2
        else:
            return None
    if dirdesc is None:
        dirdesc = "."
    if os.path.isabs(dirdesc):
        return None
    return partes[0], banderas, dirdesc


def _comando_incremental(comando: str | None, modulos: list) -> tuple | None:
    """(argv, dir_s) para correr solo `modulos`, o None si no se reescribe."""
    utiles = [m for m in modulos if m != "__init__"]  # paquete, no módulo de test
    if any(not m or not re.fullmatch(r"[A-Za-z_]\w*", m) for m in utiles):
        return None
    forma = _forma_descubrimiento(comando)
    if forma is None:
        return None
    python, banderas, dirdesc = forma
    return [python, "-m", "unittest", *banderas, *utiles], dirdesc


def _fraccion_suite(project: str, tip: str, modulos: list, dirdesc: str) -> float | None:
    """Fracción de la suite cubierta por `modulos`, o None si no se puede saber.

    Cuenta los `test*.py` bajo `dirdesc` en el árbol de `tip`: el universo que
    `_modulos_afectados` usa al elegir. None conserva el incremental de siempre.
    """
    try:
        pys = git(project, "ls-tree", "-r", "--name-only", tip).splitlines()
    except Exception:
        return None
    pref = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"
    total = {Path(r).stem for r in pys if r.endswith(".py") and r.startswith(pref)
             and "/" not in r[len(pref):] and Path(r).name.startswith("test")}
    return len(set(modulos) & total) / len(total) if total else None


def _imports_de(texto: str) -> set:
    """Top-level importados por un .py (ast; ante error de sintaxis: vacío)."""
    import ast
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return set()
    nombres = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            for alias in nodo.names:
                nombres.add(alias.name.split(".")[0])
        elif isinstance(nodo, ast.ImportFrom):
            if nodo.level:
                if nodo.module:
                    nombres.add(nodo.module.split(".")[0])
                else:
                    for alias in nodo.names:
                        nombres.add(alias.name.split(".")[0])
            elif nodo.module:
                nombres.add(nodo.module.split(".")[0])
    return nombres


_CANDADO_GLOBAL_RE = re.compile(r"^CANDADO_GLOBAL\s*=\s*True\b", re.MULTILINE)


def _stems_globales(project: str, revs, solo_tests_bajo: str | None = None) -> set:
    """Stems con `CANDADO_GLOBAL = True`, leidos del commit (GATE-COLA §62-67).

    Unico escaneo; `revs` es commit/arbol o lista, `solo_tests_bajo` filtra
    test*.py directos. Best-effort si un arbol no lista.
    """
    revs = [revs] if isinstance(revs, str) else revs
    prefijo = "" if solo_tests_bajo in (None, ".", "./") else solo_tests_bajo.rstrip("/") + "/"
    stems = set()
    for rev in revs:
        try:
            pys = [l for l in git(project, "ls-tree", "-r", "--name-only", rev).splitlines() if l.strip().endswith(".py")]
        except ValueError:
            continue
        for ruta in pys:
            choca = ruta.startswith(prefijo) and "/" not in ruta[len(prefijo):] and Path(ruta).name.startswith("test")
            if solo_tests_bajo is not None and not choca:
                continue
            try:
                texto = git(project, "show", f"{rev}:{ruta}")
            except ValueError:
                continue
            if _CANDADO_GLOBAL_RE.search(texto):
                stems.add(Path(ruta).stem)
    return stems


def _modulos_afectados(project: str, base: str, head: str, dirdesc: str) -> tuple:
    """(módulos | None, motivo). Stems de tests bajo `dirdesc` que importan lo cambiado (grafo, no nombre).

    (None, motivo) si el diff toca COMPARTIDOS o cualquier no-.py: los tests
    leen guard.js, shell_guard.js, umbrales.json, SKILL.md y references/*.md
    (M-181), dependencias invisibles al grafo de imports de .py → suite
    completa. El stem de cada .py cambiado es ancla (incluye los tests
    cambiados) y solo corren los tests que lo importan directo; lo indirecto
    lo atrapa la suite completa sobre main después del merge. Los módulos con
    `CANDADO_GLOBAL = True` corren siempre.
    """
    cambiados = [l for l in git(project, "diff", "--name-only", "--no-renames", base, head).splitlines()
                 if l.strip()]
    if any(c in COMPARTIDOS for c in cambiados):
        return None, "el diff toca COMPARTIDOS"
    if any(not c.endswith(".py") for c in cambiados):
        return None, "el diff toca no-.py"
    anclas = {Path(c).stem for c in cambiados}
    try:
        pys = [l for l in git(project, "ls-tree", "-r", "--name-only", head).splitlines()
               if l.strip().endswith(".py")]
    except ValueError:
        return None, "no se pudo listar el árbol al head"
    importa = {}
    for ruta in pys:
        try:
            texto = git(project, "show", f"{head}:{ruta}")
        except ValueError:
            continue
        importa[ruta] = _imports_de(texto)
    globales = _stems_globales(project, head)  # unico escaneo, del commit.
    # Solo importadores DIRECTOS: el cierre transitivo elegía 60 de 71 archivos (QTEST-6 paso 8).
    alcanzados = set(anclas) | {Path(r).stem for r, imps in importa.items() if imps & anclas}
    prefijo = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"
    tests = {r: imps for r, imps in importa.items()
             if r.startswith(prefijo) and "/" not in r[len(prefijo):] and Path(r).name.startswith("test")}
    elegidos = {Path(r).stem for r in tests if Path(r).stem in alcanzados}
    # Bootstrap: el test que importa el paquete de la suite (su __init__: aislamiento del
    # candado, tope y guard de procesos) corre siempre; `unittest mod...` no carga el
    # __init__ si nadie lo importa (protocolo de tests, 2026-11-20).
    paquete = Path(dirdesc.rstrip("/")).name
    if elegidos:
        elegidos |= {Path(r).stem for r, imps in tests.items() if paquete in imps}
        # Candados globales: miran toda la suite o todo el árbol, no un módulo; el import
        # directo no los alcanza. Cada test se declara con `CANDADO_GLOBAL = True`.
        elegidos |= {Path(r).stem for r in tests if Path(r).stem in globales}
    return sorted(elegidos), None


def _gate_de(project: str, pr: int, base: str) -> dict | None:
    """Última fila de gate COMPLETO (sin `etapa`) para ese (proyecto, pr, sha).

    Solo sirve con `fallos` identificados (lista, aunque vacía): las filas
    anteriores al punto 6 no traen `sha`/`fallos` y se ignoran, igual que las
    de tope (fallos None) → suite completa.
    """
    hallada = None
    for fila in _filas_gate(project):
        if (fila.get("pr") != pr or fila.get("sha") != base or fila.get("etapa") is not None
                or fila.get("resultado") not in ("ok", "rojo") or fila.get("fallos") is None):
            continue
        hallada = fila
    return hallada


def _seleccion_gate(project: str, base: str | None, head: str, pr: int) -> tuple:
    """("completa", motivo) o ("incremental", desde, modulos). Gate selectivo (GATE-DOS-NIVELES: la entrega).

    La entrega corre solo los tests que importan DIRECTO lo que cambió respecto de
    origin/main (más los tests cambiados). La red de lo indirecto es la suite
    completa del registro de la PR sobre el head exacto. Suite
    completa solo si el diff toca COMPARTIDOS o algo no-.py (los tests leen
    guard.js, SKILL.md, references: dependencias invisibles al grafo, M-181),
    o si no hay módulos identificables. `base` y `pr` quedan por compatibilidad.
    """
    import gestion
    forma = _forma_descubrimiento(gestion.gate(project))
    if forma is None:
        return ("completa", "el gate no es discovery reescribible")
    try:
        head = _commit(project, head)
        desde = git(project, "merge-base", "refs/remotes/origin/main", head)
    except ValueError:
        return ("completa", "sin merge-base con origin/main en local")
    dirdesc = forma[2]
    modulos, motivo = _modulos_afectados(project, desde, head, dirdesc)
    if modulos is None:
        return ("completa", motivo)
    if not modulos:
        return ("completa", "sin módulos afectados identificables")
    return ("incremental", desde, modulos)


def _gate_incremental(project: str, tip: str, modulos: list, base: str, ticket: str | None = None,
                       pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0) -> str:
    """Gate incremental tras una corrección o en una entrega (dos niveles).

    Corre solo `modulos`; si pasa, fila `ok-incremental` con `sha`/`tree`/
    `base`/`modulos`, si no rojo incremental. No marca la caché verde por
    árbol (ver `gate()`): el verde del árbol se reserva a la suite completa,
    así el registro siempre corre completa aunque el árbol ya pasó incremental.
    Sin JUnit la fila trae `modulos`.
    """
    import gestion
    import shlex
    import umbrales
    tip = _commit(project, tip)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    if _verdes(project, tree):
        return tip  # mismo árbol ya verde: no se re-corre
    comando = gestion.gate(project)
    reescrito = _comando_incremental(comando, modulos)
    if reescrito is None:
        print("[gate-incremental] gate no reescribible al correr: suite completa")
        return gate(project, tip, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase, espera=espera)
    argv, dirdesc = reescrito
    # Casi toda la suite por lista da falsos rojos de import y topa los 900 s:
    # el discover canónico es lo que el registro correría de todas formas.
    fraccion = _fraccion_suite(project, tip, modulos, dirdesc)
    if fraccion is not None and fraccion >= umbrales.gate_incremental_max_frac:
        print("[gate-incremental] seleccion >= umbral: suite completa")
        return gate(project, tip, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase,
                    espera=espera, motivo="seleccion >= umbral")
    print(f"[gate-incremental] base {base[:12]}: {' '.join(modulos)}")
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado, fallos, salida = "rojo", None, ""
    anterior = os.environ.get("PYTHONPATH")
    try:
        codigo, salida = _correr_en_temporal(project, tip, shlex.join(argv), extra_env={
            "PYTHONPATH": dirdesc + (os.pathsep + anterior if anterior else "")})
        if salida:
            sys.stdout.write(salida)
        if codigo:
            resultado = "rojo"
            fallos = _fallos_unittest(salida)
            raise ValueError(_detalle_rechazo(codigo, fallos, incremental=True))
        resultado = "ok-incremental"
        fallos = []
    except TopeExcedido:
        resultado = "tope"
        raise
    finally:
        total = time.monotonic() - t0
        fila = {
            "inicio": inicio,
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr, "clase": clase,
            "sha": tip, "tree": tree,
            "etapa": "incremental", "base": base, "modulos": modulos,
            "gate_base": gate_base,
            "espera_s": round(espera, 2),
            "duracion_s": round(total, 2),
            "resultado": resultado, "fallos": fallos, "carga_1m": carga,
            "modo": "incremental"}
        _anotar_conteo(fila, salida)
        _guardar_log(project, fila, salida)
        _registrar_gate(project, fila)
    # Sin marcar el verde: esa caché se reserva a la suite completa (ver `gate()`).
    return tip


def _gate_registro(project: str, head: str, base: str | None, ticket: str | None = None,
                   pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0) -> str:
    """Suite incremental o completa según `_seleccion_gate` (GATE-DOS-NIVELES: la entrega).

    El registro de la PR ya no pasa por aquí: corre la suite completa directo
    con `gate()`. `gate_base` (MERGE-SIN-REGATE) va a la fila; `clase`/`espera`
    (GATE-COLA) son la prioridad y lo esperado en la cola. Valen en cualquier camino.
    """
    seleccion = _seleccion_gate(project, base, head, pr)
    if seleccion[0] == "incremental":
        _, base_sha, modulos = seleccion
        print(f"[gate-seleccion] incremental sobre {base_sha[:12]}: {' '.join(modulos)}")
        return _gate_incremental(project, head, modulos, base_sha, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase, espera=espera)
    print(f"[gate-seleccion] completa: {seleccion[1]}")
    return gate(project, head, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase, espera=espera)


# POLITICA-TESTS §2 (v1 solo avisa): el gate puede declarar un JUnit
# (`junit = "reports/junit.xml"` en .scrum.toml). Se lee en este chokepoint,
# se reduce a resumen, se compara contra pt_* de umbrales y solo avisa:
# nunca cambia el veredicto ni manda mensajes.
JUNIT_TOPE_BYTES = 20 * 1024 * 1024


def _leer_junit(temporal: str, relativo: str, project: str) -> tuple:
    """(resumen|None, avisos) del JUnit declarado. Nunca lanza: lo que falte
    o no se pueda leer es un aviso, no un rojo."""
    import xml.etree.ElementTree as ET
    ruta = os.path.join(temporal, relativo)
    if not os.path.isfile(ruta) or os.path.getsize(ruta) == 0:
        return None, ["junit declarado y no generado"]
    if os.path.getsize(ruta) > JUNIT_TOPE_BYTES:
        return None, ["reporte demasiado grande, no se parsea"]
    try:
        raiz = ET.parse(ruta).getroot()
    except Exception:
        return None, ["junit inválido, no se pudo parsear"]
    casos = list(raiz.iter("testcase"))

    def _entero(nodo, clave: str) -> int:
        try:
            return int(float(nodo.get(clave, 0)))
        except (TypeError, ValueError):
            return 0

    if casos:
        tests = len(casos)
        fallos = sum(1 for c in casos
                     if c.find("failure") is not None or c.find("error") is not None)
        saltados = sum(1 for c in casos if c.find("skipped") is not None)
    else:
        tests = _entero(raiz, "tests")
        fallos = _entero(raiz, "failures") + _entero(raiz, "errors")
        saltados = _entero(raiz, "skipped")
    import umbrales
    criterios = umbrales.leer(project)
    fallos_max, test_max_s = criterios["pt_fallos_max"], criterios["pt_test_max_s"]
    lentos: list = []
    if casos and test_max_s > 0:
        for c in casos:
            try:
                seg = float(c.get("time", 0) or 0)
            except (TypeError, ValueError):
                continue
            if seg > test_max_s:
                nombre = c.get("name", "?")
                if c.get("classname"):
                    nombre = f"{c.get('classname')}::{nombre}"
                lentos.append((nombre, seg))
        lentos.sort(key=lambda t: -t[1])
        lentos = lentos[:10]
    resumen = {"tests": tests, "fallos": fallos, "saltados": saltados,
               "lentos": [{"nombre": n, "segundos": round(s, 3)} for n, s in lentos]}
    avisos = []
    if tests == 0:
        avisos.append("el JUnit no trae ningún test")
    if fallos > fallos_max:
        avisos.append(f"gate verde con {fallos} tests fallando en el JUnit")
    if lentos:
        tope_txt = str(int(test_max_s)) if float(test_max_s) == int(test_max_s) else str(test_max_s)
        detalle = ", ".join(f"{n} ({s:.1f} s)" for n, s in lentos)
        avisos.append(f"{len(lentos)} tests sobre {tope_txt} s: {detalle}")
    return resumen, avisos


def _politica_tests(project: str, temporal: str):
    """Lee el JUnit declarado antes de retirar el temporal y lo avisa por stdout.

    Devuelve (resumen, avisos) para la fila de gate(), o None si el proyecto
    no declara `junit`. Solo la llama `_verificar_gate` (vía `despues`);
    `_rojo_sin_fix` no la pasa: sin JUnit y sin avisos.

    `gestion.junit` invalido (absoluta o con `..`) lanza ValueError: es un
    error de configuración y el gate queda rojo, igual que un gate mal
    declarado.
    """
    import gestion
    relativo = gestion.junit(project)
    if relativo is None:
        aviso = 'gate sin reporte de tests: declara junit = "<ruta>" en .scrum.toml'
        sys.stdout.write(f"[politica-tests] {aviso}\n")
        return (None, [aviso])
    resumen, avisos = _leer_junit(temporal, relativo, project)
    for aviso in avisos:
        sys.stdout.write(f"[politica-tests] {aviso}\n")
    return (resumen, avisos)


def _correr_en_temporal(project: str, tip: str, comando: str, preparar=None, tope: int | None = None,
                        despues=None, extra_env=None, fases: dict | None = None):
    """Corre `comando` en un worktree temporal limpio de `tip` y lo retira.

    GATE-COLA rework3: la hija trae marca y no pide otro turno; el turno lo pone la cola.
    `preparar(directorio)` ajusta el árbol antes de correr; devuelve el código de salida.
    Pasado el tope (argumento `tope`, o `gate_tope_s` de umbrales) mata el process group y lanza
    TopeExcedido: el gate queda rojo y nunca se guarda verde en la caché.
    `despues(temporal)` corre antes de retirar el temporal y su retorno viaja
    con el código: devuelve `(código, salida)`; con `despues` devuelve
    `(código, salida, retorno de despues)`. GATE-SALIDA-POR-HILO: la salida se
    devuelve en vez de escribirse en `sys.stdout` (global al proceso): así cada
    hilo se queda con la suya y el llamador decide si la reemite. Con `fases`,
    `cierre.correr_fases` cronometra cada fase."""
    if tope is None:
        tope = _tope_gate(project)
    base = tempfile.mkdtemp(prefix="gate-")
    temporal = os.path.join(base, "wt")
    try:
        git(project, "worktree", "add", "--detach", temporal, tip)
        _link_modules(project, temporal)
        if preparar:
            preparar(temporal)
        entorno = {k: os.environ[k] for k in ENTORNO_SUITE if k in os.environ}
        entorno["VERIFICAR_COMMIT_LOCK_DIR"] = os.path.join(base, "lock")
        entorno.update(extra_env or {})
        entorno["GATE_COLA_TURNO_HIJO"] = "1"  # la hija no pide otro turno
        from dw import cierre
        pasos = cierre.fases_comando(comando) if fases is not None else None
        codigo, salida = cierre.correr_fases(comando, lambda p: _correr_con_tope(["sh", "-c", p], temporal, entorno, tope), fases) if pasos is not None else _correr_con_tope(["sh", "-c", comando], temporal, entorno, tope)
        if despues is None:
            return codigo, salida
        return codigo, salida, despues(temporal)
    finally:
        subprocess.run(["git", "-C", project, "worktree", "unlock", temporal], capture_output=True)
        try:
            git(project, "worktree", "remove", "--force", temporal)
        except ValueError:
            pass
        shutil.rmtree(base, ignore_errors=True)


# Dueño 2026-11-17: en costos el PR 118 perdió los sub-tabs que main ya tenía (base vieja) y 121 + 122,
# verdes cada uno por su lado, dejaron tsc rojo en main hasta el arreglo #125. Un head que contiene
# origin/main produce un merge con su mismo árbol: el gate del head es el gate de main.
# QTEST-2 (dueño, 2026-11-18): la debilidad típica del test escrito por IA es pasar aunque el código
# esté mal. Antes del merge, el gate se corre con la producción de la entrega revertida a la base:
# tiene que fallar. Un cambio sin comportamiento nuevo (refactor, docs) se salta con motivo explícito.
ES_TEST = re.compile(r"(^|/)(tests?|__tests__|spec)/|(^|/)test_[^/]*$|_test\.[^/.]+$"
                     r"|\.(test|spec)\.[^/]+$|Test\.java$|_spec\.rb$")
ES_PROSA = re.compile(r"\.md$")  # ROJO-PROSA: la prosa no es producción (un solo punto, junto a ES_TEST).


# MERGE-SIN-CEREMONIA P6 + MERGE-SIN-REGATE: la única lista de compartidos es
# COMPARTIDOS (junto a ES_TEST, un solo lugar). Punto 6 (gate incremental):
# archivos que obligan a suite completa aunque el diff sea mínimo; la
# selección del gate (`_seleccion_gate`, vía `_modulos_afectados`) es la única
# lectora. Esta rama aún no trae el P6 de main (PR 134): la lista es idéntica
# para que el merge las unifique en una.
COMPARTIDOS = frozenset({
    "scripts/dev_worktree.py",
    "scripts/tests/__init__.py",
    "scripts/tests/integracion.py",
    "scripts/verificar-commit.sh",
    ".scrum.toml",
})


def _carga_1m():
    """Carga media de 1 min al partir, o None si no se puede leer."""
    try:
        return round(os.getloadavg()[0], 2)
    except OSError:
        return None


def _registrar_total(project: str, ticket: str | None, pr: int | None,
                     inicio: str, carga, etapas: dict,
                     resultado: str = "ok", motivo: str | None = None,
                     regate: str | None = None, globales_reuso: str | None = None) -> None:
    """Fila total de mergear: suma atribuida de sus etapas en `etapas`.

    Sin `duracion_s` a propósito: dream solo mira `duracion_s` (sanos = ok,
    atípicos = tope o sobre el umbral) y el total no es una corrida del gate:
    no debe mover el p90 ni salir atípico. El detalle por etapa va en `etapas`.

    M-132: `resultado` distingue el desenlace (ok | error, antes siempre decía
    "total") y `motivo` dice por qué no completó (punto 4: sin suites en
    mergear, todo rechazo es error/error; el head cambiado se rechaza antes,
    sin fila). En el flujo limpio no va motivo: no cambia ninguna fila sana.
    La llama solo `_merge_pr` (un solo try/finally): cubre todos los caminos.
    MERGE-SIN-REGATE: `regate` (omitido | requerido) y `motivo` (al-dia,
    sin-solapamiento, solapamiento, compartidos, conflicto, sin-gate, error)
    miden cuántos gates se ahorran: omitido solo cuando el head atrasado
    mergeó sin regate.
    """
    redondeo = {k: round(v, 6) for k, v in etapas.items()}
    fila = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "mergear-total",
        "resultado": resultado, "total_s": round(sum(redondeo.values()), 6),
        "etapas": redondeo,
        "carga_1m": carga}
    if motivo is not None:
        fila["motivo"] = motivo
    if regate is not None:
        fila["regate"] = regate
    if globales_reuso is not None:
        fila["globales_reuso"] = globales_reuso
    _registrar_gate(project, fila)


def _clasificar_total(exc: BaseException) -> tuple:
    """(resultado, motivo) de la fila mergear-total: siempre error/error (punto 4)."""
    return "error", "error"


def _previa_fusion(project: str, main: str, head: str) -> tuple:
    """Chequeo previo de la fusión con `git merge-tree` (rescate M-152).

    No toca el índice ni el worktree: segundos, sin correr suites. Devuelve
    (limpia, segundos, archivos_con_conflicto). Punto 4 la usa para clasificar
    el rechazo del PR atrasado en mergear (con conflicto → reubicar; limpio →
    re-registra); punto 7.1 la usa igual en registrar-pr, pero el limpio de
    una línea se auto-sincroniza en vez de rechazarse.
    """
    t0 = time.monotonic()
    proc = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", main, head],
        capture_output=True, text=True)
    duracion = time.monotonic() - t0
    if proc.returncode == 0:
        return True, duracion, []
    if proc.returncode == 1:
        archivos = [l for l in proc.stdout.splitlines()[1:] if l.strip()]
        return False, duracion, archivos
    raise ValueError(f"no se pudo pre-chequear la fusión ({(proc.stderr or '').strip()}); "
                     "no se mergeó")


# QTEST-4 (dueño, 2026-11-20): `python -m unittest` sale con código 5 y
# "NO TESTS RAN" cuando no descubre ningún test (pytest: 5 y "no tests
# ran"). Ese código no es rojo: es no haber probado nada. Antes contaba
# como rojo y el candado pasaba sin detectar nada.
_VACIA_RE = re.compile(r"Ran 0 tests|NO TESTS RAN|no tests ran|no tests collected", re.IGNORECASE)


_ALGUN_TEST_RE = re.compile(r"Ran [1-9]\d* tests?", re.IGNORECASE)


def _suite_vacia(codigo: int, salida: str) -> bool:
    """True si la corrida no corrió ningún test (nada que detectar).

    Código 5 (unittest y pytest: suite vacía) o el marcador en la salida;
    si la salida muestra tests corridos, no está vacía aunque el código sea 5
    (un gate ajeno puede usar ese código para otra cosa).
    """
    texto = salida or ""
    if _ALGUN_TEST_RE.search(texto):
        return False
    if codigo == 5:
        return True
    return bool(_VACIA_RE.search(texto))


def _tests_del_pr(project: str, base: str, head: str) -> list:
    """Rutas de test que el PR agrega o modifica y existen en el head.

    `--diff-filter=AM`: un test borrado no se puede correr. `--no-renames`
    para un solo diff neto (igual que `_candados_borrados`).
    """
    diff = git(project, "diff", "--name-only", "--no-renames", "--diff-filter=AM",
               base, head).splitlines()
    candidatos = sorted(p for p in diff if ES_TEST.search(p))
    if not candidatos:
        return []
    en_head = set(git(project, "ls-tree", "-r", "--name-only", head).splitlines())
    return [p for p in candidatos if p in en_head]


def _modulos_unittest(rutas: list) -> list:
    """Solo .py: es lo que `python3 -m unittest` sabe correr en este repo."""
    return sorted(p[:-3].replace("/", ".") for p in rutas if p.endswith(".py"))


def _solo_prosa(project: str, base: str, head: str) -> bool:
    """True si el diff base..head solo toca prosa (.md)."""
    cambiados = [l.strip() for l in git(project, "diff", "--name-only", "--no-renames", base, head).splitlines()
                 if l.strip()]
    return bool(cambiados) and all(ES_PROSA.search(p) for p in cambiados)


def _ruta_cache_rojo(project: str) -> Path:
    return Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-rojo-verde"


def _rojo_cacheado(project: str, base: str, head: str) -> str | None:
    """Veredicto cacheado para el par (base, head), o None si nunca corrió."""
    ruta = _ruta_cache_rojo(project)
    if not ruta.is_file():
        return None
    for linea in ruta.read_text().splitlines():
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict) and fila.get("base") == base and fila.get("head") == head:
            return fila.get("veredicto")
    return None


def _cachear_rojo(project: str, base: str, head: str, veredicto: str, motivo: str | None = None) -> None:
    fila: dict = {"base": base, "head": head, "veredicto": veredicto}
    if motivo is not None:
        fila["motivo"] = motivo
    with _ruta_cache_rojo(project).open("a") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")


def _fila_rojo(project: str, ticket: str | None, pr: int | None, inicio: str,
               carga, duracion: float, resultado: str, motivo: str | None = None, *,
               base: str | None = None, head: str | None = None,
               cache: str | None = None) -> None:
    """Fila `rojo-sin-fix`: siempre trae `base`, `head` y `cache` (ROJO-REUSO).

    `cache` es "exacta" (el par ya corrió), "reuso" (veredicto de otro par
    cuyo main avanzó sin tocar el PR) o None (se corrió de verdad).
    """
    fila: dict = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "rojo-sin-fix",
        "duracion_s": round(duracion),
        "resultado": resultado, "carga_1m": carga,
        "base": base, "head": head, "cache": cache}
    if motivo is not None:
        fila["motivo"] = motivo
    _registrar_gate(project, fila)


def _rojo_sin_fix(project: str, base: str, head: str, *, ticket: str | None = None,
                  pr: int | None = None, sin_rojo: str | None = None) -> str | None:
    """El rojo corre en `registrar-pr`, acotado a los tests que toca el PR (ROJO-EN-REGISTRO).

    Solo los módulos de test que el PR agrega o modifica sobre la base, nunca la
    suite completa: segundos, no minutos. Se corren sobre el árbol base con los
    tests del head superpuestos: si al menos uno falla, el PR lo detecta (rojo
    confirmado). Caché por (base, head): un par que ya corrió no vuelve a correr.
    ROJO-REUSO: un veredicto cacheado (B0, H0) vale para (B1, H1) si los tests
    no cambiaron y main avanzó sin tocar el PR (M ∩ P = ∅); y un solo registro
    a la vez por head (candado propio `.sesiones/rojo-<sha12>.lock`): el segundo
    espera y lee la caché del primero en vez de correr otra vez.

    Devuelve None (detecta) o el motivo de excepción (refactor sin cambio de
    comportamiento, declarado con --sin-rojo en registrar-pr). Sin tests que
    correr y sin motivo, si nada falla, si nada carga (ROJO-IMPORT) o si la
    acotada corrió 0 tests (QTEST-4: pase vacuo), rechaza: no registra.
    Un colgado (tope) no prueba nada: deja su fila y rechaza (fail-closed).
    La prosa (.md) no es producción: un PR solo de prosa no corre el rojo y devuelve None sin fila.
    """
    motivo = (sin_rojo or "").strip() or None
    base = _commit(project, base)
    head = _commit(project, head)
    listo, respuesta = _responde_cache_rojo(project, base, head, ticket=ticket, pr=pr, motivo=motivo)
    if listo:
        return respuesta
    _tomar_candado_rojo(project, head)
    try:
        listo, respuesta = _responde_cache_rojo(project, base, head, ticket=ticket, pr=pr, motivo=motivo)
        if listo:
            return respuesta
        return _correr_rojo_sin_fix(project, base, head, ticket=ticket, pr=pr, sin_rojo=motivo)
    finally:
        _soltar_candado_rojo(project, head)


def _candados_borrados(project: str, head: str, candados_ok: str | None = None) -> str | None:
    """El diff neto merge-base..head no debe borrar aserciones sin motivo (CANDADOS-GATE, M-344).

    La base la calcula esta función (tres puntos contra origin/main): lo que
    trae la sincronización no cuenta. Sin motivo y con borrados, rechaza.
    """
    import candados
    motivo = (candados_ok or "").strip()
    main = git(project, "rev-parse", "refs/remotes/origin/main")
    base = git(project, "merge-base", main, _commit(project, head))
    borrados = candados.removed_net(project, base, _commit(project, head))
    if borrados and not motivo:
        raise ValueError(f"candados: el PR borra {candados.summary(borrados)} sin justificación. "
                         'Si la baja es intencional (refactor, limpieza, cambio de comportamiento), '
                         'repite con --candados-ok "<motivo>" y el motivo queda en el recibo')
    return motivo or None


def _traer_revision(project: str, number: int, head: str) -> None:
    """Si el head no está local, trae pull/N/head (el PR existe en origin aunque este clon no lo tenga)."""
    try:
        _commit(project, head)
    except ValueError:
        git(project, "fetch", "origin", f"pull/{number}/head")


def _gate_base_de(project: str, pr: int, head: str) -> str | None:
    """G del head: `gate_base` de su última fila que corrió (ok); completo,
    incremental o entrega (pr null, por sha). Una `cache` nunca es G
    (LINEA-GATE-COMBINADO); None sin G (filas viejas o head sin gate).
    """
    base, exige = None, _gate_sabe_contar(project)
    for fila in _filas_gate(project):
        etapa = fila.get("etapa")
        if (fila.get("sha") != head or etapa not in (None, "incremental", "entrega")
                or (etapa != "entrega" and fila.get("pr") != pr)):
            continue
        gb = fila.get("gate_base")
        if verde(fila, exige_conteo=exige) and gb:  # el mismo predicado que el árbol
            base = gb
    return base


def _via_sin_regate(project: str, number: int, revisado: str, main: str, gate_sha: str | None = None) -> tuple:
    """(True, G, "") si el head atrasado mergea sin regate; si no, (False, causa, detalle).
    G = main del gate ok; M = cambios en main desde G; P = cambios del PR. Vía rápida
    solo si G es ancestro de ambos, `git merge-tree` funde limpio, M ∩ P = ∅ y nadie
    toca COMPARTIDOS. `gate_sha`: SHA del gate a buscar (default `revisado`).
    """
    g = _gate_base_de(project, number, gate_sha or revisado)
    if g is None:
        return False, "sin-gate", "sin gate registrado para este head"
    if not _ancestor(project, g, main) or not _ancestor(project, g, revisado):
        return False, "sin-gate", "el main del gate ya no es ancestro"
    base = git(project, "merge-base", main, revisado)
    m, p, tocados = _m_p_compartidos(project, g, main, base, revisado)
    solape = sorted(m & p)
    if solape:
        detalle = ", ".join(solape[:5]) + (" …" if len(solape) > 5 else "")
        return False, "solapamiento", detalle
    if tocados:
        return False, "compartidos", ", ".join(tocados)
    return True, g, ""


def _prs_tras_verde(project: str, sha: str) -> tuple:
    """(último main verde | None, [#PRs]) entrados a main desde ese verde.

    GATE-DOS-NIVELES: sin post-merge, main ya no deja fila propia. El último
    verde es la última fila COMPLETA del registro o del retoque (etapa ausente,
    resultado ok) cuyo árbol es el de `sha`; si ninguna fila completa trae ese
    árbol, no hay verde y se dice (None). Los PR salen de los merge commits
    (`pull request #N`) entre ese sha y el actual. Sin verde previo, los
    últimos 20 merges. Best-effort: si git falla, (None, []).
    """
    try:
        arbol = git(project, "rev-parse", f"{sha}^{{tree}}")
    except ValueError:
        return None, []
    exige = _gate_sabe_contar(project)
    ultimo = next((f["sha"] for f in _filas_gate(project)
                   if f.get("tree") == arbol and f.get("etapa") is None
                   and verde(f, exige_conteo=exige)), None)
    try:
        if ultimo:
            subjects = git(project, "log", "--merges", "--format=%s",
                           f"{ultimo}..{sha}").splitlines()
        else:
            subjects = git(project, "log", "--merges", "--format=%s", "-20", sha).splitlines()
    except ValueError:
        return None, []
    prs = []
    for s in subjects:
        m = re.search(r"pull request #(\d+)", s)
        if m and int(m.group(1)) not in prs:
            prs.append(int(m.group(1)))
    return ultimo, prs
