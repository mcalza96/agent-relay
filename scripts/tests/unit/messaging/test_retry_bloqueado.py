"""RETRY-BLOQUEADO: un `.json.blocked` no puede trabar un relanzamiento con `--retry`.

Dos criterios sobre la primitiva real `inbox.lanzar` (sin lanzar nada): con
`--retry` el pedido se encola y el bloqueado queda `superseded`; sin `--retry`
sigue rechazando, y un `.json`/`.json.claim` vivo sigue frenando el reintento.
Todo con cola, recibos y proyecto temporales; no hay procesos ni red.
"""
import json
import os
import tempfile
import unittest
from unittest import mock
from pathlib import Path

from messaging import launch_queue  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402 -- puente de messaging.launch_queue
from messaging import store as dw_estado  # noqa: E402
from worktree.state import receipt  # noqa: E402
from integracion import integracion  # noqa: E402 -- refusal runs in the real binary (D-329)
import worktree_fixture  # noqa: E402 -- slow-test marker for the real binary
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TICKET = "RETRY-BLOQUEADO"
PM = "PM-test"
BLOQ = f"{TICKET}--{PM}--20261201140000-1"


class RetryBloqueadoTest(unittest.TestCase):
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

    # --- fixture ---------------------------------------------------------

    def bloqueado(self, sufijo=".json.blocked", pid=BLOQ, *, con_recibo=True):
        (self.cola / f"{pid}{sufijo}").write_text(json.dumps({
            "id": pid, "ticket": TICKET, "pm": PM,
            "status": "blocked", "retry": False}), encoding="utf-8")
        if con_recibo:
            receipt(str(self.root), pid).write_text(json.dumps({
                "id": pid, "ticket": TICKET, "pm": PM, "status": "encolado"}),
                encoding="utf-8")

    def encolados(self):
        return sorted(p.name for p in self.cola.glob("*.json"))

    def lanzar(self, *, retry=False):
        return inbox.lanzar(str(self.root), PM, TICKET, str(self.prompt),
                            project=str(self.project), linea="n", retry=retry)

    def recibo(self, pid=BLOQ):
        return json.loads(receipt(str(self.root), pid).read_text(encoding="utf-8"))

    # --- criterio 1 ------------------------------------------------------

    def test_retry_encola_y_deja_el_bloqueado_terminal(self):
        self.bloqueado()
        self.assertIsNone(inbox.pedido_abierto(str(self.root), TICKET, retry=True))
        self.assertEqual(BLOQ, inbox.pedido_abierto(str(self.root), TICKET))

        nuevo = self.lanzar(retry=True)

        self.assertEqual(self.encolados(), [f"{nuevo}.json"])
        self.assertEqual((self.recibo()["status"], self.recibo().get("superseded_by")),
                         ("superseded", nuevo))
        self.assertEqual(dw_estado.estado_recibo(str(self.root), {"id": BLOQ}), "superseded")

    @integracion  # D-329: the refusal lives in the real binary, not in the double
    @worktree_fixture.lento("binario relay real: el rechazo de duplicados corre en Rust (D-329)")
    def test_sin_retry_sigue_rechazando_y_no_toca_el_recibo(self):
        self.bloqueado()
        antes = self.recibo()
        with self.assertRaisesRegex(ValueError, f"abierto: {BLOQ}"):
            self.lanzar()
        self.assertEqual(self.encolados(), [])
        self.assertEqual(self.recibo(), antes)

    def test_bloqueado_sin_recibo_tambien_queda_terminal(self):
        self.bloqueado(con_recibo=False)
        self.assertIsNone(inbox.pedido_abierto(str(self.root), TICKET, retry=True))
        self.assertFalse(receipt(str(self.root), BLOQ).exists())
        nuevo = self.lanzar(retry=True)
        self.assertEqual((self.recibo()["status"], self.recibo().get("superseded_by")),
                         ("superseded", nuevo))

    # --- criterio 2 ------------------------------------------------------

    @integracion  # D-329: the refusal lives in the real binary, not in the double
    @worktree_fixture.lento("binario relay real: el rechazo de duplicados corre en Rust (D-329)")
    def test_json_vivo_frena_el_retry(self):
        self.bloqueado(sufijo=".json")
        self.assertEqual(BLOQ, inbox.pedido_abierto(str(self.root), TICKET, retry=True))
        with self.assertRaisesRegex(ValueError, f"abierto: {BLOQ}"):
            self.lanzar(retry=True)
        self.assertEqual(self.encolados(), [f"{BLOQ}.json"])

    @integracion  # D-329: the refusal lives in the real binary, not in the double
    @worktree_fixture.lento("binario relay real: el rechazo de duplicados corre en Rust (D-329)")
    def test_claim_vivo_frena_el_retry(self):
        self.bloqueado(sufijo=".json.claim")
        self.assertEqual(BLOQ, inbox.pedido_abierto(str(self.root), TICKET, retry=True))
        with self.assertRaisesRegex(ValueError, f"abierto: {BLOQ}"):
            self.lanzar(retry=True)
        self.assertEqual(self.encolados(), [])


if __name__ == "__main__":
    unittest.main()
