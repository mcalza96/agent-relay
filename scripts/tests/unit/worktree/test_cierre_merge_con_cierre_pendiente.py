"""MERGE-CIERRE-NO-ROJO: merge en main con cierre fallido no es rojo de gate.

Todo con dobles: ni git, ni gh, ni procesos. Reproduce la fila G-2457/G-2459
(PR 948, head 6f257dd, main ea9812a3): el worktree del pedido tiene 29 entradas
`M ` en el índice, así que `close` falla en `_clean` aunque el merge ya entró.

Candado: la causa nombra los archivos sucios. El cierre pendiente vive en
`relay dev_worktree cerrar_tras_merge` (crates/relay-cli/tests/cerrar_tras_merge_cli.rs).
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gate.queue as gate_cola
import core.config as modulo_gestion
import worktree.state as state
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

PID = "AVISOS-SOLO-CON-ACCION--PM-ejecutable--20261201103828-72394"
TICKET = "AVISOS-SOLO-CON-ACCION"
HEAD = "6f257dd68eb70b211fbe950512b0efb8ace98eab"
MAIN = "ea9812a340f12e5edde5a9830245da5c6f93a38f"
ARCHIVOS = (".agent-relay/proyecto.toml, scripts/board/archive.py, "
            "scripts/gate/queue.py, scripts/worktree/register.py")
MOTIVO = "el worktree tiene cambios sin commit o archivos sin seguimiento: " + ARCHIVOS


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class CierreMergeConCierrePendiente(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.gestion = str(base / "gestion")
        self.root = str(Path(self.gestion) / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.project = str(base / "proj")
        self.entry = {"id": PID, "project": self.project, "ticket": TICKET,
                      "pm": "PM-ejecutable", "branch": f"dev/{PID}",
                      "directory": str(base / "wt"), "base": "c" * 40}

    # 5: la causa literal nombra los archivos que ensucian el worktree.
    def test_lista_de_archivos_en_la_causa_literal(self):
        sucios = "\n".join(f"M  {ruta}" for ruta in ARCHIVOS.split(", "))
        with patch.object(state, "git", return_value=sucios):
            try:
                state._clean(str(self.entry["directory"]))
                error = None
            except ValueError as exc:
                error = str(exc)
        self.assertIsNotNone(error)
        for ruta in ARCHIVOS.split(", "):
            self.assertIn(ruta, error)

    # La fila queda ok con la marca aparte; el drenador no reenvía el aviso.
    def test_fila_de_la_cola_ok_con_cierre_pendiente_marcado(self):
        (Path(self.gestion) / ".sesiones").mkdir(parents=True, exist_ok=True)
        fila = {"id": "G-2457", "seq": 2457, "tipo": "merge", "estado": "corriendo",
                "pr": 948, "ticket": TICKET, "root": self.root, "sha": HEAD, "head": HEAD}
        ruta = Path(self.gestion) / ".sesiones" / "gate-cola.jsonl"
        ruta.write_text(json.dumps(fila, ensure_ascii=False) + "\n", encoding="utf-8")
        pedido = dict(fila, estado="corriendo")
        pendiente = {"pr": 948, "head": HEAD, "main": MAIN, "motivo": MOTIVO}

        def continuar(_pedido):
            return {"estado": "ok", "cierre-pendiente": pendiente}

        with patch.object(gate_cola, "continuar_merge", side_effect=continuar), \
             patch.object(gate_cola, "despertar", lambda gestion: None, create=True):
            estado, detalle = gate_cola.ejecutar_merge(pedido)
        self.assertEqual(estado, "ok")
        self.assertIn(".agent-relay/proyecto.toml", detalle)
        guardada = json.loads(ruta.read_text(encoding="utf-8").splitlines()[0])
        self.assertEqual(guardada["cierre-pendiente"], pendiente)

    # G-2459: un cierre pendiente no abre un segundo gate del mismo merge.
    def test_cierre_pendiente_no_reencola_otro_gate_del_merge(self):
        gestion = Path(self.gestion)
        (gestion / ".sesiones").mkdir(parents=True, exist_ok=True)
        fila = {"id": "G-2457", "seq": 2457, "tipo": "merge", "estado": "ok",
                "pr": 948, "ticket": TICKET, "root": self.root, "sha": HEAD, "head": HEAD,
                "cierre-pendiente": {"pr": 948, "head": HEAD, "main": MAIN,
                                     "motivo": MOTIVO}}
        ruta = gestion / ".sesiones" / "gate-cola.jsonl"
        ruta.write_text(json.dumps(fila, ensure_ascii=False) + "\n", encoding="utf-8")
        with patch.object(modulo_gestion, "raiz_gestion", return_value=self.gestion), \
             patch.object(gate_cola, "despertar", lambda gestion: None, create=True):
            nueva = gate_cola.encolar(self.project, sha=HEAD, tipo="merge",
                                      pr=948, ticket=TICKET, etapa="merge")
        self.assertEqual(nueva["id"], "G-2457")
        self.assertEqual(len(ruta.read_text(encoding="utf-8").splitlines()), 1)


if __name__ == "__main__":
    unittest.main()
