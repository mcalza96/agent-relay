"""ROJO-POR-CONTRATO: un solo camino, veredicto por JUnit y regla de carga sin lenguaje.

Candados del ticket sobre el ecosistema falso: 0 tests con código 1 se rechaza
(antes contaba como «detecta»), falla detecta, pase rechaza, error ajeno al PR
rechaza con el mensaje y error del archivo que agrega el PR detecta y lo dice.
"""
import contextlib
import io
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

_AQUI = Path(__file__).resolve().parent
from integracion import integracion, salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402

from core import receipt_contract as contrato; from core import rust_puente; from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

FIXTURA = _AQUI.parents[1] / "fixtures" / "eco_falso"
PASA = "#!/bin/sh\nexit 0\n"
FALLA = "#!/bin/sh\necho falla >&2\nexit 1\n"
ERROR = "#!/bin/sh\necho \"no carga '%s'\"\nexit 2\n"
VACIO = "#!/bin/sh\nexit 3\n"
TOKEN = re.compile(r"unittest|pytest|PYTHONPATH|python3|\.py\b|node_modules|_FailedTest|No module named")


@salta_en_rapido
@lento('git real + runner sh: veredicto del rojo por JUnit')
class RojoPorContratoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        raiz = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)
        self.repo = raiz / "app"
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@t")
        self.git("config", "user.name", "t")
        config_local(self.repo).write_text(
            'gate = "sh correr.sh ."\n'
            'junit = "resultados.xml"\n'
            'rojo = "sh correr.sh {tests}"\n'
            'tests_glob = "tests/*.prueba"\n', encoding="utf-8")
        self.base = self.commit({"correr.sh": (FIXTURA / "correr.sh").read_text(encoding="utf-8"),
                                 "tests/base.prueba": PASA})
        self.filas = []
        capturar = patch.object(dw_gate, "_registrar_gate",
                                side_effect=lambda proyecto, fila: self.filas.append(fila))
        capturar.start()
        self.addCleanup(capturar.stop)
        candado = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(raiz / "candado")})
        candado.start()
        self.addCleanup(candado.stop)

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], capture_output=True,
                              text=True, check=True).stdout.strip()

    def commit(self, archivos):
        for ruta, texto in archivos.items():
            destino = Path(self.repo, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(texto, encoding="utf-8")
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def rojo(self, head):
        return dw_gate._rojo_sin_fix(str(self.repo), self.base, head, ticket="T", pr=1)

    def test_falla_en_la_base_detecta(self):
        head = self.commit({"src.ts": "export const f = () => 2;\n",
                            "tests/falla.prueba": FALLA})
        self.assertIsNone(self.rojo(head))
        self.assertEqual(self.filas[-1]["resultado"], "rojo")
        self.assertNotIn("motivo", self.filas[-1])

    def test_pasa_en_la_base_rechaza(self):
        head = self.commit({"src.ts": "export const f = () => 2;\n",
                            "tests/pasa.prueba": PASA})
        with self.assertRaisesRegex(ValueError, "pasan sobre la base"):
            self.rojo(head)
        self.assertEqual(self.filas[-1]["resultado"], "ok")

    def test_cero_tests_y_codigo_1_rechaza_pase_vacuo(self):
        # Antes del fix este caso quedaba «detecta» por el código de salida.
        head = self.commit({"src.ts": "export const f = () => 2;\n",
                            "tests/vacio.prueba": VACIO})
        with self.assertRaisesRegex(ValueError, "no corrió ningún test"):
            self.rojo(head)
        self.assertEqual(self.filas[-1]["resultado"], "vacia")

    def test_error_ajeno_al_pr_rechaza_con_el_mensaje(self):
        head = self.commit({"src.ts": "export const f = () => 2;\n",
                            "tests/carga.prueba": ERROR % "modulo_ajeno"})
        with self.assertRaisesRegex(ValueError, "el test no carga sobre la base.*modulo_ajeno"):
            self.rojo(head)
        self.assertEqual(self.filas[-1]["resultado"], "carga")

    def test_error_del_archivo_que_agrega_el_pr_detecta_y_lo_dice(self):
        head = self.commit({"modulo_nuevo.ts": "export const g = 1;\n",
                            "tests/carga.prueba": ERROR % "modulo_nuevo"})
        fuera = io.StringIO()
        with contextlib.redirect_stdout(fuera):
            self.assertIsNone(self.rojo(head))
        self.assertIn("rojo legítimo", fuera.getvalue())
        self.assertEqual(self.filas[-1]["resultado"], "rojo")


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
