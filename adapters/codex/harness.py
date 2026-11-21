"""Puerto del harness codex (LANZAR-PUERTO, paso 4 de la arquitectura núcleo/adapters).

2026-11-21 (dueño): los devs pueden lanzarse en codex. Implementa el contrato de
`scripts/harness.py` y declara BASICA y LANZAR:

- `lanzar(pedido)`: `codex exec --json` en el directorio del pedido; devuelve el
  `thread_id` del evento `thread.started` (verificado con codex-cli 0.171.0). El
  proceso, el recibo y la suelta del turno los pone la política con las claves
  `ejecutar` y `al_observar` del pedido (ver `harness.lanzar_proceso`).
- `estado(sid)`: ocupada/inactiva con el driver de despertar (EJEC-0E). Solo la
  política sabe si el proceso existe, así que nunca informa `muerta`.
- `sesiones`, `encontrar` y `enviar` reusan el registro único de sesiones y la
  cola nativa de ese mismo driver.
"""
from __future__ import annotations

import datetime
import importlib.util
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import pm_sessions  # noqa: E402

CAPACIDADES = frozenset({puerto.BASICA, puerto.LANZAR})
# Modelo cuando el pedido no trae uno (`modelo_codex` en .scrum.toml; verificado 2026-11-21).
MODELO_POR_DEFECTO = "gpt-6-luna"
NOMBRE = "codex"


def crear(root: str, capacidades=None):
    return Codex(root, capacidades)


def _wake():
    """El driver de despertar (mismo directorio), cargado por ruta."""
    spec = importlib.util.spec_from_file_location(
        "adapter_wake", os.path.join(os.path.dirname(os.path.abspath(__file__)), "wake.py"))
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


def _session_id(linea: str) -> str | None:
    try:
        evento = json.loads(linea)
    except ValueError:
        return None
    if isinstance(evento, dict) and evento.get("type") == "thread.started":
        sid = evento.get("thread_id")
        return sid if isinstance(sid, str) and sid else None
    return None


class Codex(puerto.Harness):
    CAPACIDADES = CAPACIDADES

    def sesiones(self, root: str) -> list:
        self._pide("sesiones", root)
        return [{"id": e["id"], "rol": "pm", "buzon": buzon, "ticket": None, "padre": None,
                 "directorio": None}
                for buzon, e in sorted(pm_sessions.registry(root).items())
                if isinstance(e, dict) and e.get("harness") == NOMBRE and e.get("id")]

    def encontrar(self, root: str, buzon: str):
        self._pide("encontrar", root)
        return _wake().encontrar_sesion(root, buzon)

    def estado(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.BASICA, "estado")
        ocupada = _wake().sesion_ocupada(sid)
        return {"estado": "ocupada" if ocupada else "inactiva",
                "desde": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        if self.estado(sid)["estado"] == "ocupada":
            raise puerto.SesionOcupada(sid)
        return _wake().entregar_aviso(self._root, "dev", sid, texto)

    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = pedido.get("binario") or _wake().codex_bin()
        if not binario:
            raise FileNotFoundError("no hay binario codex (PATH, CODEX_BIN o el bundle de la app)")
        # Sin sandbox ni aprobaciones, igual que el dev de opencode: hace commit en el
        # .git del checkout principal, escribe el reporte en gestión y corre la suite.
        cmd = [binario, "exec", "--json", "-m", pedido.get("modelo") or MODELO_POR_DEFECTO,
               "-C", pedido["directorio"], "--dangerously-bypass-approvals-and-sandbox"]
        return puerto.lanzar_proceso(pedido, cmd, _session_id)
