#!/usr/bin/env python3
"""Gate de verificación (candado, rojo-sin-fix, selección incremental)."""
from __future__ import annotations

from pathlib import Path
from datetime import datetime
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



GATE_LOCK = "/private/tmp/verificar-commit.lock"
ENTORNO_SUITE = ("PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE")
# Only stable execution context crosses into the suite.
# Management, harness and test controls stay outside this allowlist.
# The incremental selector injects its import path as an explicit argument.
# The semaphore slot and lock directory are explicit runtime values too.
# Keep the allowlist closed when adding test-specific controls.


# DREAM-UMBRALES §0 (dueño, M-189): el gate deja una fila por corrida en
# `<gestion>/.sesiones/gates.jsonl` (NUNCA en metricas.jsonl: dream la lee por
# posición y cada fila es una sesión; mezclar tipos rompe `_agregar` y el cursor).
GATES = "gates.jsonl"



def _registrar_gate(project: str, fila: dict) -> None:
    """Agrega 1 fila a `<gestion>/.sesiones/gates.jsonl` (append atómico).

    Best-effort: si falla, avisa por stderr y el gate NO falla.
    """
    import gestion
    try:
        base = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
        os.makedirs(os.path.dirname(base), exist_ok=True)
        with open(base, "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
            f.flush()
            os.fsync(f.fileno())
    except Exception as exc:
        print(f"aviso: no se pudo registrar el gate en {GATES}: {exc}",
              file=sys.stderr)



def _guardar_log_rojo(project: str, fila: dict, salida: str) -> None:
    """Sin nombre de test, deja el tail del rojo para no repetir la suite.

    Best-effort como `_registrar_gate`: si falla, avisa pero el gate NO cambia.
    """
    if fila.get("resultado") not in ("rojo", "tope") or fila.get("fallos") is not None or not salida:
        return
    import gestion
    pr = fila.get("pr") or "sin-pr"
    sha = (fila.get("sha") or "sin-sha")[:12]
    base = os.path.join(gestion.raiz_gestion(project), ".sesiones", "gate-logs")
    try:
        os.makedirs(base, exist_ok=True)
        ruta = os.path.join(base, f"{pr}-{sha}.log")
        with open(ruta, "w", encoding="utf-8") as f:
            f.writelines(salida.splitlines(keepends=True)[-200:])
        fila["fallos_log"] = ruta
    except Exception as exc:
        print(f"aviso: no se pudo guardar el log del gate rojo: {exc}", file=sys.stderr)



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
    """Único punto de caché por árbol: dice si ya pasó y, con `marcar`, lo anota."""
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    ruta = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    verde = ruta.is_file() and tree in ruta.read_text().split()
    if marcar and not verde:
        with ruta.open("a") as f:
            f.write(tree + "\n")
    return verde



def gate(project: str, sha: str, ticket: str | None = None, pr: int | None = None, *,
         etapa: str | None = None, gate_base: str | None = None, clase: str = "mejora") -> str:
    """Veredicto del gate sobre el SHA exacto; verde retorna el SHA, rojo es ValueError.

    Con `gate = "<comando>"` en .scrum.toml corre el comando con `sh -c` en un
    worktree temporal limpio de ese SHA (con node_modules enlazados) bajo el
    semáforo de suites (`suite_semaforo`, TOPE_SUITES cupos), y lo retira
    siempre. Sin `gate` corre `scripts/verificar-commit.sh <sha>` en el
    checkout principal, igual que hoy, también bajo el semáforo.

    DREAM-UMBRALES §0: cada corrida que corre deja 1 fila en `<gestion>/.sesiones/gates.jsonl` (`inicio`, `proyecto`, `ticket`, `pr`,
    `sha` del head gateado, `gate_base` (G: el main sobre el que pasó el gate,
    MERGE-SIN-REGATE), `tree`, `fallos` (líneas FAIL/ERROR del runner, o módulos
    si hay JUnit; [] si verde; None si no se identificaron), `clase` (PREFERENTES: prioridad al pedir cupo),
    `espera_s`, `duracion_s`, `resultado`
    ok|rojo|tope, `carga_1m` al partir).
    `espera_s` es lo que el cupo tardó en conseguirse y `duracion_s` la corrida sola (QTEST-6 paso 7: antes la duración incluía la espera).
    El registro es best-effort (ver `_registrar_gate`); con caché verde no corre la suite
    y, si recibe `etapa`, deja fila `cache` (cubre al post-merge).
    MERGE-ETAPAS: `etapa` (p. ej. "fusionado") marca la fila del gate que corre
    dentro de mergear, sin cambiar el veredicto.
    Punto 6 (gate incremental): un re-registro con corrección mínima deja fila
    `ok-incremental` con `etapa` "incremental" (ver `_gate_incremental`); esas
    filas nunca sirven de base (la base siempre es un gate completo, sin etapa).
    """
    tip = _commit(project, sha)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    if etapa == "entrega" and gate_base is None:
        gate_base = git(project, "merge-base", "refs/remotes/origin/main", tip)
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr, "clase": clase, "sha": tip, "tree": tree,
            **({"etapa": etapa} if etapa else {}),
            **({"gate_base": gate_base} if gate_base else {})}
    if _verdes(project, tree):
        # Solo con etapa (post-merge) se audita; sin etapa, 0 filas nuevas.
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
    resultado = "rojo"
    fallos = None
    politica = None
    espera = 0.0
    salida = ""
    try:
        import suite_semaforo
        with suite_semaforo.con_cupo(preferente=clase == "bug") as espera:
            try:
                codigo, politica, salida = _verificar_gate(project, tip)
            except TopeExcedido:
                resultado = "tope"
                raise
            if salida:
                sys.stdout.write(salida)
            if codigo:
                resultado = "rojo"
                fallos = _fallos_unittest(salida)
                raise ValueError(f"gate rechazado ({codigo}); se conserva el worktree")
            resultado = "ok"
            fallos = []
    finally:
        total = time.monotonic() - t0
        fila.update(fallos=fallos, espera_s=round(espera, 2),
                    duracion_s=round(max(total - espera, 0.0)),
                    resultado=resultado, carga_1m=carga, modo="completa")
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
            fila["avisos"] = avisos
        _anotar_conteo(fila, salida)
        _guardar_log_rojo(project, fila, salida)
        _registrar_gate(project, fila)
    _verdes(project, tree, marcar=True)
    return tip



def _verificar_gate(project: str, tip: str):
    """(codigo, politica, salida): corre el gate y devuelve la salida combinada.

    No lanza por rojo (codigo != 0; el llamador decide con `fallos`); el
    TopeExcedido se propaga (el gate queda rojo por tope). Punto 6: la salida
    vuelve para identificar los módulos que fallaron (antes se imprimía y se
    perdía); `gate()` la reemite tal cual por stdout.
    """
    import contextlib
    import gestion
    import io
    tope = _tope_gate(project)
    comando = gestion.gate(project)
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        if comando is None:
            verifier = Path(project) / "scripts/verificar-commit.sh"
            if not verifier.is_file():
                raise ValueError('sin gate para el proyecto: declara gate = "<comando>" en .scrum.toml '
                                 "o agrega scripts/verificar-commit.sh")
            codigo, salida = _correr_con_tope(["bash", str(verifier), tip], project, None, tope)
            if salida:
                sys.stdout.write(salida)
            politica = None
        else:
            codigo, politica = _correr_en_temporal(project, tip, comando, tope=tope,
                                                   despues=lambda temporal: _politica_tests(project, temporal))
    return codigo, politica, buf.getvalue()


# Punto 6 (gate incremental, dueño 2026-11-20): la selección vive aquí y la
# única lista de compartidos es COMPARTIDOS (junto a ES_TEST, un solo lugar).
_FALLO_RE = re.compile(r"^(?:FAIL|ERROR): .+$", re.MULTILINE)
# unittest delimita cada detalle de fallo con una línea de 70 '=' antes del
# encabezado FAIL/ERROR. Ese marco es del runner principal, no de los
# `OK`/`FAILED` que puedan intercalar subprocesos anidados en el traceback.
_ENCABEZADO_FALLO_RE = re.compile(r"^={20,}[ \t]*\r?\n((?:FAIL|ERROR): .+)$", re.MULTILINE)



def _fallos_unittest(salida: str) -> list | None:
    """Líneas FAIL/ERROR del runner principal (el de más tests): sin JUnit el
    conteo dice «2 fallidos» pero no dice cuáles; ignora resúmenes anidados."""
    ran = list(_RAN_RE.finditer(salida or ""))
    if not ran:
        return None
    fin = max(ran, key=lambda m: int(m.group(1))).start()
    # Ancla el inicio en el encabezado real de unittest, no en el último
    # resumen: una corrida anidada puede imprimir su `OK` entre el FAIL de la
    # principal y el `Ran N` principal y, antes, eso dejaba el rango vacío.
    marca = _ENCABEZADO_FALLO_RE.search(salida, 0, fin)
    if marca:
        inicio = marca.start(1)
    else:
        resumenes = list(_RESUMEN_RE.finditer(salida, 0, fin))
        inicio = resumenes[-1].end() if resumenes else 0
    return [m.group(0).strip() for m in _FALLO_RE.finditer(salida, inicio, fin)] or None



_RAN_RE = re.compile(r"^Ran (\d+) tests? in ", re.MULTILINE)
_RESUMEN_RE = re.compile(r"^(?:OK|FAILED)\b(?: \(([^)]*)\))?", re.MULTILINE)


def _conteo_unittest(salida: str) -> dict | None:
    """{corridos, fallidos, errores, saltados} de la corrida principal de unittest.

    La salida trae corridas anidadas (tests que lanzan subprocesos y su "Ran 1
    test") y stdout/stderr intercalados: las anidadas pueden quedar DESPUÉS de
    la principal. La principal es la `Ran N tests` de mayor N (contiene a las
    demás), y el resumen es el `OK`/`FAILED (...)` que la sigue. None si no se
    puede parsear.
    """
    ran = list(_RAN_RE.finditer(salida or ""))
    if not ran:
        return None
    principal = max(ran, key=lambda m: int(m.group(1)))
    resumen = _RESUMEN_RE.search(salida, principal.end())
    if resumen is None:
        return None
    cuentas = dict(re.findall(r"(\w+)=(\d+)", resumen.group(1) or ""))
    return {"corridos": int(principal.group(1)), "fallidos": int(cuentas.get("failures", 0)),
            "errores": int(cuentas.get("errors", 0)), "saltados": int(cuentas.get("skipped", 0))}


def _anotar_conteo(fila: dict, salida: str) -> None:
    """Agrega `tests` (conteo de la corrida principal) a la fila.

    Sin conteo: null, y un aviso si hubo salida que no se pudo leer (salida vacía: tope o
    comando que no emite unittest; no hay nada que avisar).
    """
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
    for m in modulos:
        if not m or not re.fullmatch(r"[A-Za-z_]\w*", m):
            return None
    forma = _forma_descubrimiento(comando)
    if forma is None:
        return None
    python, banderas, dirdesc = forma
    return [python, "-m", "unittest", *banderas, *modulos], dirdesc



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
    globales = set()
    for ruta in pys:
        try:
            texto = git(project, "show", f"{head}:{ruta}")
        except ValueError:
            continue
        importa[ruta] = _imports_de(texto)
        if _CANDADO_GLOBAL_RE.search(texto):
            globales.add(Path(ruta).stem)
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
    import gestion
    ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
    nombre = os.path.basename(os.path.abspath(project))
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return None
    hallada = None
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if fila.get("proyecto") != nombre or fila.get("pr") != pr:
            continue
        if fila.get("sha") != base or fila.get("etapa") is not None:
            continue
        if fila.get("resultado") not in ("ok", "rojo"):
            continue
        if fila.get("fallos") is None:
            continue
        hallada = fila
    return hallada



def _seleccion_gate(project: str, base: str | None, head: str, pr: int) -> tuple:
    """("completa", motivo) o ("incremental", desde, modulos). Gate selectivo (QTEST-6 paso 8).

    Todo PR corre solo los tests que importan DIRECTO lo que cambió respecto de
    origin/main (más los tests cambiados). La red de lo indirecto es la suite
    completa sobre main después del merge (decisión merge-sin-regate). Suite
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
                       pr: int | None = None, gate_base: str | None = None, clase: str = "mejora") -> str:
    """Gate incremental tras una corrección (punto 6): corre solo `modulos`.

    El head debe descender del `base` con gate completo (lo garantiza
    `_seleccion_gate`). Si pasa, la fila queda `ok-incremental` con `sha`,
    `tree`, `base` y `modulos` (referencia al gate completo base); si no,
    rojo con etapa incremental. Comparte la caché verde por árbol con el
    gate completo.
    Sin JUnit: la corrida selectiva no genera el reporte completo, así que la
    fila trae `modulos` en vez de `junit`/`avisos`.
    """
    import contextlib
    import gestion
    import io
    import shlex
    tip = _commit(project, tip)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    if _verdes(project, tree):
        return tip  # mismo árbol ya verde: no se re-corre
    comando = gestion.gate(project)
    reescrito = _comando_incremental(comando, modulos)
    if reescrito is None:
        print("[gate-incremental] gate no reescribible al correr: suite completa")
        return gate(project, tip, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase)
    argv, dirdesc = reescrito
    print(f"[gate-incremental] base {base[:12]}: {' '.join(modulos)}")
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado = "rojo"
    fallos = None
    espera = 0.0
    salida = ""
    anterior = os.environ.get("PYTHONPATH")
    try:
        import suite_semaforo
        with suite_semaforo.con_cupo(preferente=clase == "bug") as espera:
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                codigo = _correr_en_temporal(project, tip, shlex.join(argv), extra_env={
                    "PYTHONPATH": dirdesc + (os.pathsep + anterior if anterior else "")})
            salida = buf.getvalue()
            if salida:
                sys.stdout.write(salida)
            if codigo:
                resultado = "rojo"
                fallos = _fallos_unittest(salida)
                raise ValueError(f"gate incremental rechazado ({codigo}); se conserva el worktree")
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
            "duracion_s": round(max(total - espera, 0.0)),
            "resultado": resultado, "fallos": fallos, "carga_1m": carga,
            "modo": "incremental"}
        _anotar_conteo(fila, salida)
        _guardar_log_rojo(project, fila, salida)
        _registrar_gate(project, fila)
    _verdes(project, tree, marcar=True)
    return tip



def _gate_registro(project: str, head: str, base: str | None, ticket: str | None = None,
                   pr: int | None = None, gate_base: str | None = None,
                   clase: str = "mejora") -> str:
    """Suite completa o incremental según `_seleccion_gate` (punto 6).

    `gate_base` (MERGE-SIN-REGATE) es el main sobre el que pasa el gate y
    queda en la fila para la vía rápida; `clase` (PREFERENTES) es la prioridad
    al pedir cupo en cualquier camino; ambos valen en cualquier camino.
    """
    seleccion = _seleccion_gate(project, base, head, pr)
    if seleccion[0] == "incremental":
        _, base_sha, modulos = seleccion
        print(f"[gate-seleccion] incremental sobre {base_sha[:12]}: {' '.join(modulos)}")
        return _gate_incremental(project, head, modulos, base_sha, ticket=ticket, pr=pr,
                                 gate_base=gate_base, clase=clase)
    print(f"[gate-seleccion] completa: {seleccion[1]}")
    return gate(project, head, ticket=ticket, pr=pr, gate_base=gate_base, clase=clase)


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
                        despues=None, extra_env=None):
    """Corre `comando` en un worktree temporal limpio de `tip` (bajo el semáforo
    de suites: un cupo por proceso, ver `suite_semaforo`) y lo retira.
    `preparar(directorio)` ajusta el árbol antes de correr; devuelve el código de salida.
    Pasado el tope (argumento `tope`, o `gate_tope_s` de umbrales) mata el process group y lanza
    TopeExcedido: el gate queda rojo y nunca se guarda verde en la caché.
    `despues(temporal)` corre antes de retirar el temporal y su retorno viaja
    con el código: sin `despues` devuelve el código; con `despues` devuelve
    (código, retorno de `despues`).
    El hijo hereda el cupo solo cuando el gate lo pasa explícitamente
    (`SCRUM_SUITE_SLOT` + `SCRUM_SUITE_HIJA` inyectados en su entorno, que
    el guard consume de un solo uso): una suite anidada que no es hija del
    gate ve el entorno limpio y cuenta su propio cupo (P7-R2)."""
    if tope is None:
        tope = _tope_gate(project)
    import suite_semaforo
    with suite_semaforo.con_cupo():
        indice = suite_semaforo.cupo_actual()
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
            if indice is not None:
                entorno[suite_semaforo.SLOT_ENV] = str(indice)
                entorno[suite_semaforo.HIJO_ENV] = "1"
            codigo, salida = _correr_con_tope(["sh", "-c", comando], temporal, entorno, tope)
            if salida:
                sys.stdout.write(salida)
            if despues is None:
                return codigo
            return codigo, despues(temporal)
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
                     regate: str | None = None) -> None:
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
               carga, duracion: float, resultado: str, motivo: str | None = None) -> None:
    fila: dict = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "rojo-sin-fix",
        "duracion_s": round(duracion),
        "resultado": resultado, "carga_1m": carga}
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

    Devuelve None (detecta) o el motivo de excepción (refactor sin cambio de
    comportamiento, declarado con --sin-rojo en registrar-pr). Sin tests que
    correr y sin motivo, si ningún test falla sin el fix, o si la corrida
    acotada no corrió ningún test (QTEST-4: pase vacuo), rechaza: no registra.
    Un colgado (tope) no prueba nada: deja su fila y rechaza (fail-closed).
    La prosa (.md) no es producción: un PR solo de prosa no corre el rojo y devuelve None sin fila.
    """
    motivo = (sin_rojo or "").strip() or None
    base = _commit(project, base)
    head = _commit(project, head)
    veredicto = _rojo_cacheado(project, base, head)
    if veredicto == "detecta":
        return None
    if veredicto == "excepcion":
        if motivo is None:
            raise ValueError("rojo sin el fix: el par ya quedó exceptuado pero la excepción se declara "
                             'en cada registro con --sin-rojo "<motivo>"; no se registra')
        return motivo
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    carga = _carga_1m()
    t0 = time.monotonic()
    if motivo is not None:
        _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "excepcion", motivo)
        _cachear_rojo(project, base, head, "excepcion", motivo)
        return motivo
    rutas = _tests_del_pr(project, base, head)
    modulos = _modulos_unittest(rutas)
    if not modulos:
        if _solo_prosa(project, base, head): return None  # ROJO-PROSA: solo prosa, no corre el rojo
        raise ValueError(
            "rojo sin el fix: el PR no agrega ni modifica tests ejecutables sobre la base. "
            "Agrega al menos un test que falle sin el fix, o declara la excepción de refactor "
            'sin cambio de comportamiento con --sin-rojo "<motivo>" en registrar-pr; no se registra')
    if shutil.which("python3") is None:
        raise ValueError("rojo sin el fix: sin python3 no se pueden correr los tests del PR; no se registra")
    muestra = ", ".join(modulos[:3]) + (" …" if len(modulos) > 3 else "")

    def superponer(directorio: str) -> None:
        for ruta in rutas:
            if not ruta.endswith(".py"):
                continue
            destino = Path(directorio, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(git(project, "show", f"{head}:{ruta}"))

    try:
        # QTEST-4 en el rojo acotado (fusión con main): la salida se captura
        # para detectar la suite vacía; un 0 tests con código 0 es un pase
        # vacuo, no un rojo confirmado.
        import contextlib
        import io
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            codigo = _correr_en_temporal(project, base, "python3 -m unittest " + " ".join(modulos),
                                         superponer)
        salida = buf.getvalue()
        if salida:
            sys.stdout.write(salida)
    except TopeExcedido:
        _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "tope")
        raise ValueError("rojo sin el fix: la corrida acotada excedió el tope; no prueba nada "
                         "y no se registra") from None
    if _suite_vacia(codigo, salida):
        _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "vacia")
        raise ValueError(
            "rojo sin el fix: la corrida acotada sobre la base no corrió ningún test "
            f"(código {codigo}) sobre ({muestra}): el candado pasaría sin haber probado nada. "
            "Agrega un test que detecte el cambio, o declara la excepción con "
            '--sin-rojo "<motivo>" en registrar-pr; no se registra')
    _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "ok" if codigo == 0 else "rojo")
    if codigo != 0:
        _cachear_rojo(project, base, head, "detecta")
        return None
    raise ValueError(f"rojo sin el fix: los tests del PR pasan sobre la base ({muestra}). "
                     "Ningún test detecta el cambio: agrega uno que falle sin él, o declara "
                     'la excepción con --sin-rojo "<motivo>" en registrar-pr; no se registra')



def _candados_borrados(project: str, base: str, head: str, candados_ok: str | None = None) -> str | None:
    """El diff neto base..head no debe borrar aserciones sin motivo explícito (CANDADOS-GATE, dueño M-344).

    Reutiliza scripts/candados.py: se conecta, no se reescribe. Un solo diff
    neto: lo borrado y reescrito dentro del PR (rework de su propio test,
    revert revertido, merge de sincronización) no cuenta. Devuelve el motivo
    saneado (para el recibo) o None; sin motivo y con borrados netos, rechaza el merge.
    """
    import candados
    motivo = (candados_ok or "").strip()
    borrados = candados.removed_net(project, _commit(project, base), _commit(project, head))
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
    """G del head gateado: `gate_base` de su última fila verde de gate.

    Completo (sin etapa, ok), incremental (ok-incremental) o entrega (pr null,
    identificado por sha, ok). La entrega no exige pr: la vía de reúso tras
    entregar necesita su G. None sin G (filas viejas o head sin gate): sin
    vía rápida.
    """
    import gestion
    ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
    nombre = os.path.basename(os.path.abspath(project))
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return None
    base = None
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        etapa = fila.get("etapa")
        if fila.get("proyecto") != nombre or fila.get("sha") != head:
            continue
        if etapa not in (None, "incremental", "entrega"):
            continue
        # Entrega: pr null, se identifica por sha (la vía de reúso la necesita).
        if etapa != "entrega" and fila.get("pr") != pr:
            continue
        esperado = "ok-incremental" if etapa == "incremental" else "ok"
        if fila.get("resultado") != esperado or not fila.get("gate_base"):
            continue
        base = fila["gate_base"]
    return base


def _via_sin_regate(project: str, number: int, revisado: str, main: str, gate_sha: str | None = None) -> tuple:
    """(True, G, "") si el head atrasado mergea sin regate; si no, (False, causa, detalle).

    G = el main sobre el que pasó su gate ok (de la fila del gate); M = los
    archivos cambiados en main desde G; P = los del PR entre su merge-base y
    el head. Vía rápida solo si G sigue ancestro de ambos, `git merge-tree`
    funde limpio (lo verifica el llamador), M ∩ P = ∅ y nadie toca
    COMPARTIDOS (la misma lista del gate incremental P6).
    `gate_sha`: SHA del gate a buscar (default `revisado`; en registro, el entregado).
    """
    g = _gate_base_de(project, number, gate_sha or revisado)
    if g is None:
        return False, "sin-gate", "sin gate registrado para este head"
    if not _ancestor(project, g, main) or not _ancestor(project, g, revisado):
        return False, "sin-gate", "el main del gate ya no es ancestro"
    base = git(project, "merge-base", main, revisado)
    m = {l for l in git(project, "diff", "--name-only", "--no-renames", g, main).splitlines()
         if l.strip()}
    p = {l for l in git(project, "diff", "--name-only", "--no-renames", base, revisado).splitlines()
         if l.strip()}
    solape = sorted(m & p)
    if solape:
        detalle = ", ".join(solape[:5]) + (" …" if len(solape) > 5 else "")
        return False, "solapamiento", detalle
    tocados = sorted((m | p) & COMPARTIDOS)
    if tocados:
        return False, "compartidos", ", ".join(tocados)
    return True, g, ""



def _prs_tras_verde(project: str, sha: str) -> tuple:
    """(último main verde | None, [#PRs]) entrados a main desde ese verde.

    El último verde es la última fila `etapa: main-post-merge` con resultado
    ok; los PR salen de los merge commits (`pull request #N`) entre ese sha y
    el actual. Sin verde previo, los últimos 20 merges. Best-effort: si git
    falla, (None, []).
    """
    import gestion
    ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
    nombre = os.path.basename(os.path.abspath(project))
    ultimo = None
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        lineas = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if (fila.get("proyecto") == nombre and fila.get("etapa") == "main-post-merge"
                and fila.get("resultado") == "ok" and fila.get("sha")):
            ultimo = fila["sha"]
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



def _avisar_rojo_en_main(root: str, project: str, sha: str, ticket: str | None,
                         pr: int | None, pm: str | None) -> str:
    """Aviso [rojo-en-main] al PO, a claude y al PM del PR. Devuelve el texto."""
    import inbox
    ultimo, prs = _prs_tras_verde(project, sha)
    base_txt = f"último main verde {ultimo[:12]}" if ultimo else "sin main verde previo registrado"
    prs_txt = ", ".join(f"#{n}" for n in prs) if prs else "sin identificar"
    texto = (f"[bloqueo] [rojo-en-main] {sha[:12]}: el gate de main-post-merge salió rojo "
             f"tras el merge del PR #{pr} ({ticket or 'sin ticket'}); {base_txt}; "
             f"PR entrados desde entonces: {prs_txt}. Revisa y revierte si corresponde.")
    for buzon in dict.fromkeys(["PO", "claude", *([pm] if pm else [])]):
        inbox.send(root, buzon, "mergear", texto)
    return texto



def gate_main_post_merge(project: str, sha: str, ticket: str | None = None,
                         pr: int | None = None, root: str | None = None,
                         pm: str | None = None) -> str:
    """Gate de main tras el merge, sin bloquear (MERGE-SIN-REGATE punto 2).

    Corre el gate sobre el nuevo origin/main con su propio cupo del semáforo
    (vía `gate`; el semáforo aún no tiene niveles, eso es PREFERENTES) y deja
    su fila `etapa: main-post-merge`. En rojo avisa [rojo-en-main] al PO, a
    claude y al PM del PR. Devuelve ok|rojo; no lanza (vive en segundo plano).
    """
    try:
        gate(project, sha, ticket=ticket, pr=pr, etapa="main-post-merge", gate_base=sha)
    except ValueError:
        if root is not None:
            _avisar_rojo_en_main(root, project, sha, ticket, pr, pm)
        return "rojo"
    return "ok"
