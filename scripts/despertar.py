#!/usr/bin/env python3
"""Despachador buzon->driver del despertar de sesiones inactivas (EJEC-0H).

Lee el registro unico buzon->{harness,id} (REGISTRO, en la raiz del buzon)
y llama al driver del harness (`adapters/<harness>/wake.py <buzon> <PM>`).
`inbox.js` lo invoca en vez de `adapters/opencode/wake.py`: el reparto vive
aqui, no en el vigilante. Contra aceptado por el dueno (decision §EJEC-0H):
el vigilante sigue corriendo en el servicio de opencode.

- Sin registro para el buzon, sin driver para el harness, o con sesion de la
  app de escritorio (deteccion `es_de_app` del driver de 0D): no despierta;
  deja linea en `.wakes.log` y sale 0. `inbox.py check` atrapa lo no leido
  (decision 5: hook+check, sin inventar mecanismos).
- `despertar.py --reap <repo> [--en-seco]` pasa tal cual al driver de
  opencode (EJEC-0G, fuera del ticket): el intervalo de `inbox.js` no cambia.

Alta y relevo: `inbox.py registrar` escribe el registro (gana la ultima);
`migrar()` copia los registros heredados (`.*-sessions.json`) sin borrarlos:
los drivers siguen leyendo los suyos y este reparto solo elige a cual llamar.
El nombre del harness siempre viene de los datos (el registro o el nombre del
legado), nunca de un literal en este archivo.
"""
from __future__ import annotations

import glob
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import despertar_nucleo as nucleo  # noqa: E402
import inbox  # noqa: E402

try:
    import gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

REGISTRO = ".sessions.json"
HARNESS_RE = re.compile(r"^[a-z][a-z0-9-]*$")
# opencode conserva su alta propia (`wake.py --pm`): el registro unico no la duplica.
SOLO_VIA_DRIVER = {"opencode"}


def ruta_registro(root: str) -> str:
    return os.path.join(root, REGISTRO)


def registro_unico(root: str) -> dict:
    try:
        with open(ruta_registro(root), encoding="utf-8") as f:
            data = json.load(f)
    except (FileNotFoundError, ValueError):
        return {}
    return data if isinstance(data, dict) else {}


def _guardar(root: str, records: dict) -> None:
    with tempfile.NamedTemporaryFile(mode="w", dir=root, delete=False,
                                     encoding="utf-8") as f:
        try:
            json.dump(records, f, ensure_ascii=False, indent=2, sort_keys=True)
            f.write("\n")
            f.flush()
            os.replace(f.name, ruta_registro(root))
        finally:
            try:
                os.unlink(f.name)
            except OSError:
                pass


def _harness_de_legado(path: str) -> str | None:
    """El harness que nombra un registro heredado, o None si no es uno."""
    base = os.path.basename(path)
    if base == REGISTRO or not base.startswith(".") or not base.endswith("-sessions.json"):
        return None
    stem = base[1:-len("-sessions.json")]
    return "opencode" if stem == "pm" else stem


def _entradas_legado(root: str) -> list[tuple[str, str, str, float]]:
    """(buzon, harness, sid, mtime) de los registros heredados."""
    out: list[tuple[str, str, str, float]] = []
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
                out.append((buzon, harness, sid, mtime))
    return out


def migrar(root: str) -> dict:
    """Copia al registro unico lo heredado que aun falte. Idempotente: lo ya
    registrado gana siempre (relevo); ante un buzon en dos legados gana el del
    archivo mas reciente (el ultimo registro). No borra los legados."""
    records = registro_unico(root)
    nuevos: dict[str, tuple[str, str, float]] = {}
    for buzon, harness, sid, mtime in _entradas_legado(root):
        if buzon in records:
            continue
        previo = nuevos.get(buzon)
        if previo is None or mtime > previo[2]:
            nuevos[buzon] = (harness, sid, mtime)
    for buzon, (harness, sid, _) in nuevos.items():
        records[buzon] = {"harness": harness, "id": sid}
    if nuevos:
        _guardar(root, records)
    return records


def registrar_sesion(root: str, buzon: str, harness: str, sid: str) -> dict:
    """Alta por la propia sesion. Relevo: gana el ultimo registro."""
    buzon = inbox.plain((buzon or "").strip())
    inbox.path_of(root, buzon)  # valida el nombre
    harness = (harness or "").strip().lower()
    if harness in SOLO_VIA_DRIVER:
        raise ValueError(f"{buzon}: opencode se registra con wake.py --pm, no con registrar")
    if not HARNESS_RE.match(harness):
        raise ValueError(f"harness invalido {harness!r}: usa el de adapters/<harness>/wake.py")
    sid = (sid or "").strip()
    if not sid:
        raise ValueError("falta el id de sesion (--sesion)")
    records = migrar(root)
    records[buzon] = {"harness": harness, "id": sid}
    _guardar(root, records)
    return records[buzon]


def resolver(root: str, buzon: str) -> tuple[str | None, str | None]:
    entry = registro_unico(root).get(inbox.plain(buzon))
    if not isinstance(entry, dict):
        return None, None
    harness, sid = entry.get("harness"), entry.get("id")
    if not harness or not sid:
        return None, None
    return harness, sid


def dir_adapters() -> str:
    propio = os.environ.get("DESPERTAR_ADAPTERS")
    if propio:
        return propio
    return os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "adapters")


def driver_de(harness: str) -> str | None:
    path = os.path.join(dir_adapters(), harness, "wake.py")
    return path if os.path.isfile(path) else None


def sesion_es_de_app(harness: str, sid: str) -> bool:
    """Si la sesion es de la app de escritorio: no se despierta por CLI.

    Usa la deteccion `es_de_app` del driver de 0D, sin reinventarla; ante
    cualquier duda (sin transcript, ilegible, error) cuenta como app: la
    direccion segura es caer a hook+check, nunca despertar de mas. Los demas
    harnesses no tienen esta deteccion y nunca devuelven True aqui.
    """
    if harness != "claude":
        return False
    driver = driver_de(harness)
    if driver is None:
        return False
    try:
        spec = importlib.util.spec_from_file_location("despertar_driver_app", driver)
        modulo = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(modulo)
        return bool(modulo.es_de_app(sid))
    except Exception:
        return True


def despertar(root: str, buzon: str, correr=None) -> tuple[int, str | None]:
    """(rc, linea): ejecuta el driver del buzon o explica por que no.

    Sin registro, sin driver o con sesion de app retorna rc 0 con la linea de
    `skipped` (hook+check cubre el aviso). Si el driver corre, su salida ya va
    al stdout y la linea es None.
    """
    migrar(root)
    buzon = inbox.plain(buzon)
    harness, sid = resolver(root, buzon)
    if harness is None:
        return 0, f"skipped: no hay sesion registrada para {buzon} (hook+check)"
    driver = driver_de(harness)
    if driver is None:
        what = f"skipped: {buzon} sin driver para {harness}, cae a hook+check"
        nucleo.registrar(root, buzon, what)
        return 0, what
    if sid and sesion_es_de_app(harness, sid):
        what = f"skipped: {sid} es sesion de app, cae a hook+check"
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
    cmd = [sys.executable, os.path.join(dir_adapters(), "opencode", "wake.py"),
           "--reap", repo] + resto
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
    buzon = argv[1]
    try:
        inbox.path_of(root, buzon)
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    rc, linea = despertar(root, buzon)
    if linea is not None:
        print(linea)
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
