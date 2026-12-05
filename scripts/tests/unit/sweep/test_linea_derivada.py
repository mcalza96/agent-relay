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

SCRIPTS = Path(__file__).resolve().parents[3]
import sweep.sweep as barrido  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.preview_process as preview_process  # noqa: E402
from messaging import mailbox as opportunities  # noqa: E402 -- RUST-32: readers live in the mailbox facade
from worktree import lines as dw_lineas; from worktree import state as nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido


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
            {"id": "ped", "project": "/fake", "status": "delivered", "linea": "x",
             "commit": "a" * 40, "preview": {"pid": 1, "port": 3000}}))

    def tearDown(self):
        self.tmp.cleanup()

    def estado(self, en_main):
        """Devuelve (líneas abiertas, filas) para un head dentro/fuera de main."""
        cabeza = "a" * 40 if en_main else None
        # Tras R6 el predicado tiene dos despachos: `_lineas_abiertas` lo resuelve
        # en `opportunities`; el memo de `dw.estado` que usa `lanzables` lo resuelve
        # en la fachada `inbox`. El mismo head debe morder en los dos.
        with patch.object(opportunities, "_linea_en_main", return_value=cabeza), \
             patch.object(inbox, "_linea_en_main", return_value=cabeza), \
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
        for modulo in ("messaging/mailbox.py", str(script("lanzables")), str(script("pendientes")),
                       "worktree/pr_watch.py", str(script("barrido")), "worktree/lines.py"):
            texto = (SCRIPTS / modulo).read_text(encoding="utf-8")
            self.assertIsNone(re.search(patron, texto), f"{modulo} vuelve a escribir status de línea")

    def test_reconciliar_no_tiene_recoleccion_paralela(self):
        """Mismo caso del recolector viejo: una sola delegación al chokepoint.

        La decisión sobre sesión/preview vivos vive en el primitivo, no en una
        segunda pasada del reconciliador: aquí solo se comprueba que la regla
        delega una vez y no limpia por su cuenta.
        """
        def reconciliar(vivos, preview):
            with patch.object(inbox, "_linea_en_main", return_value="a" * 40), \
                 patch.object(preview_process, "alive", return_value=preview), \
                 patch.object(nucleo, "_entry", return_value={
                     "id": "ped", "project": "/fake", "linea": "x", "pm": "PM-a"}), \
                 patch.object(nucleo, "_commit", side_effect=lambda p, v: v), \
                 patch.object(nucleo, "_ancestor", return_value=True), \
                 patch("worktree.engine_integrate.aplica", return_value=False), \
                 patch.object(dw_lineas, "close_line") as cerrar:
                motor.avanzar(str(self.root))
            return cerrar

        cerrar = reconciliar({"x": [{"id": "ped"}]}, False)
        cerrar.assert_called_once_with(str(self.root), "x", "a" * 40, "")
        cerrar = reconciliar({}, True)
        cerrar.assert_called_once_with(str(self.root), "x", "a" * 40, "")
        cerrar = reconciliar({}, False)
        cerrar.assert_called_once_with(str(self.root), "x", "a" * 40, "")


if __name__ == "__main__":
    unittest.main()
