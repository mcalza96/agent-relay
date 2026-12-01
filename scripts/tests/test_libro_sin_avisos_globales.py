"""LIBRO-SIN-AVISOS-GLOBALES: la fila del libro no copia la lista global de avisos de tiempo.

El 2026-11-28 `gates.jsonl` pesaba 111 MB y 108 eran `avisos`: cada gate copiaba
los ~530 avisos de `frontera.avisos_tiempo`, que juzgan el historial global.
"""
from __future__ import annotations

import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stderr
from unittest.mock import patch
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from gate import failures as fallos  # noqa: E402
from gate import runner as dw_gate; from worktree import origin as origen  # noqa: E402
import core.config as gestion  # noqa: E402


def tiempo(i):
    return f"test_m.C.test_{i}: mediana 1{i} ms en 5 corridas sobre 10 ms"


class ParaLibroTest(unittest.TestCase):
    def test_lista_global_queda_acotada_con_resumen(self):
        avisos = ["flaky: 1"] + [tiempo(i) for i in range(530)]
        r = fallos.para_libro(avisos)
        self.assertEqual(len(r), 1 + fallos.LIBRO_AVISOS_TIEMPO + 1)
        self.assertEqual(r[0], "flaky: 1")
        self.assertIn(f"{530 - fallos.LIBRO_AVISOS_TIEMPO} avisos de tiempo más (530 en total", r[-1])

    def test_pocos_avisos_quedan_intactos(self):
        avisos = ["gate sin reporte de tests: declara junit"] + [tiempo(i) for i in range(3)]
        self.assertEqual(fallos.para_libro(avisos), avisos)

    def test_vacio_y_none(self):
        self.assertEqual(fallos.para_libro([]), [])
        self.assertIsNone(fallos.para_libro(None))




class EscritorUnicoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        for obj, nombre, kw in ((gestion, "raiz_gestion", {"return_value": self.tmp.name}),
                                (origen, "_origen_registrado", {"return_value": (True, "")})):
            p = patch.object(obj, nombre, **kw)
            p.start()
            self.addCleanup(p.stop)
        self.libro = Path(self.tmp.name, ".sesiones", dw_gate.GATES)

    def fila(self, n_fallos=3):
        nombres = [f"test_m.C > test_{i}" for i in range(n_fallos)]
        return {"sha": "a" * 40, "modo": "completa", "resultado": "rojo", "fallos": list(nombres),
                "avisos": [tiempo(i) for i in range(530)],
                "junit": {"tests": 3000, "fallidos": n_fallos, "errores": 0, "nombres": list(nombres),
                          "errores_mensajes": ["x" * 200] * n_fallos, "lentos": []}}

    def test_la_fila_del_libro_queda_chica_y_conserva_lo_que_se_lee(self):
        fila = self.fila()
        origen._registrar_gate("/x/app", fila)
        escrita = json.loads(self.libro.read_text(encoding="utf-8"))
        self.assertLess(len(json.dumps(escrita)), 4096)
        self.assertEqual(escrita["fallos"], fila["fallos"], "base roja compara estos nombres")
        self.assertEqual((escrita["junit"]["tests"], escrita["junit"]["fallidos"]), (3000, 3))
        self.assertNotIn("nombres", escrita["junit"])
        self.assertNotIn("errores_mensajes", escrita["junit"])
        self.assertEqual(len(fila["avisos"]), 530, "no muta la fila del llamador")
        self.assertIn("nombres", fila["junit"])

    def test_fila_sobre_el_tope_avisa_sin_recortar_fallos(self):
        fila = self.fila(n_fallos=3000)
        err = io.StringIO()
        with redirect_stderr(err):
            origen._registrar_gate("/x/app", fila)
        self.assertIn("tope", err.getvalue())
        escrita = json.loads(self.libro.read_text(encoding="utf-8"))
        self.assertEqual(len(escrita["fallos"]), 3000)



if __name__ == "__main__":
    unittest.main()
