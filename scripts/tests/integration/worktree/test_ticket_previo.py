"""Candado TICKET-PREVIO: aviso de margen bajo el tope.

1. `lanzables()` agrega `alertas` (informativas, `motivo` intacto): una por
   archivo de Files listado en una entrada R5 de `frontera.txt` con margen bajo el umbral.
La línea huérfana al descartar vive en Rust
(`crates/relay-cli/tests/descartar_huerfana_cli.rs`).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent

import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import core.projects as proyectos  # noqa: E402
import repo_base  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _git(repo, *args):
    return repo_base.ejecutar(repo, *args)


@integracion
@lento("real `relay lanzables` binary: launchable readers have no unit double")
class MargenTopeTest(unittest.TestCase):
    """El aviso viaja en la fila única que consumen `check` y `lanzar`."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.repo = self.base / "app"
        self.repo.mkdir()
        (self.repo / "scripts").mkdir()
        self.gestion = self.base / "g"
        self.root = self.gestion / "inbox"
        self.root.mkdir(parents=True)
        (self.gestion / "epic-Q" / "tickets").mkdir(parents=True)
        self.casa = self.base / "home"
        self.casa.mkdir()
        self._env = mock.patch.dict(os.environ, {"AGENT_RELAY_DIR": str(self.casa)})
        self._env.start()
        self._cupo = mock.patch.object(wake_nucleo, "puede_lanzar", return_value=(True, ""))
        self._cupo.start()
        proyectos.registrar(str(self.repo), str(self.gestion), casa=str(self.casa))
        (self.root / ".pm-sessions.json").write_text(
            json.dumps({"PM-a": {"id": "ses-A", "harness": "opencode"}}))
        self._status([])

    def tearDown(self):
        self._cupo.stop()
        self._env.stop()
        self.tmp.cleanup()

    def _status(self, tickets):
        cab = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")
        filas = "".join(f"| {t} algo | pm/a | - | pending | - | - | 2026-11-26 12:00 |\n"
                        for t in tickets)
        (self.gestion / "epic-Q" / "STATUS.md").write_text("# STATUS Q\n\n" + cab + filas)

    def _ticket(self, ticket, archivos):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        (self.gestion / "epic-Q" / "tickets" / (ticket + ".md")).write_text(cuerpo)

    def _lineas(self, texto):
        (self.repo / "scripts" / "frontera.txt").write_text(texto)

    def _archivo(self, ruta, n):
        destino = self.repo / ruta
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text("".join(f"linea {i}\n" for i in range(n)))

    def _fila(self, ticket="QQ-A"):
        return {r["ticket"]: r for r in lanzables.lanzables(str(self.gestion))}[ticket]

    def test_archivo_a_diez_lineas_del_tope_produce_alerta_que_lo_nombra(self):
        self._lineas("R5 scripts/app.py:20  # T-1\n")
        self._archivo("scripts/app.py", 10)  # margen 10 < umbrales.margen_alerta
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        fila = self._fila()
        alertas = fila["alertas"]
        self.assertEqual(len(alertas), 1)
        self.assertIn("scripts/app.py", alertas[0])
        self.assertIn("10 lineas", alertas[0])
        self.assertIn("tope 20", alertas[0])
        self.assertEqual(fila["files"], ["scripts/app.py"])
        self.assertIsNone(fila["motivo"])

    def test_margen_amplio_no_alerta(self):
        self._lineas("R5 scripts/app.py:200  # T-1\n")
        self._archivo("scripts/app.py", 10)  # margen 190
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        self.assertEqual(self._fila()["alertas"], [])

    def test_archivo_fuera_de_tope_no_alerta(self):
        self._lineas("R5 scripts/otro.py:20  # T-1\n")
        self._archivo("scripts/app.py", 10)
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        self.assertEqual(self._fila()["alertas"], [])

    def test_sin_frontera_no_alerta_ni_rompe(self):
        self._archivo("scripts/app.py", 10)
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        self.assertEqual(self._fila()["alertas"], [])


if __name__ == "__main__":
    unittest.main()
