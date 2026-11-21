"""Puerto del harness codex para el lanzador (LANZAR-PUERTO).

2026-11-21 (dueño): con la cuota de OpenCode Go agotada, los devs pueden
lanzarse en codex. El lanzador (adapters/opencode/lanzar.py) sigue siendo el
dueño del proceso (reserva, recibo, suelta del turno, reap); este módulo solo
aporta lo propio de codex, que el lanzador pide por nombre de harness (dato del
pedido, nunca literal):

- `comando(pedido, modelo)`: el argv de `codex exec` en el worktree del pedido.
- `session_id(linea)`: el id de la sesión en el stream `--json`
  (`{"type":"thread.started","thread_id":"<uuid>"}`, verificado 2026-11-21 con
  codex-cli 0.171.0).
- `ocupada(sid)`: si la sesión tiene turno activo (reusa el driver de despertar,
  EJEC-0E); el lanzador lo usa para contar cupo, porque no hay DB de opencode
  que mirar.

No declara capacidades del puerto: `lanzar` del contrato devolvería el sid
arrancando el proceso, y eso lo gobierna el lanzador.
"""
from __future__ import annotations

import importlib.util
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402

CAPACIDADES = frozenset()
# Modelo cuando el proyecto no declara `modelo_codex` en .scrum.toml (verificado 2026-11-21).
MODELO_POR_DEFECTO = "gpt-6-luna"


def crear(root: str, capacidades=None):
    return puerto.Harness(root, capacidades)


def _wake():
    """El driver de despertar (mismo directorio), cargado por ruta."""
    spec = importlib.util.spec_from_file_location(
        "adapter_wake", os.path.join(os.path.dirname(os.path.abspath(__file__)), "wake.py"))
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


def comando(pedido: dict, modelo: str | None = None, binario: str | None = None) -> list[str]:
    """argv de `codex exec` para el pedido; el prompt se agrega al final.

    Sin sandbox ni aprobaciones, igual que el dev de opencode: el dev hace commit
    en el worktree (escribe en el .git del checkout principal), escribe el
    reporte en gestión y corre la suite, todo fuera de un workspace-write.
    """
    binario = binario or _wake().codex_bin()
    if not binario:
        raise FileNotFoundError("no hay binario codex (PATH, CODEX_BIN o el bundle de la app)")
    return [binario, "exec", "--json", "-m", modelo or MODELO_POR_DEFECTO,
            "-C", pedido["directory"], "--dangerously-bypass-approvals-and-sandbox"]


def session_id(linea: str) -> str | None:
    try:
        evento = json.loads(linea)
    except ValueError:
        return None
    if isinstance(evento, dict) and evento.get("type") == "thread.started":
        sid = evento.get("thread_id")
        return sid if isinstance(sid, str) and sid else None
    return None


def ocupada(sid: str) -> bool:
    return _wake().sesion_ocupada(sid)
