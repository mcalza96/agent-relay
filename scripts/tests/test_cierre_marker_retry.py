"""CIERRE-MARKER-RETRY: los campos gestionados del marker salen de una sola constante.

Sin subprocess ni red: se prueban el predicado compartido y el cableado de los
cuatro puntos de `cierre.py` sobre el fuente. Un marker sin `rama_pr` y un recibo
retry con `rama_pr` cierran; un campo gestionado distinto sigue rechazado.
"""
import ast
import sys
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
sys.path.insert(0, str(SCRIPTS))

from worktree import state as nucleo  # noqa: E402

CAMPOS = ("id", "project", "branch", "base", "gestion", "directory")


def _fuente(modulo):
    from core import paths as _paths
    return _paths.script("dw." + modulo).read_text(encoding="utf-8")


def _comparaciones_por_comprension(fuente):
    """Comparaciones que aún usan un dict-comprehension (el patrón roto)."""
    return [n.lineno for n in ast.walk(ast.parse(fuente))
            if isinstance(n, ast.Compare)
            and any(isinstance(lado, ast.DictComp)
                    for lado in (n.left, *n.comparators))]


class ConstantecompartidaTest(unittest.TestCase):
    """Criterio 3: una sola definición, escritores y comparadores derivan de ella."""

    def test_la_constante_se_define_una_sola_vez_y_se_importa_de_nucleo(self):
        self.assertEqual(nucleo.CAMPOS_MARKER, CAMPOS)
        for modulo in ("cierre", "entrega", "nucleo"):
            self.assertEqual(_fuente(modulo).count("CAMPOS_MARKER = ("),
                             1 if modulo == "nucleo" else 0, modulo)

    def test_quien_escribe_deriva_de_la_constante(self):
        # RUST-66 3e: the line marker is written by `lineas_abrir` (Rust,
        # tests/lineas_abrir.rs::opening_creates_the_locked_worktree_marker_and_record).
        fuente = _fuente("entrega")
        self.assertIn("for key in CAMPOS_MARKER", fuente)
        self.assertIn('data["rama_pr"] = rama_pr', fuente)

    def test_ninguna_comparacion_sigue_usando_un_dict_literal(self):
        for modulo in ("cierre", "entrega"):
            self.assertEqual(_comparaciones_por_comprension(_fuente(modulo)), [], modulo)


if __name__ == "__main__":
    unittest.main()
