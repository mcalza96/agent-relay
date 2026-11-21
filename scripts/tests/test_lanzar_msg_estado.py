"""LANZAR-MSG-ESTADO: un mensaje por caso en `_exigir_fila_lanzable` + aviso visible al PM.

Candados unitarios con dobles, sin procesos reales (protocolo M-49):
`_exigir_fila_lanzable` solo lee STATUS con glob/open y `lanzar.try_launch_one`
corre con `prepare` doblado, así que ningún test lanza git ni CLI.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "adapters" / "opencode"))
from dw import entrega as dw_entrega  # noqa: E402
import dev_worktree as dw  # noqa: E402 -- puente lanzar.py: patch.object(dw, "prepare")
import inbox  # noqa: E402
import lanzar  # noqa: E402


class FilaLanzableMensajesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def fila(self, epic, ticket, estado):
        d = self.gestion / epic
        d.mkdir(parents=True, exist_ok=True)
        p = d / "STATUS.md"
        if not p.is_file():
            p.write_text("# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                         "|---|---|---|---|---|---|---|\n")
        with p.open("a") as f:
            f.write(f"| {ticket} | pm/ejecutable | — | {estado} | dev | rep | 2026-11-20 |\n")

    def entry(self, ticket):
        return {"id": f"{ticket}--PM-test--001", "ticket": ticket, "pm": "PM-test"}

    def exigir(self, ticket):
        return dw_entrega._exigir_fila_lanzable(str(self.gestion), self.entry(ticket))

    def test_sin_fila_pide_agregar(self):
        self.fila("epic-x", "MSG-OTRO", "pending")
        with self.assertRaisesRegex(ValueError, "agrega la fila de MSG-SIN en epic-\\*/STATUS.md"):
            self.exigir("MSG-SIN")

    def test_dos_filas_exige_una_sola(self):
        self.fila("epic-a", "MSG-DUP", "pending")
        self.fila("epic-b", "MSG-DUP", "pending")
        with self.assertRaisesRegex(ValueError, "MSG-DUP tiene 2 filas en epic-\\*/STATUS.md; lanzar exige una sola"):
            self.exigir("MSG-DUP")

    def test_estado_no_lanzable_muestra_estado_y_exigencia(self):
        self.fila("epic-x", "MSG-CER", "closed 2026-11-19 (merge abc)")
        with self.assertRaises(ValueError) as ctx:
            self.exigir("MSG-CER")
        self.assertIn("la fila de MSG-CER está en «closed 2026-11-19 (merge abc)»; "
                      "lanzar exige pending/open/in progress", str(ctx.exception))


class BloqueoAvisaPmTest(unittest.TestCase):
    """El bloqueo de `prepare` (p. ej. fila no lanzable) deja aviso visible en el buzón del PM."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        prompt = os.path.join(self.tmp.name, "prompt.md")
        Path(prompt).write_text("TO: dev MSG-BLQ\nHaz X\n")
        self.qid = "MSG-BLQ--PM-test--001"
        inbox.write_request(os.path.join(self.root, ".lanzar", self.qid + ".json"),
                            {"id": self.qid, "pm": "PM-test", "ticket": "MSG-BLQ",
                             "prompt": prompt, "from": "PM-test", "created": "x",
                             "status": "pending", "retry": False, "project": "/tmp/whatever"})
        self.corrio = []

    def tearDown(self):
        self.tmp.cleanup()

    def test_bloqueo_de_prepare_deja_aviso_visible_en_buzon_pm(self):
        error = ("la fila de MSG-BLQ está en «closed 2026-11-19 (merge abc)»; "
                 "lanzar exige pending/open/in progress")

        def runner(cmd, text):
            self.corrio.append((cmd, text))
            raise AssertionError("el runtime no debe correr si prepare bloquea")

        with patch.object(dw, "prepare", side_effect=ValueError(error)):
            sid = lanzar.try_launch_one(self.root, runner=runner,
                                        db_path=os.path.join(self.tmp.name, "nodb.db"))
        self.assertIsNone(sid)
        self.assertEqual(self.corrio, [])
        bloqueados = list(Path(self.root, ".lanzar").glob("*.json.blocked"))
        self.assertEqual(len(bloqueados), 1)
        self.assertEqual(json.loads(bloqueados[0].read_text())["status"], "blocked")
        avisos = [m for m in inbox.messages(self.root, "PM-test")
                  if m.unread and m.sender == "lanzador" and "[bloqueo]" in m.text]
        self.assertTrue(any("MSG-BLQ" in m.text for m in avisos), [m.text for m in avisos])


if __name__ == "__main__":
    unittest.main()
