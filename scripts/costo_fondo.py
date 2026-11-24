#!/usr/bin/env python3
"""Medición única de las tareas de fondo (COSTO-FONDO).

Cada tarea de fondo (tick, reap, sweep, despertar, carga) agrega una línea a
un solo `jsonl` en `<gestion>/.sesiones/costo-fondo.jsonl` con tarea, inicio,
duración en ms, resultado (`hizo`/`omitido`/`error`) y pid padre. `resumen` lo
resume por tarea: llamadas/min, p50/p95 en ms y CPU total. Solo stdlib; anotar
nunca lanza (best-effort, como `carga.registrar`).

Línea base por cantidad: `medir` corre 20 pasadas por tarea (tope global de
15 min; si alguna no llega, informa su n) contra una gestión de prueba
autocontenida, con el mismo método antes y después del fix.
"""
from __future__ import annotations

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time

from umbrales import SEG_POR_MIN

NOMBRE = "costo-fondo.jsonl"
DIR = ".sesiones"
TAREAS = ("tick", "reap", "sweep", "despertar", "carga")
N_POR_TAREA = 20
TOPE_S = 15 * SEG_POR_MIN


def ahora_ms() -> float:
    return time.time() * 1000.0


def ruta(root: str) -> str:
    """`<gestion>/.sesiones/costo-fondo.jsonl` (`root` es `<gestion>/inbox`)."""
    base = os.path.abspath(root)
    if os.path.basename(base) != "inbox":
        base = os.path.join(base, "inbox")
    return os.path.join(os.path.dirname(base), DIR, NOMBRE)


def anotar(tarea: str, root: str, t0_ms: float, resultado: str,
           ppid: int | None = None, buzon: str | None = None) -> None:
    """Agrega la línea de la pasada; nunca lanza (best-effort)."""
    try:
        fila = {"tarea": tarea, "inicio_s": t0_ms / 1000.0,
                "duracion_ms": round(ahora_ms() - t0_ms, 3),
                "resultado": resultado,
                "ppid": os.getppid() if ppid is None else ppid}
        if buzon is not None:
            fila["buzon"] = buzon
        destino = ruta(root)
        os.makedirs(os.path.dirname(destino), exist_ok=True)
        with open(destino, "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    except Exception:
        pass


def debe_correr_reap(root: str, ahora_s: float | None = None,
                     intervalo_s: float | None = None) -> bool:
    """True si el reap debe correr (sin fila reciente en reap.jsonl).

    Misma regla que `wake._reap_debe_correr`, pero solo stdlib y sin importar
    wake (la usa `despertar.reap` y la reimplementa `inbox.js` para decidir SIN
    arrancar Python: el intervalo vive en `umbrales.reap_intervalo_s` y el test
    fija que la constante JS sea la misma).
    """
    if intervalo_s is None:
        from umbrales import reap_intervalo_s
        intervalo_s = reap_intervalo_s
    ahora = time.time() if ahora_s is None else ahora_s
    buzon = os.path.abspath(root)
    fuente = os.path.join(os.path.dirname(buzon), DIR, "reap.jsonl")
    try:
        with open(fuente, encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
    except (OSError, ValueError):
        return True
    for fila in reversed(filas):
        if isinstance(fila, dict) and fila.get("buzon") == buzon:
            try:
                return (ahora - float(fila.get("ts", 0))) >= intervalo_s
            except (TypeError, ValueError):
                return True
    return True


def clasificar(linea: str | None) -> str:
    """hizo/omitido a partir de la línea de decisión del despertar."""
    if linea and "woke " in linea:
        return "hizo"
    detalle = (linea or "sin linea")[:100]
    return f"omitido: {detalle}"


def texto_intervalo() -> str:
    """La línea del guard de intervalo, idéntica la escriba quien la escriba."""
    from umbrales import reap_intervalo_s
    return (f"reap omitido: intervalo de {reap_intervalo_s // SEG_POR_MIN} min "
            f"sin evidencia de pasadas < 5 s en reap.jsonl")


def _p50(vals: list[float]) -> float:
    return round(statistics.median(vals), 3) if vals else 0.0


def _p95(vals: list[float]) -> float:
    if not vals:
        return 0.0
    orden = sorted(vals)
    return round(orden[min(len(orden) - 1, int(len(orden) * 0.95))], 3)


def resumir(root: str) -> dict:
    """Por tarea: n, llamadas/min, p50/p95 ms y CPU total en s."""
    try:
        with open(ruta(root), encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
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
        salida[tarea] = {
            "n": len(grupo),
            "llamadas_min": round(len(grupo) / (vano / 60.0), 3) if vano > 0 else 0.0,
            "p50_ms": _p50(durs),
            "p95_ms": _p95(durs),
            "cpu_total_s": round(sum(durs) / 1000.0, 3),
            "hizo": sum(1 for g in grupo if str(g.get("resultado", "")).startswith("hizo")),
            "omitido": sum(1 for g in grupo if str(g.get("resultado", "")).startswith("omitido")),
            "error": sum(1 for g in grupo if g.get("resultado") == "error"),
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


def _dir_driver() -> str:
    """Dir del driver que implementa la pasada de tick (hoy el único con lanzar.py)."""
    base = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "adapters")
    cands = sorted(d for d in os.listdir(base)
                   if os.path.isfile(os.path.join(base, d, "lanzar.py")))
    if not cands:
        raise RuntimeError("sin driver con lanzar.py en adapters/")
    return os.path.join(base, cands[0])


def medir(n: int = N_POR_TAREA, tope_s: float = TOPE_S) -> int:
    """20 pasadas por tarea contra una gestión de prueba; imprime el resumen.

    Mismo método antes y después del fix: tick y reap por sus entradas reales
    en subproceso (con costo de arranque incluido), sweep real en subproceso
    (sin marca de cadencia entre pasadas), despertar y carga en proceso.
    """
    aqui = os.path.dirname(os.path.abspath(__file__))
    adapt = _dir_driver()
    tmp = tempfile.mkdtemp(prefix="costo-fondo-")
    app = os.path.join(tmp, "app")
    ges = os.path.join(tmp, "gestion")
    root = os.path.join(ges, "inbox")
    os.makedirs(os.path.join(app, ".git"))
    os.makedirs(root)
    with open(os.path.join(app, ".scrum.toml"), "w", encoding="utf-8") as f:
        f.write('gestion = "../gestion"\n')
    with open(os.path.join(root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
        # Sin clave harness: legado se lee como opencode en ambos lados
        # (pm_sessions.sesion y tieneAgentesOpenCode en inbox.js).
        json.dump({"PM-X": {"id": "ses_falsa"}}, f)
    db_path = os.path.join(tmp, "medir.db")
    env = dict(os.environ, OPENCODE_DB=db_path,
               AGENT_RELAY_BARRIDO_DIR=os.path.join(tmp, "barrido"))
    for var in ("AGENT_RELAY_LIDER_PID", "AGENT_RELAY_GESTION", "GESTION",
                "SCRUM_GESTION", "RELAY_PY"):
        env.pop(var, None)
    marca = os.path.join(root, ".barrido-check")

    sys.path.insert(0, aqui)
    sys.path.insert(0, adapt)
    import despertar  # noqa: E402
    import carga  # noqa: E402
    import wake  # noqa: E402

    wake.crear_db_fixture(db_path)
    viejos = (wake.DB, os.environ.get("AGENT_RELAY_BARRIDO_DIR"))
    wake.DB = db_path
    os.environ["AGENT_RELAY_BARRIDO_DIR"] = os.path.join(tmp, "barrido")
    limite = time.monotonic() + tope_s
    hechas: dict[str, int] = {}
    try:
        for _ in range(n):
            if time.monotonic() > limite:
                break
            subprocess.run([sys.executable, os.path.join(adapt, "lanzar.py"),
                            root, "--repo", app],
                           capture_output=True, env=env, timeout=120)
            hechas["tick"] = hechas.get("tick", 0) + 1
        for _ in range(n):
            if time.monotonic() > limite:
                break
            subprocess.run([sys.executable, os.path.join(aqui, "relay.py"),
                            "despertar", "--reap", app],
                           capture_output=True, env=env, timeout=120)
            hechas["reap"] = hechas.get("reap", 0) + 1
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
        for _ in range(n):
            if time.monotonic() > limite:
                break
            carga.registrar(root)
            hechas["carga"] = hechas.get("carga", 0) + 1
    finally:
        wake.DB, _ = viejos[0], None
        if viejos[1] is None:
            os.environ.pop("AGENT_RELAY_BARRIDO_DIR", None)
        else:
            os.environ["AGENT_RELAY_BARRIDO_DIR"] = viejos[1]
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
