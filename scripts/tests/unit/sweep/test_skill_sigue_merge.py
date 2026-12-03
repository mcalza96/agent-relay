#!/usr/bin/env python3
"""SKILL-SIGUE-MERGE: la skill avanza hasta el último merge con veredicto ok.

La señal es el libro del gate: la fila `mergear-total` con `resultado: ok`,
ligada a la F por la fila `mergear` de ese sha. Un merge directo en main sin
fila de `mergear` no cuenta, aunque su árbol tenga una completa verde.

Dobles de git y del libro, sin procesos ni red (protocolo-tests M-49). Cada
test es semilla del ticket Rust equivalente.
"""
import unittest
from unittest.mock import patch

import sweep.skill_sync as skill_al_dia  # noqa: E402
from gate import runner as gate  # noqa: E402

VIEJO = "a" * 40
MERGE_1 = "b" * 40
MERGE_2 = "c" * 40  # origin/main
ARBOL_VIEJO = "1" * 40
ARBOL_1 = "2" * 40
ARBOL_2 = "3" * 40
ARBOL_TOTAL = {"VIEJO": ARBOL_VIEJO, MERGE_1: ARBOL_1, MERGE_2: ARBOL_2}


class GitLibro:
    """Doble de `git -C <skill>`: solo rev-list first-parent y árboles."""

    def __init__(self, cadena=None):
        self.cadena = list(cadena or [MERGE_2, MERGE_1])
        self.llamadas = []

    def __call__(self, skill, *args):
        self.llamadas.append(tuple(args))
        if args[:2] == ("rev-list", "--first-parent"):
            return "\n".join(self.cadena)
        if len(args) == 2 and args[0] == "rev-parse" and args[1].endswith("^{tree}"):
            return ARBOL_TOTAL[args[1][:-len("^{tree}")]]
        raise AssertionError("git inesperado en la skill: %r" % (args,))


class SkillSigueMergeTest(unittest.TestCase):
    def _destino(self, filas, cadena=None, forzar=False):
        git = GitLibro(cadena)
        foto = {"head": VIEJO, "remoto": MERGE_2}
        with patch.object(skill_al_dia, "_proyecto_fuente", return_value="/app"), \
                patch.object(gate, "_filas_gate", return_value=filas):
            return skill_al_dia._destino(git, "/skill", foto, forzar)

    # SKILL-SIGUE-MERGE-1: semilla del ticket Rust 1
    def test_merge_ok_con_rojo_heredado_avanza_hasta_la_f(self):
        filas = [
            {"proyecto": "app", "etapa": "mergear", "sha": MERGE_2,
             "tree": ARBOL_2, "ticket": "RUST-22A", "pr": 1024,
             "resultado": "rojo", "fallos": ["unit.x.test_y"]},
            {"proyecto": "app", "etapa": "mergear-total", "ticket": "RUST-22A",
             "pr": 1024, "resultado": "ok", "motivo": "arbol-exacto"},
            {"proyecto": "app", "etapa": "mergear", "sha": MERGE_1,
             "tree": ARBOL_1, "ticket": "X", "pr": 1022, "resultado": "error"},
            {"proyecto": "app", "etapa": "entrega", "sha": VIEJO,
             "tree": ARBOL_VIEJO, "resultado": "ok", "modo": "completa"},
        ]
        destino, retenida = self._destino(filas)
        self.assertEqual(destino, MERGE_2)
        self.assertIsNone(retenida)

    # SKILL-SIGUE-MERGE-2: semilla del ticket Rust 2
    def test_merge_directo_sin_fila_de_mergear_retiene(self):
        filas = [
            {"proyecto": "app", "etapa": "entrega", "sha": MERGE_2,
             "tree": ARBOL_2, "resultado": "ok", "modo": "completa"},
        ]
        destino, retenida = self._destino(filas)
        self.assertEqual(destino, VIEJO)
        self.assertEqual(retenida, VIEJO)

    # SKILL-SIGUE-MERGE-3: semilla del ticket Rust 3
    def test_total_ok_sin_fila_de_mergear_no_identifica_la_f(self):
        filas = [{"proyecto": "app", "etapa": "mergear-total",
                  "ticket": "X", "pr": 9, "resultado": "ok"}]
        destino, retenida = self._destino(filas)
        self.assertEqual(destino, VIEJO)
        self.assertEqual(retenida, VIEJO)


if __name__ == "__main__":
    unittest.main()
