#!/usr/bin/env python3
"""Driver Codex del despertar de sesiones inactivas (EJEC-0E).

Las 3 operaciones del harness (spec `decisiones/despertar-multi-harness-2026-11-18.md`):
todo lo propio de Codex vive aqui; la decision de cuando despertar vive en
`scripts/despertar_nucleo.py`, que solo recibe estas operaciones inyectadas.

- encontrar_sesion(root, pm): del buzon a la sesion (registro unico
  `inbox/.pm-sessions.json`, EJEC-0H; solo vale el harness codex).
- sesion_ocupada(sid): si tiene turno activo (cola pendiente o turno en curso con
  actividad reciente; `inProgress` solo va rancio: verificado 2026-11-18).
- entregar_aviso(root, pm, sid, texto): inicia el turno con
  (`codex exec resume <id> <txt>`) desacoplado.
"""
from __future__ import annotations

import glob
import os
import shutil
import sqlite3
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import despertar_nucleo as nucleo  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import vigilar  # noqa: E402
import wake_nucleo  # noqa: E402
# Un turno `inProgress` sin actividad reciente es de una sesion muerta (verificado
# 2026-11-18: el unico inProgress, 019d8731-9eba-7390-8838-d519a64cf145, es del
# 2026-04-13 con su rollout intacto desde entonces): pasado esto, cuenta libre.

TEXT = nucleo.AVISO
_HARNESS = None


def _harness():
    """Carga el módulo del adapter que contiene defaults y flags compartidos."""
    global _HARNESS
    if _HARNESS is None:
        import importlib.util
        ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "harness.py")
        spec = importlib.util.spec_from_file_location("puerto_codex_compartido", ruta)
        _HARNESS = importlib.util.module_from_spec(spec)
        sys.modules["puerto_codex_compartido"] = _HARNESS
        spec.loader.exec_module(_HARNESS)
    return _HARNESS


def codex_bin() -> str | None:
    """Binario codex: PATH o el bundle verificado de la app de escritorio."""
    return (os.environ.get("CODEX_BIN")
            or shutil.which("codex")
            or _bundle_si_existe())


def _bundle_si_existe() -> str | None:
    ruta = "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex"
    return ruta if os.path.exists(ruta) else None


def codex_home() -> str:
    return os.environ.get("CODEX_HOME", os.path.expanduser("~/.codex"))


def encontrar_sesion(root: str, pm: str) -> str | None:
    """Del buzon a la sesion de Codex del unico; solo harness codex, nunca otro."""
    try:
        return pm_sessions.sesion(root, inbox.plain(pm), "codex")
    except (OSError, ValueError):
        return None


def _hilos_con_cola(home: str) -> set[str]:
    try:
        db = sqlite3.connect(f"file:{os.path.join(home, 'queue_1.sqlite')}?mode=ro", uri=True)
    except sqlite3.Error:
        return set()
    try:
        return {r[0] for r in db.execute("select distinct thread_id from queued_items")}
    except sqlite3.Error:
        return set()
    finally:
        try:
            db.close()
        except Exception:
            pass


def _turno_en_curso(home: str, sid: str) -> bool:
    try:
        db = sqlite3.connect(f"file:{os.path.join(home, 'thread_history_1.sqlite')}?mode=ro",
                             uri=True)
    except sqlite3.Error:
        return False
    try:
        filas = db.execute("select 1 from thread_turns where thread_id = ?"
                           " and status = 'inProgress' limit 1", (sid,)).fetchall()
        return bool(filas)
    except sqlite3.Error:
        return False
    finally:
        try:
            db.close()
        except Exception:
            pass


def _rollout_reciente(home: str, sid: str, ahora: float | None = None,
                      frescura_s: float | None = None) -> bool:
    ahora = time.time() if ahora is None else ahora
    if frescura_s is None:
        frescura_s = umbrales.POR_DEFECTO["codex_ocupada_frescura_s"]
    patron = os.path.join(home, "sessions", "*", "*", "*", f"rollout-*-{sid}.jsonl.zst")
    try:
        mtimes = [os.path.getmtime(p) for p in glob.glob(patron)]
    except OSError:
        return False
    return any(ahora - m < frescura_s for m in mtimes)


def sesion_ocupada(sid: str, home: str | None = None,
                   frescura_s: float | None = None) -> bool:
    """Si la sesion tiene un turno activo.

    Cola pendiente en `queue_1.sqlite`, o turno `inProgress` en
    `thread_history_1.sqlite` con rollout modificado hace poco (el `inProgress`
    solo va rancio: 2026-11-18 el unico es de abril). Ante la duda (sin base,
    error de lectura) cuenta libre: entregar por la cola nativa nunca interfiere
    el turno en curso, asi que fallar-abierto no pisa nada.
    """
    casa = home or codex_home()
    if sid in _hilos_con_cola(casa):
        return True
    return _turno_en_curso(casa, sid) and _rollout_reciente(casa, sid, frescura_s=frescura_s)


def entregar_aviso(root: str, pm: str, sid: str, texto: str, runner=None) -> bool:
    """Inicia un turno desacoplado; True significa que el proceso arrancó.

    `exec resume` usa el modelo registrado y los flags compartidos del adapter.
    La salida se guarda en un archivo para no dejar una tubería abierta.
    """
    try:
        entry = pm_sessions.registry(root).get(pm)
    except (OSError, ValueError):
        entry = None
    if (not isinstance(entry, dict) or entry.get("harness") != "codex"
            or entry.get("id") != sid or entry.get("creating")):
        nucleo.registrar(root, pm, f"wake failed for {sid}: session not registered")
        return False
    binario = codex_bin()
    if not binario:
        return False
    salida = None
    try:
        salida = open(os.path.join(codex_home(), "wake-exec.log"), "ab")
        lanzador = runner or subprocess.Popen
        lanzador([binario, "exec", "resume", sid, texto,
                  *_harness().sandbox_flags(), "-m",
                  entry.get("modelo") or _harness().MODELO_POR_DEFECTO], stdin=subprocess.DEVNULL,
                 stdout=salida, stderr=subprocess.STDOUT, start_new_session=True,
                 close_fds=True)
    except OSError as exc:
        nucleo.registrar(root, pm, f"wake failed for {sid}: {exc}")
        return False
    finally:
        if salida is not None:
            salida.close()
    return True


def run(root: str, pm: str, wait: float | None = None, poll: float | None = None, send=None) -> str:
    """Despierta la sesion Codex del buzon mientras lleguen ids nuevos sin leer."""
    u = umbrales.leer(root)  # igual que opencode hasta que el dueño diga otro (reporte EJEC-0E)
    if wait is None:
        wait = u["codex_wait_s"]
    if poll is None:
        poll = u["codex_poll_s"]
    with nucleo.candado_buzon(root, pm) as libre:
        if not libre:
            return "another waker is on it"
        script = os.path.abspath(inbox.__file__)
        ocupada = lambda sid: sesion_ocupada(sid, frescura_s=u["codex_ocupada_frescura_s"])
        def entregar(sid, texto):
            iniciado = entregar_aviso(root, pm, sid, texto)
            if not iniciado:
                nucleo.registrar(root, pm, f"wake not sent for {sid}; mail remains unread")
            return iniciado
        return nucleo.bucle_despertar(
            root, pm,
            no_leidos=lambda: [m for m in inbox.messages(root, pm) if m.unread],
            anunciados=lambda sid: nucleo.ids_anunciados(root, pm, sid),
            encontrar_sesion=lambda: encontrar_sesion(root, pm),
            ocupada=ocupada,
            construir_aviso=lambda ids: TEXT.format(pm=pm, ids=", ".join(ids),
                                                   script=script, root=root),
            entregar=entregar,
            registrar_decision=lambda what: nucleo.registrar(root, pm, what),
            mensaje_sin_sesion=lambda: "skipped: no codex session registered for this mailbox",
            espera=wait, intervalo=poll, dormir=time.sleep, ahora=time.monotonic)


def _puerto(root: str):
    """El puerto codex (harness.py hermano) por ruta."""
    return _harness().crear(root)


def main(argv: list[str]) -> int:
    if argv[:1] == ["--reap"]:
        if len(argv) not in (2, 3) or (len(argv) == 3 and argv[2] != "--en-seco"):
            print("uso: wake.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        repo = wake_nucleo.repo_arg(argv[1])
        root = wake_nucleo.mailbox_root(repo)
        en_seco = len(argv) == 3
        vigilar.ciclo(_puerto(root), root, en_seco=en_seco)
        return 0
    if len(argv) != 2:
        print(f"uso: {os.path.basename(sys.argv[0])} <buzon> <PM>", file=sys.stderr)
        return 2
    root, pm = argv
    if not os.path.isdir(root):
        print(f"no existe el buzón {root}", file=sys.stderr)
        return 2
    inbox.path_of(root, pm)  # valida el nombre
    print(run(root, pm))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
