#!/usr/bin/env python3
"""Despachador buzon->driver del despertar de sesiones inactivas (EJEC-0H).

Lee el registro unico buzon->{harness, id} (`pm_sessions.REGISTRY`, en la raiz
del buzon) y llama al driver del harness (`adapters/<harness>/wake.py <buzon>
<PM>`). `adapters/opencode/inbox.js` lo invoca en vez de
`adapters/opencode/wake.py`: el reparto vive aqui, no en el vigilante. Contra
aceptado por el dueno (decision §EJEC-0H): el vigilante sigue corriendo en el
servicio de opencode.

- Sin registro para el buzon o sin driver para el harness: no despierta; deja
  linea en `.wakes.log` y sale 0. `inbox.py check` atrapa lo no leido
  (decision 5: hook+check, sin inventar mecanismos).
- La deteccion de sesion de app (`es_de_app` de 0D) vive en el driver de
  Claude Code, que se niega por construccion; el despachador no la duplica.
- `despertar.py --reap <repo> [--en-seco]` pasa tal cual al driver de
  opencode (EJEC-0G, fuera del ticket): el intervalo de `inbox.js` no cambia.

Alta y relevo: `inbox.py registrar` escribe el registro (gana la ultima);
`migrar()` copia los registros heredados por harness (`.*-sessions.json`)
y LOS BORRA: el unico reemplaza a los tres, no suma un cuarto (R1 revertida).
El nombre del harness siempre viene de los datos (el registro o el legado),
nunca de un literal en este archivo.
"""
from __future__ import annotations

import glob
import json
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import despertar_nucleo as nucleo  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402

try:
    import gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

HARNESS_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def _harness_de_legado(path: str) -> str | None:
    """El harness que nombra un registro heredado, o None si no es uno.

    Generico a proposito: el reparto nunca nombra un harness en un literal,
    solo lee el que traen los datos. `pm` nombro siempre a opencode; el resto
    del nombre es el harness.
    """
    base = os.path.basename(path)
    if (base == pm_sessions.REGISTRY or not base.startswith(".")
            or not base.endswith("-sessions.json")):
        return None
    stem = base[1:-len("-sessions.json")]
    if not HARNESS_RE.match(stem):
        return None
    return "opencode" if stem == "pm" else stem


def _entradas_legado(root: str) -> list[tuple[str, str, str, str, float]]:
    """(ruta, buzon, harness, sid, mtime) de los registros heredados que aun existen."""
    out: list[tuple[str, str, str, str, float]] = []
    for path in glob.glob(os.path.join(root, ".*-sessions.json")):
        harness = _harness_de_legado(path)
        if harness is None:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            continue
        if not isinstance(data, dict):
            continue
        try:
            mtime = os.path.getmtime(path)
        except OSError:
            continue
        for buzon, entry in data.items():
            if isinstance(entry, dict):
                if entry.get("creating"):
                    continue  # alta pendiente, aun no es sesion
                sid = entry.get("id")
            else:
                sid = entry
            if isinstance(buzon, str) and isinstance(sid, str) and sid:
                out.append((path, buzon, harness, sid, mtime))
    return out


def migrar(root: str) -> dict:
    """Copia al unico lo heredado que aun falte y borra los tres legados.

    Idempotente: lo ya registrado gana siempre (relevo); ante un buzon en dos
    legados gana el del archivo mas reciente (el ultimo registro). Los legados
    se borran solo despues de guardar el unico.
    """
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        legados = sorted(_entradas_legado(root), key=lambda e: e[4], reverse=True)
        for path, buzon, harness, sid, _ in legados:
            if inbox.plain(buzon) not in records:
                entry = {"harness": harness, "id": sid}
                records[inbox.plain(buzon)] = entry
        vistos = {e[0] for e in legados}
        for path in glob.glob(os.path.join(root, ".*-sessions.json")):
            if _harness_de_legado(path) is not None:
                vistos.add(path)
        if vistos:
            pm_sessions.save(root, records)
            for path in vistos:
                try:
                    os.remove(path)
                except OSError:
                    pass
    return pm_sessions.registry(root)


def registrar_sesion(root: str, buzon: str, harness: str, sid: str) -> dict:
    """Alta por la propia sesion. Relevo: gana el ultimo registro."""
    buzon = inbox.plain((buzon or "").strip())
    inbox.path_of(root, buzon)  # valida el nombre
    harness = (harness or "").strip().lower()
    if harness == "opencode":
        raise ValueError(f"{buzon}: opencode se registra con wake.py --pm, no con registrar")
    if not HARNESS_RE.match(harness):
        raise ValueError(f"harness invalido {harness!r}: usa el de adapters/<harness>/wake.py")
    sid = (sid or "").strip()
    if not sid:
        raise ValueError("falta el id de sesion (--sesion)")
    migrar(root)  # legado al unico, bajo su propio lock
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        records[buzon] = {"harness": harness, "id": sid}
        pm_sessions.save(root, records)
    return records[buzon]


def resolver(root: str, buzon: str) -> tuple[str | None, str | None]:
    """(harness, sid) del buzon. Sin harness (legado opencode) vale opencode."""
    entry = pm_sessions.registry(root).get(inbox.plain(buzon))
    if not isinstance(entry, dict):
        return None, None
    sid = entry.get("id")
    if not sid:
        return None, None
    return entry.get("harness") or "opencode", sid


def driver_de(harness: str) -> str | None:
    path = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                         "..", "adapters", harness, "wake.py"))
    return path if os.path.isfile(path) else None


def despertar(root: str, buzon: str, correr=None) -> tuple[int, str | None]:
    """(rc, linea): ejecuta el driver del buzon o explica por que no.

    Sin registro o sin driver retorna rc 0 con la linea de `skipped`
    (hook+check cubre el aviso). Si el driver corre, su salida ya va al
    stdout y la linea es None.
    """
    migrar(root)
    buzon = inbox.plain(buzon)
    harness, _ = resolver(root, buzon)
    if harness is None:
        return 0, f"skipped: no hay sesion registrada para {buzon} (hook+check)"
    driver = driver_de(harness)
    if driver is None:
        what = f"skipped: {buzon} sin driver para {harness}, cae a hook+check"
        nucleo.registrar(root, buzon, what)
        return 0, what
    cmd = [sys.executable, driver, root, buzon]
    r = correr(cmd) if correr is not None else subprocess.run(
        cmd, capture_output=True, text=True)
    if r.stdout and r.stdout.strip():
        print(r.stdout.strip())
    if r.stderr and r.stderr.strip():
        print(r.stderr.strip(), file=sys.stderr)
    return r.returncode, None


def reap(repo: str, resto: list[str], correr=None):
    """`--reap` pasa tal cual al driver de opencode (EJEC-0G, sin cambios)."""
    cmd = [sys.executable, driver_de("opencode"), "--reap", repo] + resto
    if correr is not None:
        return correr(cmd)
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.stdout and r.stdout.strip():
        print(r.stdout.strip())
    if r.stderr and r.stderr.strip():
        print(r.stderr.strip(), file=sys.stderr)
    return r.returncode


def raiz_buzon(arg: str) -> str:
    """La carpeta del buzon para un CLI que recibe el repo o el buzon mismo."""
    arg = os.path.abspath(arg)
    if gestion is not None and os.path.exists(os.path.join(arg, ".git")):
        arg = os.path.abspath(gestion.inbox_root(arg))
    if not os.path.isdir(arg):
        raise SystemExit(f"no existe el buzon {arg}")
    return arg


def main(argv: list[str]) -> int:
    if argv[:1] == ["--reap"]:
        if len(argv) not in (2, 3) or (len(argv) == 3 and argv[2] != "--en-seco"):
            print("uso: despertar.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        return reap(os.path.abspath(argv[1]), argv[2:])
    if len(argv) != 2:
        print("uso: despertar.py <buzon> <PM>  |  despertar.py --reap <repo>",
              file=sys.stderr)
        return 2
    root = raiz_buzon(argv[0])
    try:
        inbox.path_of(root, argv[1])
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    rc, linea = despertar(root, inbox.plain(argv[1]))
    if linea is not None:
        print(linea)
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
