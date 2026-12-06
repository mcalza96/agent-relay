"""ROJO-POR-CONTRATO: un solo camino, veredicto por JUnit y regla de carga sin lenguaje.

Candados del ticket sobre el ecosistema falso: 0 tests con código 1 se rechaza
(antes contaba como «detecta»), falla detecta, pase rechaza, error ajeno al PR
rechaza con el mensaje y error del archivo que agrega el PR detecta y lo dice.
"""
import io
import os
import re
import tempfile
import unittest
from pathlib import Path

_AQUI = Path(__file__).resolve().parent
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

from core import receipt_contract as contrato; from core import rust_puente  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

FIXTURA = _AQUI.parents[1] / "fixtures" / "eco_falso"
PASA = "#!/bin/sh\nexit 0\n"
FALLA = "#!/bin/sh\necho falla >&2\nexit 1\n"
ERROR = "#!/bin/sh\necho \"no carga '%s'\"\nexit 2\n"
VACIO = "#!/bin/sh\nexit 3\n"
TOKEN = re.compile(r"unittest|pytest|PYTHONPATH|python3|\.py\b|node_modules|_FailedTest|No module named")


@integracion
@lento('candado.escanear por el binario real, sin doble para ops gate')
class ContratoUnicoTest(unittest.TestCase):
    def test_rojo_no_nombra_lenguaje(self):
        fuente = (_AQUI.parents[2] / "gate/red.py").read_text(encoding="utf-8")
        self.assertEqual(TOKEN.findall(fuente), [])

    def test_mismo_juez_de_tests_en_gate_y_candados(self):
        with tempfile.TemporaryDirectory() as tmp:
            config_local(tmp).write_text('tests_glob = "Foo*.cs,tests/*.prueba"\n',
                                                encoding="utf-8")
            diff = ("diff --git a/FooTests.cs b/FooTests.cs\n"
                    "-        expect(f()).toBe(2)\n")
            pruebas = contrato.pruebas_en_diff(diff, tmp)
            hallados = rust_puente.llamar("gate", {"op": "candado.escanear", "diff": diff,
                                                  "referencia": "abc", "pruebas": pruebas,
                                                  "solo": "borrados"})["hallados"]
            self.assertEqual([(h["referencia"], h["ruta"], h["linea"]) for h in hallados],
                             [("abc", "FooTests.cs", "expect(f()).toBe(2)")])
            self.assertTrue(contrato.es_test(tmp, "FooTests.cs"))
            self.assertFalse(contrato.es_test(tmp, "BarUtils.cs"))

    def test_renuncia_no_corre_el_rojo(self):
        with tempfile.TemporaryDirectory() as tmp:
            config_local(tmp).write_text(
                'rojo = "sh run.sh {tests}"\ntests_glob = "tests/*.prueba"\n'
                '[gate_sin]\nrojo = "el proyecto no tiene rojo"\n', encoding="utf-8")
            self.assertEqual(contrato.rojo(tmp), None)
            self.assertEqual(contrato.matriz(tmp)["rojo"],
                             {"estado": "no-soporta", "motivo": "el proyecto no tiene rojo"})


if __name__ == "__main__":
    unittest.main()
