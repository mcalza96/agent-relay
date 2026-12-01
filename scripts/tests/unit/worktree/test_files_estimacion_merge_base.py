"""FILES-ESTIMACION-MERGE-BASE: lo que entra de main al sincronizar no es del pedido.

Candados unitarios con `git` inyectado, sin procesos: el guard FILES-ESTIMACION
difiere desde el merge-base con origin/main (diff de tres puntos), no desde la
base del pedido. Sin merge-base disponible se mantiene la conducta anterior.

Sobre el código de main el primer test falla por ASERCIÓN (`self.fail`), no por
un error de import ni por un doble sin respuesta: el doble contesta también al
diff de dos puntos para que el guard viejo alcance a rechazar y el rojo sea un
FAIL legítimo.
"""
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core import main as refmain  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40
DE_MAIN = [f"docs/entrado-{n}.md" for n in range(22)]  # 22 rutas, como el merge de #873


class FilesEstimacionMergeBaseTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        gestion = raiz / "gestion"
        (gestion / "epic-x" / "tickets").mkdir(parents=True)
        (gestion / "epic-x" / "tickets" / "T-MB.md").write_text(
            "# T-MB\n\n## Files\n\n- `scripts/propio.py`\n", encoding="utf-8")
        self.gestion = str(gestion)
        self.entry = {"id": "T-MB--PM-test--001", "project": str(raiz / "app"),
                      "ticket": "T-MB", "base": BASE, "gestion": self.gestion,
                      "directory": str(raiz / "wt")}
        self.propios = []
        self.traidos = []
        self.sin_merge_base = False
        self.vistos = []

        def git_doble(project, *args):
            self.vistos.append(args)
            if args[:2] != ("diff", "--name-only"):
                raise AssertionError(f"git inesperado: {args}")
            if len(args) == 3:  # merge-base(origin/main, sha)..sha
                if self.sin_merge_base:
                    raise ValueError("git diff --name-only: fatal: sin merge-base")
                return "\n".join(self.propios)
            return "\n".join(self.propios + self.traidos)  # base del pedido..sha

        parche = mock.patch.object(dw_entrega, "git", side_effect=git_doble)
        parche.start()
        self.addCleanup(parche.stop)

    def test_lo_que_entra_de_main_no_cuenta_como_archivo_del_pedido(self):
        self.propios = ["scripts/propio.py"]
        self.traidos = DE_MAIN
        try:
            dw_entrega._files_vs_decisiones(self.entry, HEAD, self.gestion)
        except ValueError as exc:
            self.fail(f"el guard exige rutas que entraron por el lado de main: {exc}")
        self.assertEqual(self.vistos[-1],
                         ("diff", "--name-only", f"{refmain.REMOTO}...{HEAD}"))

    def test_archivo_propio_fuera_de_files_sigue_exigiendose(self):
        self.propios = ["scripts/fuera.txt"]
        self.traidos = DE_MAIN
        with self.assertRaisesRegex(ValueError, "scripts/fuera.txt"):
            dw_entrega._files_vs_decisiones(self.entry, HEAD, self.gestion)

    def test_sin_merge_base_conserva_la_conducta_actual(self):
        self.propios = []
        self.traidos = DE_MAIN
        self.sin_merge_base = True
        with self.assertRaisesRegex(ValueError, "entrado-0"):
            dw_entrega._files_vs_decisiones(self.entry, HEAD, self.gestion)
        self.assertEqual(self.vistos[-1], ("diff", "--name-only", BASE, HEAD))


if __name__ == "__main__":
    unittest.main()
