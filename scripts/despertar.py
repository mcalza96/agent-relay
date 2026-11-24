#!/usr/bin/env python3
"""Nucleo unico del despertar contra el puerto (paso 3 WAKE-PUERTO, R2 M-432).

Lee el unico buzon->{harness, id} (`.pm-sessions.json`) y despierta por el
puerto del harness (`Harness.encontrar/estado/enviar`, mismo bucle que los
drivers) en vez de lanzar `adapters/<harness>/wake.py` en un subproceso: un
solo nucleo de wake, misma politica y mismo comportamiento. Sin registro o
sin puerto: linea en `.wakes.log` y sale 0 (hook+check, decision 5).
`--reap` pasa tal cual al driver de opencode (0G, fuera del ticket).

Alta por `inbox.py registrar` (gana la ultima); `migrar()` normaliza in-situ
(plano o sin harness = opencode) y borra los legados por harness. El unico
reutiliza `.pm-sessions.json`: ningun dotfile nuevo. El reparto lee el
harness de los datos, nunca de un literal en este archivo.
"""
from __future__ import annotations

import contextlib
import glob
import io
import json
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import despertar_nucleo as nucleo  # noqa: E402
import barrido_lider  # noqa: E402
import harness as puerto  # noqa: E402
import costo_fondo  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import relay  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

try:
    import gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

HARNESS_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def _harness_de_legado(path: str) -> str | None:
    """El harness de un registro heredado, o None si no es uno.

    Generico para no nombrar harnesses: el reparto solo lee los datos. `pm`
    nombro siempre a opencode; el resto del nombre es el harness.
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
    """Normaliza el unico in-situ, absorbe los legados y los borra.

    Idempotente: lo registrado gana; sin nada que hacer, no reescribe.
    """
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        cambio = False
        for buzon, entry in list(records.items()):
            if isinstance(entry, str):
                if entry:
                    records[buzon] = {"harness": "opencode", "id": entry}
                    cambio = True
            elif (isinstance(entry, dict) and entry.get("id")
                    and "harness" not in entry):
                entry["harness"] = "opencode"
                cambio = True
        legados = sorted(_entradas_legado(root), key=lambda e: e[4], reverse=True)
        for path, buzon, harness, sid, _ in legados:
            if inbox.plain(buzon) not in records:
                records[inbox.plain(buzon)] = {"harness": harness, "id": sid}
                cambio = True
        vistos = {e[0] for e in legados}
        for path in glob.glob(os.path.join(root, ".*-sessions.json")):
            if _harness_de_legado(path) is not None:
                vistos.add(path)
        if cambio or vistos:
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
    """(harness, sid) del buzon. Plano o sin harness (legado opencode) vale opencode."""
    entry = pm_sessions.registry(root).get(inbox.plain(buzon))
    if isinstance(entry, str):
        return ("opencode", entry) if entry else (None, None)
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


def _dir_adapters() -> str:
    return os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                         "..", "adapters"))


def _crear_puerto(harness: str, root: str):
    """El puerto del harness, cargado por ruta desde los datos (nunca un literal)."""
    return puerto.cargar(_dir_adapters(), harness).crear(root)


def _espera(u: dict, harness: str) -> tuple[float, float]:
    """(espera, intervalo) ante ocupada para el harness, desde umbrales.

    Las claves salen de los datos (`{harness}_wait_s/_poll_s` o
    `{harness}_espera_s/_intervalo_s`); sin par conocido, el historico mas
    comun (30 min / 20 s). Sin literales de harness en el codigo.
    """
    for espera_k, intervalo_k in ((f"{harness}_wait_s", f"{harness}_poll_s"),
                                 (f"{harness}_espera_s", f"{harness}_intervalo_s")):
        if espera_k in u and intervalo_k in u:
            return u[espera_k], u[intervalo_k]
    datos = u or umbrales.POR_DEFECTO
    esperas = [v for k, v in datos.items() if k.endswith(("_wait_s", "_espera_s"))]
    intervalos = [v for k, v in datos.items() if k.endswith(("_poll_s", "_intervalo_s"))]
    return max(esperas), min(intervalos)


def _encontrar(h, root: str, buzon: str):
    """El sid del buzon segun el puerto, o None (ante el error se cae a
    hook+check en vez de romper el watcher, igual que los drivers)."""
    try:
        return h.encontrar(root, buzon)
    except Exception:
        return None


def _ocupada(h, sid: str) -> bool:
    """Si la sesion tiene un turno activo. Ante la duda cuenta libre: el
    puerto prohibe interferir por construccion (`enviar` se niega ante
    ocupada), igual que los drivers."""
    try:
        est = h.estado(sid)
    except Exception:
        return False
    return isinstance(est, dict) and est.get("estado") == "ocupada"


def _entregar(h, root: str, buzon: str, sid: str, texto: str) -> bool:
    """Lleva el aviso por el puerto. La carrera (se ocupo tras la espera) se
    niega en silencio como en los drivers; el resto deja linea y no despierta."""
    try:
        return bool(h.enviar(sid, texto))
    except puerto.SesionOcupada:
        return False
    except Exception as e:
        nucleo.registrar(root, buzon, f"wake failed for {sid}: {e}")
        return False


def _linea_registro(root: str, buzon: str) -> str | None:
    """La línea del buzón en el registro único; el PO (o un legado) no tiene."""
    entry = pm_sessions.registry(root).get(buzon)
    return entry.get("linea") if isinstance(entry, dict) else None


@contextlib.contextmanager
def _identidad_turno(buzon: str, linea: str | None):
    """Exporta la identidad del turno a todo lo que el harness lance.

    El despertar común la fija; ningún adapter pone un buzón a mano. Se
    restaura al salir para no filtrar identidad entre buzones del watcher.
    """
    claves = ("AGENT_RELAY_BUZON", "PM_LINE")
    previos = {clave: os.environ.get(clave) for clave in claves}
    try:
        os.environ["AGENT_RELAY_BUZON"] = buzon
        if linea:
            os.environ["PM_LINE"] = str(linea)
        else:
            os.environ.pop("PM_LINE", None)
        yield
    finally:
        for clave, valor in previos.items():
            if valor is None:
                os.environ.pop(clave, None)
            else:
                os.environ[clave] = valor


def _raiz_ancla(root: str) -> str:
    """La raíz que `relay ancla` necesita para encontrar el foco del proyecto."""
    proyecto = os.path.dirname(os.path.abspath(root))
    foco = os.path.join(proyecto, "focus")
    return foco if os.path.isfile(os.path.join(foco, "PROJECT.md")) else proyecto


def _con_ancla(proyecto: str, construir) -> str:
    """Antepone la salida de `relay ancla` al texto del turno, en proceso.

    El mismo comando que usan los hooks, sin subproceso: los tests unitarios
    no lanzan procesos y el formato sigue teniendo un solo dueño.
    """
    with contextlib.redirect_stdout(io.StringIO()) as captura:
        relay.main(["ancla", proyecto])
    ancla = captura.getvalue().rstrip()
    texto = construir()
    return f"{ancla}\n\n{texto}" if ancla else texto


def debe_despertar(root: str, buzon: str) -> bool:
    """Pre-chequeo barato del despertar (chokepoint DESPERTAR-SIN-SESION).

    Misma regla que `_despertar` decide tras arrancar Python: el buzon tiene
    sesion registrada (`resolver`, plano o sin harness = opencode) y tiene
    no-leidos. `inbox.js` (`debeDespertar`) la duplica para no lanzar el
    proceso; `test_despertar_sin_sesion` fija que ambas coinciden.
    """
    buzon = inbox.plain(buzon)
    harness, _ = resolver(root, buzon)
    if harness is None:
        return False
    return any(m.unread for m in inbox.messages(root, buzon))


def despertar(root: str, buzon: str, crear=None, espera: float | None = None,
              intervalo: float | None = None) -> tuple[int, str | None]:
    """(rc, linea): despierta por el puerto del buzon o explica por que no.

    Un solo nucleo contra `Harness.encontrar/estado/enviar` con el bucle de
    `despertar_nucleo` (misma politica que los drivers: sin no-leidos no hay
    wake, dedup de anunciados, espera ante ocupada, candado por buzon,
    registro en `.wakes.log`). `crear(harness, root)` y la espera solo existen
    para los dobles de los tests (igual que el `run` de cada driver).
    """
    t0 = costo_fondo.ahora_ms()
    try:
        return _despertar(root, buzon, t0, crear, espera, intervalo)
    except Exception:
        costo_fondo.anotar("despertar", root, t0, "error",
                           buzon=inbox.plain(buzon))
        raise


def _despertar(root: str, buzon: str, t0: float, crear=None,
               espera: float | None = None,
               intervalo: float | None = None) -> tuple[int, str | None]:
    """Cuerpo de `despertar` (la envoltura anota la pasada en costo-fondo)."""
    migrar(root)
    buzon = inbox.plain(buzon)
    harness, _ = resolver(root, buzon)
    if harness is None:
        costo_fondo.anotar("despertar", root, t0,
                           "omitido: no hay sesion registrada (hook+check)",
                           buzon=buzon)
        return 0, f"skipped: no hay sesion registrada para {buzon} (hook+check)"
    try:
        h = crear(harness, root) if crear is not None else _crear_puerto(harness, root)
    except (LookupError, ValueError) as e:
        what = f"skipped: {buzon} sin puerto para {harness}, cae a hook+check"
        nucleo.registrar(root, buzon, f"{what} ({e})")
        costo_fondo.anotar("despertar", root, t0, costo_fondo.clasificar(what),
                           buzon=buzon)
        return 0, what
    # COSTO-FONDO: sin nada que entregar no se lee la base ni se espera: el
    # bucle diría lo mismo ("nothing new unread") tras el scan de sesiones.
    # Va tras crear el puerto para no cambiar el error "sin puerto" (lo
    # cubren test_despertar y test_despertar_puerto).
    if not any(m.unread for m in inbox.messages(root, buzon)):
        costo_fondo.anotar("despertar", root, t0, "omitido: sin-no-leidos",
                           buzon=buzon)
        return 0, "nothing new unread"
    if espera is None or intervalo is None:
        u = umbrales.leer(root)
        esp, inter = _espera(u, harness)
        espera = esp if espera is None else espera
        intervalo = inter if intervalo is None else intervalo
    with _identidad_turno(buzon, _linea_registro(root, buzon)):
        with nucleo.candado_buzon(root, buzon) as libre:
            if not libre:
                costo_fondo.anotar("despertar", root, t0, "omitido: another waker is on it",
                                   buzon=buzon)
                return 0, "another waker is on it"
            proyecto = _raiz_ancla(root)
            linea = nucleo.bucle_despertar(
                root, buzon,
                no_leidos=lambda: [m for m in inbox.messages(root, buzon) if m.unread],
                anunciados=lambda sid: nucleo.ids_anunciados(root, buzon, sid),
                encontrar_sesion=lambda: _encontrar(h, root, buzon),
                ocupada=lambda sid: _ocupada(h, sid),
                construir_aviso=lambda ids: _con_ancla(proyecto, lambda: (
                    inbox.resumen_wake(root, buzon) or nucleo.AVISO.format(
                        pm=buzon, ids=", ".join(ids),
                        script=os.path.abspath(inbox.__file__), root=root))),
                entregar=lambda sid, texto: _entregar(h, root, buzon, sid, texto),
                registrar_decision=lambda what: nucleo.registrar(root, buzon, what),
                mensaje_sin_sesion=lambda: f"skipped: no hay sesion {harness} para {buzon} (hook+check)",
                observar_ronda=lambda msgs: wake_nucleo._stale_bloqueos(root, buzon, msgs),
                avisar_sin_sesion=lambda msgs: wake_nucleo._notify_po_bloqueo(
                    root, buzon, msgs, "sin sesion"),
                espera=espera, intervalo=intervalo, dormir=time.sleep, ahora=time.monotonic)
    costo_fondo.anotar("despertar", root, t0, costo_fondo.clasificar(linea),
                       buzon=buzon)
    return 0, linea


def reap(repo: str, resto: list[str], correr=None):
    """`--reap` pasa tal cual al driver de opencode (EJEC-0G, sin cambios).

    COSTO-FONDO: la pasada que se va a omitir no arranca otro Python. El
    liderazgo y el intervalo se deciden aquí, con los mismos mensajes que
    `wake.py --reap` escribiría; solo la pasada real (o el candado tomado,
    que decide el segundo proceso) encadena `wake.py`.
    """
    t0 = costo_fondo.ahora_ms()
    try:
        root = raiz_buzon(repo) if os.path.isdir(repo) else None
    except (Exception, SystemExit):
        root = None
    if root is not None and os.path.isdir(root):
        try:
            if not barrido_lider.soy_lider(root):
                msg = "no es líder, se omite este reap"
                wake_nucleo.log(root, "reap", msg)
                costo_fondo.anotar("reap", root, t0, "omitido: no-lider")
                print(msg)
                return 0
        except Exception:
            pass
        if not costo_fondo.debe_correr_reap(root):
            msg = costo_fondo.texto_intervalo()
            wake_nucleo.log(root, "reap", msg)
            costo_fondo.anotar("reap", root, t0, "omitido: intervalo")
            print(msg)
            return 0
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
