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
# Una cola encolada que nadie consume tampoco ocupa (COLA-RANCIA 2026-11-21:
# `queue --resume` avisaba y salia 0 sin arrancar turno; el item rancio dejaba
# el buzon «ocupado» para siempre y el waker esperaba `codex_wait_s` entero):
# solo el item mas nuevo dentro de la ventana de frescura cuenta como ocupada.
#
# Cuanto espera el wake a que el turno arranque tras entregar antes de
# declarar «wake not started» y reintentar. No es umbral de proyecto: vive
# aqui, no en `umbrales.py` (ese dict es un candado literal que test_umbrales
# compara exacto).
ARRANQUE_ESPERA_S = 60
ARRANQUE_POLL_S = 2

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


def _patrones_rollout(sid: str) -> list[str]:
    """Patrones de rollout del hilo: `.jsonl` y `.jsonl.zst`.

    Codex escribia `.jsonl.zst` hasta ~2026-11-17 y desde entonces escribe
    `.jsonl` plano (verificado 2026-11-23 en `~/.codex/sessions`): mirar solo
    el comprimido deja ciega la deteccion de actividad reciente.
    """
    return [f"rollout-*-{sid}.jsonl.zst", f"rollout-*-{sid}.jsonl"]


def _rollouts(home: str, sid: str) -> list[str]:
    vistos: list[str] = []
    for patron in _patrones_rollout(sid):
        try:
            vistos.extend(glob.glob(os.path.join(home, "sessions", "*", "*", "*", patron)))
        except OSError:
            continue
    return vistos


def _cola_reciente(home: str, sid: str, frescura_s: float | None = None) -> bool:
    """Si el item mas nuevo del hilo en la cola esta dentro de la ventana."""
    if frescura_s is None:
        frescura_s = umbrales.POR_DEFECTO["codex_ocupada_frescura_s"]
    ahora_ms = int(time.time() * umbrales.MS_POR_SEG)
    try:
        db = sqlite3.connect(f"file:{os.path.join(home, 'queue_1.sqlite')}?mode=ro", uri=True)
    except sqlite3.Error:
        return False
    try:
        filas = db.execute("select max(created_at_ms) from queued_items where thread_id = ?",
                           (sid,)).fetchall()
    except sqlite3.Error:
        return False
    finally:
        try:
            db.close()
        except Exception:
            pass
    if not filas or filas[0][0] is None:
        return False
    return ahora_ms - int(filas[0][0]) < frescura_s * umbrales.MS_POR_SEG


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
        mtimes = [os.path.getmtime(p) for p in _rollouts(home, sid)]
    except OSError:
        return False
    return any(ahora - m < frescura_s for m in mtimes)


def sesion_ocupada(sid: str, home: str | None = None,
                   frescura_s: float | None = None) -> bool:
    """Si la sesion tiene un turno activo.

    Turno `inProgress` en `thread_history_1.sqlite` con rollout modificado hace
    poco (el `inProgress` solo va rancio: 2026-11-18 el unico es de abril), o
    item en `queue_1.sqlite` mas nuevo que `codex_ocupada_frescura_s`. Una cola
    rancia sin turno en curso cuenta libre: entregar por `exec resume` nunca
    interfiere el turno en curso, asi que fallar-abierto no pisa nada.
    """
    casa = home or codex_home()
    if frescura_s is None:
        frescura_s = umbrales.POR_DEFECTO["codex_ocupada_frescura_s"]
    if _turno_en_curso(casa, sid) and _rollout_reciente(casa, sid, frescura_s=frescura_s):
        return True
    return _cola_reciente(casa, sid, frescura_s=frescura_s)


def _rollout_novedad(home: str, sid: str, entregado_en: float) -> bool:
    """Si el rollout del hilo tiene actividad posterior a la entrega."""
    for p in _rollouts(home, sid):
        try:
            if os.path.getmtime(p) >= entregado_en - 1:
                return True
        except OSError:
            continue
    return False


def _turno_nuevo(home: str, sid: str, entregado_en: float) -> bool:
    """Si `thread_turns` trae una fila del hilo iniciada tras la entrega."""
    try:
        db = sqlite3.connect(f"file:{os.path.join(home, 'thread_history_1.sqlite')}?mode=ro",
                             uri=True)
    except sqlite3.Error:
        return False
    try:
        filas = db.execute("select 1 from thread_turns where thread_id = ?"
                           " and started_at >= ? limit 1",
                           (sid, int(entregado_en))).fetchall()
        return bool(filas)
    except sqlite3.Error:
        return False
    finally:
        try:
            db.close()
        except Exception:
            pass


def turno_arranco(home: str, sid: str, entregado_en: float,
                  espera_s: float = ARRANQUE_ESPERA_S,
                  intervalo_s: float = ARRANQUE_POLL_S, dormir=None) -> bool:
    """Si el hilo muestra un turno nuevo dentro de la espera tras la entrega.

    El `Popen` de `entregar_aviso` solo dice que el proceso arranco, no que el
    turno lo hizo (`queue --resume` salia 0 sin arrancar nada: COLA-RANCIA).
    Sin DB o sin rollout legible cuenta como no arrancado: el wake reintenta
    en vez de registrar «woke» en falso y el correo sigue sin leer.
    """
    dormir = dormir or time.sleep
    limite = entregado_en + espera_s
    while True:
        if _rollout_novedad(home, sid, entregado_en) or _turno_nuevo(home, sid, entregado_en):
            return True
        if time.time() >= limite:
            return False
        dormir(intervalo_s)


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
        casa = codex_home()
        def entregar(sid, texto):
            # El spawn solo dice que el proceso arranco; el turno tiene que
            # mostrarse en el rollout. Sin arranque verificado no hay «woke»:
            # se reintenta una vez por `exec resume` y, si tampoco arranca,
            # el correo sigue sin leer para el proximo barrido (COLA-RANCIA:
            # la cola rancia ya no bloquea, asi que reintentar no espera).
            entregado_en = time.time()
            if entregar_aviso(root, pm, sid, texto) and turno_arranco(casa, sid, entregado_en):
                return True
            nucleo.registrar(root, pm, f"wake not started for {sid}; retrying exec resume")
            entregado_en = time.time()
            if entregar_aviso(root, pm, sid, texto) and turno_arranco(casa, sid, entregado_en):
                return True
            nucleo.registrar(root, pm, f"wake not sent for {sid}; mail remains unread")
            return False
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
