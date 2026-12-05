#!/usr/bin/env python3
"""FILES-NO-JUEZ: `## Files` es una pista para lanzar, nunca juez de la PR.

Dueño 2026-11-26 («sí a C y al recibo»): el 26-11, 42 de 178 [bloqueo] fueron
de Files o solape; ~17 eran tests rotos fuera de lo declarado, imposibles de
prever al escribir el ticket. Se borró FILES-EN-DIFF, FILES-DERIVADOS y la
exigencia de declarar `adapters/*/harness.py`; el recibo lista el diff real.

Candados:
1. `dw/registro.py` no vuelve a leer `## Files` (ni `_archivos_ticket` ni
   `files_derivados`).
2. SOLAPE-DESDE-DIFF: lo que una línea abierta ya cambió choca aunque ningún
   Files lo declare; al vaciarse el diff (merge) se libera sin editar tickets.
3. Una pista de la raíz sin `/` (`.scrum.toml`) se lee (M-4268, M-4277).
"""
import ast
import os
import sys
from integracion import integracion  # noqa: E402  # RUST-52: launchable planning runs in the binary
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
import board.launchable as lanzables  # noqa: E402
from unit.board import test_solape_a_la_linea as base  # noqa: E402

REGISTRO = os.path.join(HERE, "../../..", "worktree/register.py")


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class RegistroNoJuzgaFilesTest(unittest.TestCase):
    def test_registro_no_importa_el_lector_de_files(self):
        arbol = ast.parse(open(REGISTRO, encoding="utf-8").read())
        nombres = set()
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.ImportFrom):
                nombres.add(nodo.module or "")
                nombres.update(a.name for a in nodo.names)
            elif isinstance(nodo, ast.Import):
                nombres.update(a.name for a in nodo.names)
        self.assertFalse({"_archivos_ticket", "files_derivados"} & nombres, nombres)


class SolapeDesdeDiffTest(base.SolapeALaLineaTest):
    def escenario(self, diffs, linea=None):
        self.filas([self.fila("T9", "pm/b")])
        self.ticket("T9", ["scripts/x.py"], linea=linea)
        for nombre in diffs:
            self.linea(nombre, pm="PM-a")
        return mock.patch.object(lanzables, "_diff_linea",
                                 side_effect=lambda ln: diffs[ln["linea"]])

    def test_diff_de_una_linea_lo_encola_en_ella(self):
        with self.escenario({"a": {"scripts/x.py"}}, linea="a"):
            t9 = self.por_ticket()["T9"]
        self.assertIsNone(t9["motivo"])
        self.assertEqual(t9["linea"], "a")

    def test_diff_vacio_tras_el_merge_libera_sin_editar_tickets(self):
        with self.escenario({"a": set(), "b": set()}):
            t9 = self.por_ticket()["T9"]
        self.assertIsNone(t9["motivo"])
        self.assertNotIn(t9["linea"], ("a", "b"))

    def test_archivo_de_la_raiz_que_abre_el_item_se_lee(self):
        self.ticket("T-J", [".scrum.toml` (se borra; lo lee `contrato"])
        self.assertEqual(lanzables._archivos_ticket(self.gestion, "T-J")[1], {".scrum.toml"})


# Solo el fixture de SOLAPE-A-LA-LINEA: sus tests corren en su propio archivo.
for _n in [n for n in dir(base.SolapeALaLineaTest) if n.startswith("test_")]:
    setattr(SolapeDesdeDiffTest, _n, None)


if __name__ == "__main__":
    unittest.main()
