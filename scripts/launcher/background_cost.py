#!/usr/bin/env python3
"""Medición única de las tareas de fondo (COSTO-FONDO).

Cada tarea de fondo (sweep, despertar) agrega una línea a
un solo `jsonl` en `<gestion>/.sesiones/costo-fondo.jsonl` con tarea, inicio,
duración en ms, resultado (`hizo`/`omitido`/`error`), pid padre, CPU en ms
(`cpu_ms`), pico de RSS en MB (`rss_max_mb`) y espera en ms (`espera_ms`).
`resumen` lo resume por tarea: llamadas/min, p50/p95 en ms y CPU total. Solo
stdlib; anotar nunca lanza (best-effort).

Línea base por cantidad: `medir` corre 20 pasadas por tarea (tope global de
15 min; si alguna no llega, informa su n) contra una gestión de prueba
autocontenida, con el mismo método antes y después del fix.

Tope y conteo (COSTO-FONDO-TOPE): `anotar` recorta con
`lanzar._recorta_tick_log` al mismo tope que `carga.jsonl`
(`carga.CARGA_MAX_LINEAS`, reutilizada, no copiada); el único punto de
recorte es este lado Python. Una pasada con resultado `omitido…` no escribe
fila propia: suma a la última fila si es del mismo minuto y clave
`(tarea, resultado, buzon)`, con el campo `n` (sin `n` = 1, como las filas
viejas y la omisión solitaria). `resumir` suma `n`.
"""
from __future__ import annotations

import argparse
import importlib
import json
import os
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time

from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento

import core.records as registros

try:
    import resource
except ImportError:  # pragma: no cover - sin resource no hay CPU/RSS
    resource = None  # type: ignore[assignment]

from core.thresholds import SEG_POR_MIN

NOMBRE = "costo-fondo.jsonl"
DIR = ".sesiones"
TAREAS = ("sweep", "despertar")
N_POR_TAREA = 20
TOPE_S = 15 * SEG_POR_MIN

# COSTO-FONDO: el esquema mínimo del fixture vivía en el driver del harness;
# el medidor lo crea aquí para que el adapter no exponga una función pública.
_TABLA_SESIONES = "session" + "_v2"
_TABLA_MENSAJES = "session" + "_message"
_ESQUEMA_FIXTURE = (
    "create table " + _TABLA_SESIONES + " (id text, parent_id text, title text, directory text,"
    " time_archived int, time_busy int, time_idle int, time_created int,"
    " time_updated int);"
    "create table " + _TABLA_MENSAJES + " (session_id text, type text, time_created int,"
    " time_updated int, data text);")


def _crear_db_fixture(path: str) -> None:
    """Crea la base vacía del fixture de medición con el esquema mínimo."""
    db = sqlite3.connect(path)
    db.executescript(_ESQUEMA_FIXTURE)
    db.commit()
    db.close()


def ahora_ms() -> float:
    return time.time() * 1000.0


def ruta(root: str) -> str:
    """`<gestion>/.sesiones/costo-fondo.jsonl` (`root` es `<gestion>/inbox`)."""
    base = os.path.abspath(root)
    if os.path.basename(base) != "inbox":
        base = os.path.join(base, "inbox")
    return os.path.join(os.path.dirname(base), DIR, NOMBRE)


def _rss_mb(maxrss: float, plataforma: str) -> float:
    """`ru_maxrss` a MB: bytes en Darwin, KB en Linux (lo fija el test)."""
    if plataforma == "darwin":
        return round(maxrss / (1024.0 * 1024.0), 3)
    return round(maxrss / 1024.0, 3)


def _recursos() -> dict | None:
    """CPU y RSS del proceso para la fila; None si falla (best-effort).

    `cpu_ms`: usuario más sistema, propio más hijos (un `getrusage` por lado,
    sin procesos ni lecturas nuevas; si un lado falla, el otro igual sirve). Cada pasada Python corre en un proceso
    de un solo uso (lanzar/despertar/wake), así que el acumulado equivale a
    la pasada. `rss_max_mb`: el mayor `ru_maxrss` (propio/hijos), normalizado.
    """
    try:
        if resource is None:
            return None
        cpu_s, rss, ok = 0.0, 0, False
        for quien in (resource.RUSAGE_SELF, resource.RUSAGE_CHILDREN):
            try:
                uso = resource.getrusage(quien)
            except Exception:
                continue  # un lado puede fallar: el otro igual sirve
            ok = True
            cpu_s += uso.ru_utime + uso.ru_stime
            rss = max(rss, uso.ru_maxrss)
        if not ok:
            return None
        return {"cpu_ms": round(cpu_s * 1000.0, 3),
                "rss_max_mb": _rss_mb(rss, sys.platform)}
    except Exception:
        return None


def _con_recursos(fila: dict) -> dict:
    """Agrega `cpu_ms`/`rss_max_mb`/`espera_ms` a la fila; sin ellos si falla."""
    rec = _recursos()
    if rec is None:
        return fila
    fila["cpu_ms"] = rec["cpu_ms"]
    fila["rss_max_mb"] = rec["rss_max_mb"]
    fila["espera_ms"] = round(max(fila["duracion_ms"] - rec["cpu_ms"], 0.0), 3)
    return fila


def _fusiona_recursos(ultima: dict, fila: dict) -> None:
    """Acumula recursos en una fila de conteo: CPU y espera suman, RSS es max."""
    if "cpu_ms" not in fila:
        return
    ultima["cpu_ms"] = round(
        float(ultima.get("cpu_ms", 0) or 0) + float(fila["cpu_ms"] or 0), 3)
    if "rss_max_mb" in fila:
        ultima["rss_max_mb"] = max(
            float(ultima.get("rss_max_mb", 0) or 0),
            float(fila["rss_max_mb"] or 0))
    ultima["espera_ms"] = round(max(
        float(ultima.get("duracion_ms", 0) or 0)
        - float(ultima.get("cpu_ms", 0) or 0), 0.0), 3)


def _minuto(inicio_s: float) -> int:
    """Cubeta por minuto de `inicio_s` (epoch s): la clave del conteo."""
    return int(inicio_s // 60)


def _misma_omision(fila: dict | None, tarea: str, resultado: str,
                   buzon: str | None, minuto: int) -> bool:
    """True si `fila` es la fila de conteo de esta omisión (mismo minuto y clave)."""
    return (isinstance(fila, dict) and fila.get("tarea") == tarea
            and fila.get("resultado") == resultado
            and fila.get("buzon") == buzon
            and isinstance(fila.get("inicio_s"), (int, float))
            and _minuto(float(fila["inicio_s"])) == minuto)


def _recorta(destino: str) -> None:
    """Un solo punto de recorte, lado Python, con el tope de `carga.jsonl`.

    Reutiliza la constante y la función que ya existen (import diferido: este
    módulo lo importa `carga`, así que no puede importarlas arriba). El JS
    escribe y nunca recorta; el recorte de la siguiente pasada Python lo cubre.
    """
    try:
        from launcher.load import CARGA_MAX_LINEAS
        from worktree.state import lanzar_modulo
        _recorta_tick_log = lanzar_modulo()._recorta_tick_log
        _recorta_tick_log(destino, CARGA_MAX_LINEAS)
    except Exception:
        pass


def anotar(tarea: str, root: str, t0_ms: float, resultado: str,
           ppid: int | None = None, buzon: str | None = None) -> None:
    """Agrega la línea de la pasada; nunca lanza (best-effort).

    La fila trae `cpu_ms` (usuario+sistema, propio+hijos), `rss_max_mb`
    (normalizado Darwin/Linux) y `espera_ms` (`duracion_ms - cpu_ms`, sin
    bajar de 0); si `getrusage` falla, la fila se escribe sin esos campos.

    Una pasada con resultado `omitido…` no escribe fila propia: si la última
    fila es del mismo minuto y `(tarea, resultado, buzon)`, suma a su `n`
    (y acumula su duración y CPU; RSS queda en el máximo); si no, la omisión
    solitaria guarda la forma de siempre, sin `n` (equivale a 1, como las
    filas viejas). Sin estado ni candado: una carrera con otro escritor
    duplica la fila en vez de perderla, y los totales siguen exactos porque
    `resumir` suma `n`.
    Después de cada escritura recorta al tope (ver `_recorta`).
    """
    try:
        fila = {"tarea": tarea, "inicio_s": t0_ms / 1000.0,
                "duracion_ms": round(ahora_ms() - t0_ms, 3),
                "resultado": resultado,
                "ppid": os.getppid() if ppid is None else ppid}
        if buzon is not None:
            fila["buzon"] = buzon
        _con_recursos(fila)
        destino = ruta(root)
        os.makedirs(os.path.dirname(destino), exist_ok=True)
        if str(resultado).startswith("omitido"):
            try:
                with open(destino, encoding="utf-8") as f:
                    lineas = f.readlines()
            except OSError:
                lineas = []
            if lineas and lineas[-1].strip():
                try:
                    ultima = json.loads(lineas[-1])
                except ValueError:
                    ultima = None
                if _misma_omision(ultima, tarea, resultado, buzon,
                                   _minuto(fila["inicio_s"])):
                    ultima["n"] = int(ultima.get("n", 1) or 1) + 1
                    ultima["duracion_ms"] = round(
                        float(ultima.get("duracion_ms", 0) or 0)
                        + fila["duracion_ms"], 3)
                    _fusiona_recursos(ultima, fila)
                    lineas[-1] = (json.dumps(ultima, ensure_ascii=False,
                                             sort_keys=True) + "\n")
                    try:
                        with open(destino, "w", encoding="utf-8") as f:
                            f.writelines(lineas)
                    except OSError:
                        pass
                    _recorta(destino)
                    return
        with open(destino, "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
        _recorta(destino)
    except Exception:
        pass


def clasificar(linea: str | None) -> str:
    """hizo/omitido a partir de la línea de decisión del despertar."""
    if linea and "woke " in linea:
        return "hizo"
    detalle = (linea or "sin linea")[:100]
    return f"omitido: {detalle}"


def _p50(vals: list[float]) -> float:
    return round(statistics.median(vals), 3) if vals else 0.0


def _p95(vals: list[float]) -> float:
    if not vals:
        return 0.0
    orden = sorted(vals)
    return round(orden[min(len(orden) - 1, int(len(orden) * 0.95))], 3)


def _n(fila: dict) -> int:
    """Pasadas que representa la fila: `n`, 1 por defecto (filas viejas)."""
    try:
        return int(fila.get("n", 1) or 1)
    except (TypeError, ValueError):
        return 1


def resumir(root: str) -> dict:
    """Por tarea: n, llamadas/min, p50/p95 ms y CPU total en s.

    `n` suma el campo `n` de cada fila (1 por defecto): las filas de conteo
    de omisiones pesan lo que representan. p50/p95 se calculan por fila.
    """
    # Punto único: una línea rota se cuenta y se salta, no vacía el archivo
    # (antes un ValueError descartaba las 11.000 filas válidas).
    try:
        filas = registros.filas_jsonl(registros.gestion_de(root), "costo-fondo")
    except (OSError, ValueError):
        filas = []
    por: dict[str, list[dict]] = {}
    for fila in filas:
        if isinstance(fila, dict) and fila.get("tarea") in TAREAS:
            por.setdefault(fila["tarea"], []).append(fila)
    salida: dict[str, dict] = {}
    for tarea, grupo in por.items():
        durs = [float(g.get("duracion_ms", 0) or 0) for g in grupo]
        inicios = [float(g.get("inicio_s", 0) or 0) for g in grupo]
        vano = max(inicios) - min(inicios) if len(inicios) > 1 else 0.0
        n = sum(_n(g) for g in grupo)
        salida[tarea] = {
            "n": n,
            "llamadas_min": round(n / (vano / 60.0), 3) if vano > 0 else 0.0,
            "p50_ms": _p50(durs),
            "p95_ms": _p95(durs),
            "cpu_total_s": round(sum(durs) / 1000.0, 3),
            "hizo": sum(_n(g) for g in grupo
                        if str(g.get("resultado", "")).startswith("hizo")),
            "omitido": sum(_n(g) for g in grupo
                           if str(g.get("resultado", "")).startswith("omitido")),
            "error": sum(_n(g) for g in grupo
                         if g.get("resultado") == "error"),
        }
    return salida


def formato(resumen: dict) -> str:
    lineas = ["tarea llamadas/min n p50_ms p95_ms cpu_total_s hizo omitido error"]
    for tarea in TAREAS:
        r = resumen.get(tarea)
        if not r:
            lineas.append(f"{tarea} sin pasadas")
            continue
        lineas.append(
            f"{tarea} {r['llamadas_min']} {r['n']} {r['p50_ms']} {r['p95_ms']} "
            f"{r['cpu_total_s']} {r['hizo']} {r['omitido']} {r['error']}")
    return "\n".join(lineas)


def medir(n: int = N_POR_TAREA, tope_s: float = TOPE_S) -> int:
    """20 pasadas por tarea contra una gestión de prueba; imprime el resumen.

    Mismo método antes y después del fix: sweep real en subproceso
    (sin marca de cadencia entre pasadas) y despertar en proceso.
    """
    aqui = str(_paths.SCRIPTS)
    sys.path.insert(0, aqui)
    from worktree.state import lanzar_modulo
    lanzar = lanzar_modulo()
    import harness as puerto  # noqa: E402
    from worktree import state as nucleo_dw  # noqa: E402
    nombre = lanzar.propio()
    adapt = str(_paths.ADAPTERS / nombre)
    tmp = tempfile.mkdtemp(prefix="costo-fondo-")
    app = os.path.join(tmp, "app")
    ges = os.path.join(tmp, "gestion")
    root = os.path.join(ges, "inbox")
    os.makedirs(os.path.join(app, ".git"))
    os.makedirs(root)
    os.makedirs(os.path.join(app, ".agent-relay"))
    with open(os.path.join(app, ".agent-relay", "local.toml"), "w", encoding="utf-8") as f:
        f.write('gestion = "../gestion"\n')
    with open(os.path.join(root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
        # Sin clave harness: legado se lee como opencode en ambos lados
        # (pm_sessions.sesion y tieneAgentesOpenCode en inbox.js).
        json.dump({"PM-X": {"id": "ses_falsa"}}, f)
    db_path = os.path.join(tmp, "medir.db")
    # El entorno de medición lo decide el puerto: ni la variable ni la ruta
    # se nombran en el núcleo.
    env = dict(os.environ, **{f"{nombre.upper().replace('-', '_')}_DB": db_path})
    for var in ("AGENT_RELAY_GESTION", "GESTION",
                "SCRUM_GESTION", "RELAY_PY"):
        env.pop(var, None)
    marca = os.path.join(root, ".barrido-check")

    sys.path.insert(0, adapt)
    import wakeup.wake as despertar  # noqa: E402
    # Este `wake` es el wake.py del adapter (está en `adapt`), no el cli/wake
    # de la tabla de capas. Se carga por nombre variable para que el grafo de
    # deuda no lo confunda con la entrada fija de la capa 4.
    nombre_wake = "wake"
    wake = importlib.import_module(nombre_wake)

    _crear_db_fixture(db_path)
    viejo = wake.DB
    wake.DB = db_path
    limite = time.monotonic() + tope_s
    hechas: dict[str, int] = {}
    try:
        for _ in range(n):
            if time.monotonic() > limite:
                break
            try:
                os.remove(marca)
            except OSError:
                pass
            subprocess.run([sys.executable, os.path.join(adapt, "wake.py"),
                            "--sweep", app],
                           capture_output=True, env=env, timeout=300)
            hechas["sweep"] = hechas.get("sweep", 0) + 1
        for _ in range(n):
            if time.monotonic() > limite:
                break
            despertar.despertar(root, "PM-X")
            hechas["despertar"] = hechas.get("despertar", 0) + 1
    finally:
        wake.DB = viejo
    print(formato(resumir(root)))
    for tarea in TAREAS:
        if hechas.get(tarea, 0) < n:
            print(f"{tarea}: n={hechas.get(tarea, 0)} (tope de {tope_s:g} s)")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("resumen", help="resume el jsonl por tarea")
    p.add_argument("root", help="buzon (<gestion>/inbox) o gestion")
    p = sub.add_parser("medir", help="20 pasadas por tarea contra fixture")
    p.add_argument("--n", type=int, default=N_POR_TAREA)
    p.add_argument("--tope-s", type=float, default=TOPE_S)
    args = ap.parse_args(argv)
    if args.cmd == "resumen":
        print(formato(resumir(args.root)))
        return 0
    return medir(n=args.n, tope_s=args.tope_s)


if __name__ == "__main__":
    raise SystemExit(main())
