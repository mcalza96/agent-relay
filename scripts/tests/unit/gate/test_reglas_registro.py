#!/usr/bin/env python3
"""Meta-test del registro de reglas (REGLAS-COMO-TESTS F1).

Sin suite completa: solo el catálogo, su lector único y la receta que `boundary`
saca de él. Si una regla pierde `porque`/`arreglo`/`dueno`, si su `ruta` no
existe o si un id fallido no está dado de alta, esto se pone rojo.
"""
import tempfile
import unittest
from pathlib import Path

from core import paths
from core import receipt_contract as contrato
from gate import boundary as frontera

REPO = str(paths.REPO)
IDS = {f"R{i}" for i in range(8)} | {f"T{i}" for i in range(1, 5)}


class ReglasRegistroTest(unittest.TestCase):
    def test_campos_obligatorios(self):
        reglas = contrato.reglas(REPO)
        for id_regla, regla in reglas.items():
            with self.subTest(regla=id_regla):
                self.assertEqual(set(regla), set(contrato.CAMPOS_REGLA))
                self.assertTrue(all(regla.values()), id_regla)

    def test_rutas_existen(self):
        for id_regla, regla in contrato.reglas(REPO).items():
            with self.subTest(regla=id_regla):
                self.assertTrue((paths.REPO / regla["ruta"]).is_file(), regla["ruta"])

    def test_ensenanza_cubre_r0_a_r7_y_t1_a_t4(self):
        reglas = contrato.reglas(REPO)
        self.assertTrue(IDS <= set(reglas), sorted(IDS - set(reglas)))
        for id_regla in sorted(IDS):
            with self.subTest(regla=id_regla):
                self.assertTrue(frontera.ensenanza(id_regla), id_regla)


    def test_quitar_arreglo_pone_rojo_el_lector(self):
        """Doble del catálogo: sin `arreglo`, el lector falla antes de formatear."""
        with tempfile.TemporaryDirectory() as tmp:
            directorio = Path(tmp) / ".agent-relay"
            directorio.mkdir()
            (directorio / "proyecto.toml").write_text(
                '[[regla]]\nid = "T9"\nporque = "motivo"\n'
                'dueno = "tecnica"\nticket = "DOBLE"\nruta = "scripts/gate/boundary.py"\n',
                encoding="utf-8")
            with self.assertRaises(ValueError) as salida:
                contrato.reglas(tmp)
        self.assertIn("arreglo", str(salida.exception))


if __name__ == "__main__":
    unittest.main()
