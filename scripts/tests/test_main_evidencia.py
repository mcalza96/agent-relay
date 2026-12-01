"""MAIN-EVIDENCIA · `relay gate verificar-main` nombra los commits de main sin completa verde."""
import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from worktree import evidence as evidencia; from gate import runner as gate; from worktree import state as nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import init_desde_plantilla, lento  # noqa: E402

CANDADO_GLOBAL = True  # recorre scripts/ con AST


def _corre(repo, *args):
    return nucleo.git(str(repo), *args).strip()


class VerificarMainTest(unittest.TestCase):
    @integracion
    @lento("repo git temporal: git log --first-parent sobre dos merges reales")
    def test_nombra_solo_el_merge_sin_fila_verde_de_su_arbol(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            init_desde_plantilla(repo)
            merges = []
            for n in ("a", "b"):
                _corre(repo, "checkout", "-qb", "rama-" + n)
                (repo / (n + ".txt")).write_text(n)
                _corre(repo, "add", n + ".txt")
                _corre(repo, "commit", "-qm", "cambio " + n)
                _corre(repo, "checkout", "-q", "main")
                _corre(repo, "merge", "-q", "--no-ff", "-m", "Merge pull request #" + n, "rama-" + n)
                merges.append((_corre(repo, "rev-parse", "HEAD"), _corre(repo, "rev-parse", "HEAD^{tree}")))
            (sha_a, arbol_a), (sha_b, arbol_b) = merges
            filas = [
                {"tree": arbol_a, "sha": sha_a, "resultado": "ok", "modo": "completa"},
                {"tree": arbol_b, "sha": sha_b, "resultado": "ok-incremental", "modo": "incremental"},
            ]
            base = _corre(repo, "rev-parse", "HEAD~2^{tree}")
            filas.append({"tree": base, "sha": "x", "resultado": "ok", "modo": "completa"})
            faltan = evidencia.sin_evidencia(str(repo), filas, ref="main")
            self.assertEqual([c[0] for c in faltan], [sha_b])
            salida = io.StringIO()
            with patch.object(gate, "_filas_gate", return_value=filas), contextlib.redirect_stdout(salida):
                rc = evidencia.main([], str(repo), ref="main")
            self.assertEqual(rc, 1)
            self.assertIn("Merge pull request #b", salida.getvalue())
            self.assertNotIn("Merge pull request #a", salida.getvalue())


if __name__ == "__main__":
    unittest.main()
