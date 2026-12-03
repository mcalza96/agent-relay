"""DREAM-PMPO (CLI): el subcomando `pmpo` se prueba como proceso real.

El resto de las métricas PM/PO viven en `unit/observe/test_dream_pmpo.py`;
esta clase se mudó a `integration/` porque lanza `scripts/dream.py` como
proceso (protocolo-tests). `Base` se replica para que ambos archivos sigan
independientes; los asserts y los nombres no cambian.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.join(HERE, "..", "..")
import messaging.mailbox as inbox_mod  # noqa: E402
from core.paths import script  # noqa: E402 -- entrada única: la fuente ya no está en la raíz
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        os.makedirs(os.path.join(self.gestion, "inbox"))
        os.makedirs(os.path.join(self.gestion, ".sesiones"))

    def tearDown(self):
        self.tmp.cleanup()

    @property
    def root(self):
        return os.path.join(self.gestion, "inbox")

    def send(self, to, sender, text, when):
        return inbox_mod.send(self.root, to, sender, text, when, clase="estado")

    def ack(self, to, when, *ids):
        return inbox_mod.ack(self.root, to, list(ids), when)

    def gates(self, filas):
        with open(os.path.join(self.gestion, ".sesiones", "gates.jsonl"),
                  "a", encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def wakes(self, lineas):
        with open(os.path.join(self.root, ".wakes.log"), "a",
                  encoding="utf-8") as f:
            for linea in lineas:
                f.write(linea + "\n")

    def archivar_buzon(self, buzon, filas):
        base = os.path.join(self.root, "archivo")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, f"{buzon}-2026-10.md"), "w",
                  encoding="utf-8") as f:
            f.write(f"# Inbox of {buzon}\n\n"
                    "| Id | From | Sent | Message | Read |\n"
                    "|---|---|---|---|---|\n")
            for mid, sender, sent, text, read in filas:
                f.write(f"| {mid} | {sender} | {sent} | {text} | "
                        f"{read} |\n")

    def tickets(self, *nombres, epic="epic-t"):
        d = os.path.join(self.gestion, epic, "tickets")
        os.makedirs(d, exist_ok=True)
        for n in nombres:
            with open(os.path.join(d, n + ".md"), "w",
                       encoding="utf-8") as f:
                f.write(f"# {n}\n")

    def status(self, filas, epic="epic-t"):
        d = os.path.join(self.gestion, epic)
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "STATUS.md"), "w",
                   encoding="utf-8") as f:
            f.write("# STATUS\n\n"
                    "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")
            for ticket, estado in filas:
                f.write(f"| {ticket} | dream | -- | {estado} | dev | -- "
                        f"| 2026-11-19 |\n")


@integracion
@lento('lanza scripts/dream.py como proceso real')
class CliTest(Base):
    def _cli(self, *args):
        return subprocess.run(
            [sys.executable, *script("dream"),
             *args], capture_output=True, text=True, cwd=RAIZ, timeout=60)

    def test_cli_pmpo_ok(self):
        self.send("PM-a", "PO", "[aviso] DREAM-X cerrado",
                   "2026-11-19 10:00 -0300")
        r = self._cli("pmpo", self.gestion)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("respuesta", r.stdout)
        self.assertIn("bloqueos", r.stdout)
        self.assertIn("rework", r.stdout)
        self.assertIn("costo", r.stdout)

    def test_cli_pmpo_sin_buzon_sale_1(self):
        r = self._cli("pmpo", os.path.join(self.tmp.name, "vacia"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("buzón", r.stderr)

    def test_cli_pmpo_sin_argumentos_falla_uso(self):
        r = self._cli("pmpo")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Uso:", r.stderr)


if __name__ == "__main__":
    unittest.main()
