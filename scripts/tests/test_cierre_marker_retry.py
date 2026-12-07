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
ENTRY = dict(zip(CAMPOS, ("T-1--PM-x--001", "proj", "dev/T-1--PM-x--001",
                          "base-sha", "gestion", "/wt/T-1")))


def _fuente(modulo):
    from core import paths as _paths
    return _paths.script("dw." + modulo).read_text(encoding="utf-8")


def _llamadas_coincide(fuente):
    """Nodos de llamada a `marker_coincide` en el fuente (AST, no texto)."""
    return [n for n in ast.walk(ast.parse(fuente))
            if isinstance(n, ast.Call) and isinstance(n.func, ast.Name)
            and n.func.id == "marker_coincide"]


def _comparaciones_por_comprension(fuente):
    """Comparaciones que aún usan un dict-comprehension (el patrón roto)."""
    return [n.lineno for n in ast.walk(ast.parse(fuente))
            if isinstance(n, ast.Compare)
            and any(isinstance(lado, ast.DictComp)
                    for lado in (n.left, *n.comparators))]


class MarkerRetryTest(unittest.TestCase):
    """Criterios 1 y 2: el predicado compartido decide sobre los campos gestionados."""

    def test_marker_sin_rama_pr_y_recibo_retry_cierran(self):
        marker = dict(ENTRY)  # escrito antes del retry: sin rama_pr
        retry = dict(ENTRY, rama_pr="PR-7", session="ses-1", commit="c" * 40)
        self.assertEqual(set(marker), set(CAMPOS))
        self.assertTrue(nucleo.marker_coincide(marker, retry))

    def test_claves_extra_a_lado_del_marker_tampoco_bloquean(self):
        marker = dict(ENTRY, rama_pr="PR-vieja", linea="L")
        retry = dict(ENTRY, rama_pr="PR-7", session="ses-1")
        self.assertTrue(nucleo.marker_coincide(marker, retry))

    def test_campo_gestionado_distinto_sigue_rechazado(self):
        for campo in ("base", "branch", "gestion", "project", "directory", "id"):
            marker = dict(ENTRY, **{campo: "otro-valor"})
            self.assertFalse(nucleo.marker_coincide(marker, dict(ENTRY, rama_pr="PR-7")), campo)

    def test_campo_gestionado_faltante_o_marker_ausente_se_rechaza(self):
        marker = dict(ENTRY)
        marker.pop("base")
        self.assertFalse(nucleo.marker_coincide(marker, dict(ENTRY, rama_pr="PR-7")))
        self.assertFalse(nucleo.marker_coincide(None, dict(ENTRY, rama_pr="PR-7")))


class ConstantecompartidaTest(unittest.TestCase):
    """Criterio 3: una sola definición, escritores y comparadores derivan de ella."""

    def test_la_constante_se_define_una_sola_vez_y_se_importa_de_nucleo(self):
        self.assertEqual(nucleo.CAMPOS_MARKER, CAMPOS)
        for modulo in ("cierre", "entrega", "lineas", "nucleo"):
            self.assertEqual(_fuente(modulo).count("CAMPOS_MARKER = ("),
                             1 if modulo == "nucleo" else 0, modulo)
        self.assertIn("for key in CAMPOS_MARKER", _fuente("nucleo"))

    def test_quien_escribe_deriva_de_la_constante(self):
        # RUST-66 3e: the line marker is written by `lineas_abrir` (Rust,
        # tests/lineas_abrir.rs::opening_creates_the_locked_worktree_marker_and_record).
        fuente = _fuente("entrega")
        self.assertIn("for key in CAMPOS_MARKER", fuente)
        self.assertIn('data["rama_pr"] = rama_pr', fuente)

    def test_los_cuatro_puntos_de_cierre_usan_el_predicado_compartido(self):
        fuente = _fuente("cierre")
        llamadas = _llamadas_coincide(fuente)
        # RUST-66: the fourth (the close) is `relay dev_worktree cerrar`.
        self.assertEqual(len(llamadas), 3)
        from core import paths as _paths
        rust = (_paths.REPO / "crates/relay-cli/src/cmd/dev_worktree_cerrar.rs").read_text(encoding="utf-8")
        self.assertIn("marker_coincide(md.as_ref(), &entry)", rust)
        for llamada in llamadas:
            self.assertEqual(len(llamada.args), 2)
            self.assertIsInstance(llamada.args[1], ast.Name)
            self.assertEqual(llamada.args[1].id, "entry")

    def test_ninguna_comparacion_sigue_usando_un_dict_literal(self):
        for modulo in ("cierre", "entrega", "lineas"):
            self.assertEqual(_comparaciones_por_comprension(_fuente(modulo)), [], modulo)


if __name__ == "__main__":
    unittest.main()
