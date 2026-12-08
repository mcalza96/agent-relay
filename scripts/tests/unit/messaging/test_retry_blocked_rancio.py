"""RETRY-BLOCKED-RANCIO: un `.json.blocked` con recibo ya terminal no traba el `--retry`.

Semilla del ticket Rust equivalente (MOTOR-RETRY-BLOCKED-RANCIO): el retry con
un `.blocked` cuyo `.delivery` ya está `superseded` (supersedido por otra vía)
debe encolar sin error y retirar el `.blocked` sin transicionar, en vez de
chocar con `superseded → superseded`. Sin el fix, `lanzar(retry=True)` levanta
`ValueError` desde `_superseder_bloqueado`; el test lo captura y falla con
aserción sobre el resultado esperado.
"""
import json
import os
import tempfile
import unittest
from unittest import mock
from pathlib import Path

from messaging import launch_queue  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402 -- puente de messaging.launch_queue
from worktree.state import receipt  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TICKET = "RETRY-BLOCKED-RANCIO"
PM = "PM-test"
BLOQ = f"{TICKET}--{PM}--20261201140000-9"


class RetryBlockedRancioTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        limpia = mock.patch.object(launch_queue, "_linea_limpia")  # la línea no es el criterio
        limpia.start(); self.addCleanup(limpia.stop)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        self.cola = self.root / ".lanzar"
        self.cola.mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        self.project = base / "proyecto"
        self.project.mkdir()
        config_local(self.project).write_text('gestion = "../gestion"\n', encoding="utf-8")
        (self.root / ".lineas" / "n.json").write_text(json.dumps({
            "linea": "n", "pm": PM, "project": os.path.realpath(str(self.project)),
            "branch": "pm/n", "status": "open"}), encoding="utf-8")
        self.prompt = base / "prompt.md"
        self.prompt.write_text(f"TO: dev {TICKET}\n", encoding="utf-8")

    # --- fixture: bloqueo rancio (recibo ya terminal por otra vía) ---------

    def bloqueado_rancio(self, pid=BLOQ, estado="superseded"):
        (self.cola / f"{pid}.json.blocked").write_text(json.dumps({
            "id": pid, "ticket": TICKET, "pm": PM,
            "status": "blocked", "retry": False}), encoding="utf-8")
        receipt(str(self.root), pid).write_text(json.dumps({
            "id": pid, "ticket": TICKET, "pm": PM, "status": estado}), encoding="utf-8")

    def lanzar(self, *, retry=False):
        return inbox.lanzar(str(self.root), PM, TICKET, str(self.prompt),
                            project=str(self.project), linea="n", retry=retry)

    # --- criterio 1: retry encola sin error, .blocked retirado -------------

    def test_retry_con_bloqueado_rancio_superseded_encola_y_retira(self):
        self.bloqueado_rancio()
        try:
            nuevo = self.lanzar(retry=True)
        except ValueError as exc:
            self.fail(f"el retry chocó con un bloqueo rancio: {exc}")
        encolados = sorted(p.name for p in self.cola.glob("*.json"))
        self.assertEqual(encolados, [f"{nuevo}.json"])
        recibo = json.loads(receipt(str(self.root), BLOQ).read_text(encoding="utf-8"))
        self.assertEqual(recibo["status"], "superseded")
        self.assertFalse((self.cola / f"{BLOQ}.json.blocked").exists())

    def test_retry_con_bloqueado_rancio_descartado_encola_sin_transicionar(self):
        self.bloqueado_rancio(estado="descartado")
        try:
            nuevo = self.lanzar(retry=True)
        except ValueError as exc:
            self.fail(f"el retry chocó con un bloqueo rancio: {exc}")
        encolados = sorted(p.name for p in self.cola.glob("*.json"))
        self.assertEqual(encolados, [f"{nuevo}.json"])
        recibo = json.loads(receipt(str(self.root), BLOQ).read_text(encoding="utf-8"))
        self.assertEqual(recibo["status"], "descartado")


if __name__ == "__main__":
    unittest.main()
