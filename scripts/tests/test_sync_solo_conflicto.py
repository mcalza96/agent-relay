"""SYNC-SOLO-CONFLICTO · un head atrasado con fusión limpia no se re-sincroniza.

`registrar-pr` ya no sincroniza (los casos con línea y sin línea están en
test_dev_worktree.py). Este candado cubre lo que eso deja expuesto: el rojo de
registro corre con `base=origin/main` y un head atrasado. Sus diffs van contra
el merge-base (`base...head`): con dos puntos, un test que entró a main y el PR
no tiene aparecería como «modificado por el PR» y el rojo lo correría.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402
from dw import rojo as dw_rojo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from unittest import mock  # noqa: E402


@integracion
@lento('repo git real de pocos commits: lo que se prueba es el diff de tres puntos de git')
class HeadAtrasadoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = tmp.name

        def git(*a):
            return subprocess.run(["git", "-C", self.repo, *a], check=True,
                                  capture_output=True, text=True).stdout.strip()

        def escribir(ruta, texto):
            p = Path(self.repo, ruta)
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(texto)
            git("add", ruta)
            git("commit", "-qm", ruta)

        git("init", "-q", "-b", "main")
        git("config", "user.email", "t@t")
        git("config", "user.name", "t")
        escribir("scripts/tests/test_comun.py", "base\n")
        escribir("scripts/prod_comun.py", "base\n")
        git("checkout", "-q", "-b", "pr")
        escribir("scripts/tests/test_del_pr.py", "pr\n")
        self.head = git("rev-parse", "HEAD")
        git("checkout", "-q", "-b", "prosa", "main")
        escribir("GUIA.md", "prosa\n")
        self.prosa = git("rev-parse", "HEAD")
        git("checkout", "-q", "main")
        escribir("scripts/tests/test_comun.py", "main\n")  # main modifica un test que el PR no toca
        escribir("scripts/prod_comun.py", "main\n")
        self.main = git("rev-parse", "HEAD")

    def test_tests_del_pr_ignora_lo_que_entro_a_main(self):
        self.assertEqual(dw_gate._tests_del_pr(self.repo, self.main, self.head),
                         ["scripts/tests/test_del_pr.py"])

    def test_solo_prosa_mira_solo_el_pr(self):
        self.assertTrue(dw_gate._solo_prosa(self.repo, self.main, self.prosa))

    def test_mergear_acepta_el_gate_de_un_head_atrasado(self):
        # registrar-pr gatea el head atrasado con gate_base=main (no ancestro del
        # head): la vía sin regate toma G = merge-base y no rebota «sin-gate» (PR 432).
        with mock.patch.object(dw_gate, "_gate_base_de", return_value=self.main):
            self.assertTrue(dw_gate._via_sin_regate(self.repo, 7, self.head, self.main)[0])

    def test_rojo_reusa_el_mismo_diff(self):
        fuente = Path(dw_rojo.__file__).read_text()
        self.assertNotIn('"--diff-filter=AM", base, head)', fuente)


if __name__ == "__main__":
    unittest.main()
