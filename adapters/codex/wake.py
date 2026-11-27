#!/usr/bin/env python3
"""Driver Codex del despertar: lectura del home y entrega desacoplada.

Biblioteca interna de `harness.py` (FRONTERA-CERO-PUERTO, P4-A): todo privado,
sin CLI. El bucle, la politica y el registro viven en el nucleo; los numeros,
el registro de sesiones y el `registrar` llegan por el puerto.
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
import harness as puerto  # noqa: E402  (unico modulo de scripts/ permitido)

# Un turno `inProgress` sin actividad reciente es de una sesion muerta; una
# cola encolada que nadie consume tampoco ocupa. Solo el item mas nuevo dentro
# de la ventana de frescura cuenta como ocupada (COLA-RANCIA).
# Cuanto espera el arranque tras entregar: un solo intento, sin reintento.
_ARRANQUE_ESPERA_S = 60
_ARRANQUE_POLL_S = 2

_HARNESS = None


def _harness():
    """El puerto codex (harness.py hermano), por ruta; nunca el nucleo."""
    global _HARNESS
    if _HARNESS is None:
        import importlib.util
        ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "harness.py")
        spec = importlib.util.spec_from_file_location("puerto_codex_compartido", ruta)
        _HARNESS = importlib.util.module_from_spec(spec)
        sys.modules["puerto_codex_compartido"] = _HARNESS
        spec.loader.exec_module(_HARNESS)
    return _HARNESS


def _numeros():
    """Numeros neutrales que el puerto entrega al adapter."""
    return puerto.contexto(None)["numeros"]


def _frescura():
    """Ventana de frescura, con el nombre neutral que entrega el puerto."""
    return _numeros()["ocupada_frescura_s"]


def _codex_bin() -> str | None:
    """Binario codex: PATH o el bundle verificado de la app de escritorio."""
    return (os.environ.get("CODEX_BIN")
            or shutil.which("codex")
            or _bundle_si_existe())


def _bundle_si_existe() -> str | None:
    ruta = "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex"
    return ruta if os.path.exists(ruta) else None


def _codex_home() -> str:
    return os.environ.get("CODEX_HOME", os.path.expanduser("~/.codex"))


def _patrones_rollout(sid: str) -> list[str]:
    """Patrones de rollout del hilo: `.jsonl` y `.jsonl.zst`."""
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
        frescura_s = _frescura()
    ahora_ms = int(time.time() * _numeros()["ms_por_seg"])
    try:
        db = _harness()._db(os.path.join(home, "queue_1.sqlite"))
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
    return ahora_ms - int(filas[0][0]) < frescura_s * _numeros()["ms_por_seg"]


def _turno_en_curso(home: str, sid: str) -> bool:
    try:
        db = _harness()._db(os.path.join(home, "thread_history_1.sqlite"))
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
        frescura_s = _frescura()
    mtimes = []
    for path in _rollouts(home, sid):
        try:
            mtimes.append(os.path.getmtime(path))
        except OSError:
            continue
    return any(ahora - m < frescura_s for m in mtimes)


def _sesion_ocupada(sid: str, home: str | None = None,
                    frescura_s: float | None = None) -> bool:
    """Si la sesion tiene un turno activo (turno reciente o cola fresca)."""
    casa = home or _codex_home()
    if frescura_s is None:
        frescura_s = _frescura()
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
        db = _harness()._db(os.path.join(home, "thread_history_1.sqlite"))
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


def _turno_arranco(home: str, sid: str, entregado_en: float,
                   espera_s: float = _ARRANQUE_ESPERA_S,
                   intervalo_s: float = _ARRANQUE_POLL_S, dormir=None) -> bool:
    """Si el hilo muestra un turno nuevo dentro de la espera tras la entrega."""
    dormir = dormir or time.sleep
    limite = entregado_en + espera_s
    while True:
        if _rollout_novedad(home, sid, entregado_en) or _turno_nuevo(home, sid, entregado_en):
            return True
        if time.time() >= limite:
            return False
        dormir(intervalo_s)


def _entregar_aviso(root: str, pm: str, sid: str, texto: str, runner=None,
                    registrar=None) -> bool:
    """Inicia un turno desacoplado; True significa que el proceso arranco.

    El registro se consulta por el puerto y el `registrar` se inyecta: este
    modulo no importa ni carga nada del nucleo.
    """
    registrar = registrar or (lambda *_a: None)
    registro = puerto.contexto(root)["registro"]
    try:
        entry = registro.registry(root).get(pm)
    except (OSError, ValueError):
        entry = None
    if (not isinstance(entry, dict) or entry.get("harness") != "codex"
            or entry.get("id") != sid or entry.get("creating")):
        registrar(root, pm, f"wake failed for {sid}: session not registered")
        return False
    binario = _codex_bin()
    if not binario:
        return False
    salida = None
    try:
        salida = open(os.path.join(_codex_home(), "wake-exec.log"), "ab")
        lanzador = runner or subprocess.Popen
        lanzador([binario, "exec", "resume", sid, texto,
                  *_harness()._sandbox_flags(), "-m",
                  entry.get("modelo") or _harness().MODELO_POR_DEFECTO],
                 stdin=subprocess.DEVNULL, stdout=salida,
                 stderr=subprocess.STDOUT, start_new_session=True, close_fds=True)
    except OSError as exc:
        registrar(root, pm, f"wake failed for {sid}: {exc}")
        return False
    finally:
        if salida is not None:
            salida.close()
    return True
