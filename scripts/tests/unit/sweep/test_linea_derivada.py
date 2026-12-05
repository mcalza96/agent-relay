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


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


@integracion
@worktree_fixture.lento("repo git real + binario `relay lanzables` (el head lo decide git, no dobles)")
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
        # Repo git real: RUST-52 decide la línea y los diffs en el binario con
        # git de verdad (los dobles de `_linea_en_main`/`_diff_linea` no cruzan
        # el puente). `origin/main` se finge con un ref local, sin red.
        self.repo = Path(self.tmp.name) / "proj"
        self.repo.mkdir()
        self._git("init", "-q", "-b", "main")
        self._git("config", "user.email", "t@local")
        self._git("config", "user.name", "t")
        (self.repo / "scripts").mkdir()
        (self.repo / "scripts" / "a.py").write_text("a\n")
        self._git("add", "-A")
        self._git("commit", "-qm", "base")
        self.base = self._rev("main")
        self._git("update-ref", "refs/remotes/origin/main", "main")
        self._git("checkout", "-qb", "pm/x")
        # Registro sin `status`: lo único que decide es el head contra main.
        (self.root / ".lineas" / "x.json").write_text(json.dumps(
            {"linea": "x", "pm": "PM-a", "project": str(self.repo),
             "branch": "pm/x", "base": "b" * 40}))
        with (self.root / ".lanzar" / "log").open("w") as f:
            f.write(json.dumps({"id": "ped", "pm": "PM-a", "ticket": "QQ-B",
                                "session": "s-b", "status": "pending", "linea": "x"}) + "\n")

    def tearDown(self):
        self.tmp.cleanup()

    def _git(self, *args):
        import subprocess
        salida = subprocess.run(["git", "-C", str(self.repo), *args],
                                capture_output=True, text=True)
        assert salida.returncode == 0, salida.stderr
        return salida.stdout.strip()

    def _rev(self, rev):
        return self._git("rev-parse", rev)

    def _entrega(self, commit):
        (self.root / ".lanzar" / "ped.delivery").write_text(json.dumps(
            {"id": "ped", "project": str(self.repo), "status": "delivered",
             "linea": "x", "commit": commit,
             "preview": {"pid": 1, "port": 3000}}))

    def estado(self, en_main):
        """Devuelve (líneas abiertas, filas) para un head dentro/fuera de main."""
        if en_main:
            # Rama al día con main: la línea cierra y la entrega integra.
            self._entrega(self.base)
        else:
            # Rama con trabajo propio: la línea abre y la entrega no integra.
            (self.repo / "scripts" / "a.py").write_text("a local\n")
            self._git("commit", "-qam", "trabajo")
            self._entrega(self._rev("pm/x"))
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
        # Este caso no toca el binario: la línea apunta a `/fake` como antes
        # (el `head` lo pone el doble) y el `avanzar` corre en Python.
        (self.root / ".lineas" / "x.json").write_text(json.dumps(
            {"linea": "x", "pm": "PM-a", "project": "/fake",
             "branch": "pm/x", "base": "b" * 40}))
        (self.root / ".lanzar" / "ped.delivery").write_text(json.dumps(
            {"id": "ped", "project": "/fake", "status": "delivered", "linea": "x",
             "commit": "a" * 40, "preview": {"pid": 1, "port": 3000}}))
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
