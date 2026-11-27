"""LINEA-DERIVADA: el estado de la línea lo da git, nunca un campo escrito.

(a) head en main sin `status` no bloquea; (b) commit fuera de main bloquea;
(c) ningún escritor de producción pone `status` en un registro de línea;
(d) la limpieza física no corre con sesión o preview vivos.
"""
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import barrido  # noqa: E402
import inbox  # noqa: E402
import lanzables  # noqa: E402
import pr_watch  # noqa: E402
import preview_process  # noqa: E402
from dw import lineas as dw_lineas  # noqa: E402


class LineaDerivadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = Path(self.tmp.name) / "g"
        self.root = self.gestion / "inbox"
        (self.root / ".lineas").mkdir(parents=True)
        (self.root / ".lanzar").mkdir()
        (self.gestion / "epic-Q" / "tickets").mkdir(parents=True)
        (self.gestion / "epic-Q" / "STATUS.md").write_text(
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n"
            "| QQ-A | pm/a | - | pending | - | - | 2026-11-26 12:00 -0300 |\n")
        for t in ("QQ-A", "QQ-B"):
            (self.gestion / "epic-Q" / "tickets" / f"{t}.md").write_text(
                f"# {t}\n\n## Files\n\n- `scripts/a.py`\n")
        (self.root / ".pm-sessions.json").write_text(
            '{"PM-a": {"id": "s", "harness": "opencode"}}')
        # Registro sin `status`: lo único que decide es el head contra main.
        (self.root / ".lineas" / "x.json").write_text(json.dumps(
            {"linea": "x", "pm": "PM-a", "project": "/fake", "branch": "pm/x", "base": "b" * 40}))
        with (self.root / ".lanzar" / "log").open("w") as f:
            f.write(json.dumps({"id": "ped", "pm": "PM-a", "ticket": "QQ-B",
                                "session": "s-b", "status": "pending", "linea": "x"}) + "\n")
        (self.root / ".lanzar" / "ped.delivery").write_text(json.dumps(
            {"id": "ped", "status": "delivered", "linea": "x",
             "preview": {"pid": 1, "port": 3000}}))

    def tearDown(self):
        self.tmp.cleanup()

    def estado(self, en_main):
        """Devuelve (líneas abiertas, filas) para un head dentro/fuera de main."""
        with patch.object(inbox, "_linea_en_main", return_value="a" * 40 if en_main else None), \
             patch.object(lanzables, "_diff_linea", return_value={"scripts/a.py"}):
            return inbox._lineas_abiertas(str(self.root)), lanzables.lanzables(str(self.gestion))

    def test_head_en_main_sin_status_no_bloquea(self):
        abiertas, filas = self.estado(True)
        self.assertEqual(abiertas, [])
        self.assertIsNone(filas[0]["motivo"])

    def test_commit_fuera_de_main_bloquea(self):
        abiertas, filas = self.estado(False)
        self.assertEqual(len(abiertas), 1)
        self.assertEqual(filas[0]["motivo"], "espera a QQ-B en la línea x")

    def test_sin_escritor_de_status_en_registro_de_linea(self):
        """Candado de texto: rompe si vuelve un `status: open/closed/discarded`."""
        patron = r"[\"']status[\"']\s*:\s*[\"'](?:open|closed|discarded)[\"']|" \
                 r"\bstatus\s*=\s*[\"'](?:open|closed|discarded)[\"']"
        for modulo in ("inbox.py", "lanzables.py", "pendientes.py", "pr_watch.py",
                       "barrido.py", "dw/lineas.py"):
            texto = (SCRIPTS / modulo).read_text(encoding="utf-8")
            self.assertIsNone(re.search(patron, texto), f"{modulo} vuelve a escribir status de línea")

    def test_recoger_no_limpia_con_sesion_o_preview_vivo(self):
        def recoger(vivos, preview):
            with patch.object(inbox, "_linea_en_main", return_value="a" * 40), \
                 patch.object(barrido, "_git", return_value="c" * 40), \
                 patch.object(pr_watch, "pedidos_vivos_por_linea", return_value=vivos), \
                 patch.object(preview_process, "alive", return_value=preview), \
                 patch.object(dw_lineas, "close_line") as cerrar:
                out = barrido.recoger_lineas(str(self.root), str(self.root))
            return out, cerrar

        salida, cerrar = recoger({"x": [{"id": "ped"}]}, False)
        self.assertEqual(salida, [])
        cerrar.assert_not_called()
        salida, cerrar = recoger({}, True)
        self.assertEqual(salida, [])
        cerrar.assert_not_called()
        salida, cerrar = recoger({}, False)
        self.assertEqual(salida, ["x"])
        cerrar.assert_called_once()


if __name__ == "__main__":
    unittest.main()
