"""Candados POLITICA-TESTS (spec v1 §4): el gate declara un JUnit opcional.

- Sin `junit` (gate declarado): aviso «gate sin reporte de tests» en
  stdout y en la fila (sin campo `junit`); el veredicto es igual.
- `junit` declarado y con 0 tests: aviso «el JUnit no trae ningún test»,
  veredicto intacto.
- `junit` declarado y con tests: ninguno de esos dos avisos.
- JUnit con 1 fallo y gate verde: veredicto verde + aviso de fallos en la fila.
- Test de 12 s con `pt_test_max_s = 10`: aviso con ese nombre; con `0`: sin aviso.
- `junit` declarado y archivo ausente: aviso «no generado», veredicto intacto.
- `junit = "../x.xml"` o absoluto: error de configuración (gate rojo).
- `umbrales._validar` rechaza `pt_*` no numéricos.
- `_rojo_sin_fix` con `junit` declarado y la base fallando: deja su fila de
  etapa sin `[politica-tests]` ni `junit`, y sin global colgando.

Cada caso corre el gate de verdad sobre un repo git temporal y deja el árbol
byte-igual (sin worktrees temporales colgados).
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

import repo_base  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402
import cli.dev_worktree as dw  # noqa: E402 -- hasattr sobre el CLI delgado
import core.thresholds as umbrales  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

GEN = """\
import os
mode = open('junit-mode.txt', encoding='utf-8').read().strip()
if mode == 'ausente':
    raise SystemExit(0)
os.makedirs('reports', exist_ok=True)
cases = {
    'ok': ('<testsuite tests="2" failures="0" errors="0" skipped="0">'
           '<testcase classname="a" name="t1" time="0.1"/>'
           '<testcase classname="a" name="t2" time="0.2"/></testsuite>'),
    'fallo': ('<testsuite tests="2" failures="1" errors="0" skipped="0">'
              '<testcase classname="a" name="t1" time="0.1"/>'
              '<testcase classname="a" name="t2" time="0.2">'
              '<failure message="x">boom</failure></testcase></testsuite>'),
    'lento': ('<testsuite tests="1" failures="0" errors="0" skipped="0">'
              '<testcase classname="a" name="lento1" time="12"/></testsuite>'),
    'vacio': ('<testsuite tests="0" failures="0" errors="0" skipped="0">'
              '</testsuite>'),
}
with open('reports/junit.xml', 'w', encoding='utf-8') as f:
    f.write('<?xml version="1.0"?>' + cases[mode])
"""

GEN_ROJO = """\
import os
os.makedirs('reports', exist_ok=True)
with open('reports/junit.xml', 'w', encoding='utf-8') as f:
    f.write('<?xml version="1.0"?><testsuite tests="2" failures="1" errors="0" skipped="0">'
            '<testcase classname="a" name="t1" time="0.1"/>'
            '<testcase classname="a" name="t2" time="0.2">'
            '<failure message="x">boom</failure></testcase></testsuite>')
with open('prod.txt', encoding='utf-8') as f:
    raise SystemExit(1 if f.read() == 'viejo' else 0)
"""


@salta_en_rapido
@lento('git real: commits, worktrees y gate con junit en repos temporales')
class PoliticaTestsTest(unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="politica-tests-plantilla-")
        repo = Path(cls.tmp_plantilla.name) / "app"
        repo.mkdir()
        repo_base.ejecutar(repo, "init", "-q", "-b", "main")
        repo_base.escribir_config(
            repo, "[user]\n\temail = t@t\n\tname = t\n[core]\n\thooksPath = /dev/null\n")
        config_local(repo).write_text(
            'gestion = "GESTION"\ngate = "python3 gen.py"\n'
            'junit = "reports/junit.xml"\n')
        (repo / "gen.py").write_text(GEN)
        repo_base.ejecutar(repo, "add", ".")
        repo_base.ejecutar(repo, "commit", "-qm", "base")
        cls.tpl_repo = repo

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "app"
        repo_base.clonar(self.repo, origen=self.tpl_repo)
        self.gestion = Path(self.tmp.name) / "gestion"
        self.gestion.mkdir()
        # La gestion es por test: se reescribe y commitea para dejar el árbol limpio.
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "python3 gen.py"\n'
            'junit = "reports/junit.xml"\n')
        self.git("add", ".agent-relay/local.toml")
        self.git("-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", "gestion del test")
        self.lock = patch.dict(
            os.environ,
            {"VERIFICAR_COMMIT_LOCK_DIR": str(Path(self.tmp.name) / "candado")})
        self.lock.start()
        self.addCleanup(self.lock.stop)

    def git(self, *args):
        return subprocess.run(
            ["git", "-C", str(self.repo), *args],
            capture_output=True, text=True, check=True).stdout.strip()

    def commit_texto(self, nombre="x.txt", texto="x", mode="ok"):
        (self.repo / nombre).write_text(texto)
        (self.repo / "junit-mode.txt").write_text(mode)
        self.git("add", nombre, "junit-mode.txt")
        self.git("-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def filas(self):
        path = self.gestion / ".sesiones" / "gates.jsonl"
        if not path.is_file():
            return []
        return [json.loads(linea)
                for linea in path.read_text().splitlines() if linea.strip()]

    def corre_gate(self, sha):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            salido = dw_gate.gate(str(self.repo), sha)
        return salido, buf.getvalue()

    def sin_temporales(self):
        return "gate-" not in self.git("worktree", "list")

    def test_sin_junit_fila_sin_campos_y_veredicto_igual(self):
        # Candado 1 JUNIT-OBLIGATORIO: sin `junit` declarado el gate termina en
        # error con el mensaje, sin veredicto ni fila de resultado.
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "python3 gen.py"\n')
        sha = self.commit_texto()
        with self.assertRaisesRegex(ValueError, "junit"):
            self.corre_gate(sha)
        self.assertEqual(self.filas(), [])
        self.assertTrue(self.sin_temporales())

    def test_junit_cero_tests_avisa(self):
        # alcance 4: `junit` declarado y con 0 tests → rojo sin resultados.
        sha = self.commit_texto(mode="vacio")
        with self.assertRaises(ValueError):
            self.corre_gate(sha)
        fila = self.filas()[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["motivo"], "sin-resultados")
        self.assertEqual(fila["junit"]["tests"], 0)
        self.assertTrue(self.sin_temporales())

    def test_junit_con_tests_sin_estos_avisos(self):
        # SIN-TESTS: `junit` declarado y con tests → ninguno de los dos
        # avisos nuevos, en stdout ni en la fila.
        sha = self.commit_texto(mode="ok")
        salido, out = self.corre_gate(sha)
        self.assertEqual(salido, sha)
        fila = self.filas()[-1]
        self.assertEqual(fila["junit"]["tests"], 2)
        self.assertFalse(any("gate sin reporte de tests" in a
                             for a in fila["avisos"]))
        self.assertFalse(any("el JUnit no trae ningún test" in a
                             for a in fila["avisos"]))
        self.assertNotIn("gate sin reporte de tests", out)
        self.assertNotIn("el JUnit no trae ningún test", out)
        self.assertTrue(self.sin_temporales())

    def test_fallo_con_gate_verde_avisa_y_no_sigue_verde(self):
        self.assertEqual(contrato.junit(str(self.repo)), "reports/junit.xml")
        sha = self.commit_texto(mode="fallo")
        with self.assertRaises(ValueError):
            self.corre_gate(sha)
        fila = self.filas()[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["junit"]["tests"], 2)
        self.assertEqual(fila["junit"]["fallos"], 1)
        self.assertEqual(fila["junit"]["saltados"], 0)
        self.assertEqual(fila["fallos"], ["a > t2"])
        self.assertTrue(self.sin_temporales())

    def test_lento_12s_con_tope_10_avisa(self):
        (self.gestion / "umbrales.json").write_text(
            json.dumps({"pt_test_max_s": 10}))
        sha = self.commit_texto(mode="lento")
        salido, out = self.corre_gate(sha)
        self.assertEqual(salido, sha)
        fila = self.filas()[-1]
        self.assertTrue(any("sobre 10 s" in a and "lento1" in a
                            for a in fila["avisos"]))
        self.assertIn("[politica-tests]", out)
        self.assertTrue(self.sin_temporales())

    def test_lento_con_tope_0_no_avisa(self):
        with open(config_local(self.repo), "a", encoding="utf-8") as f:
            f.write("[topes]\npt_test_max_s = 0\n")
        sha = self.commit_texto(mode="lento")
        salido, out = self.corre_gate(sha)
        self.assertEqual(salido, sha)
        fila = self.filas()[-1]
        self.assertEqual(fila["avisos"], [])
        self.assertNotIn("[politica-tests]", out)
        self.assertTrue(self.sin_temporales())

    def test_declarado_ausente_es_rojo_sin_resultados(self):
        sha = self.commit_texto(mode="ausente")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf), self.assertRaises(ValueError):
            dw_gate.gate(str(self.repo), sha)
        self.assertIn("[politica-tests]", buf.getvalue())
        fila = self.filas()[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["motivo"], "sin-resultados")
        self.assertTrue(any("junit declarado y no generado" in a
                            for a in fila["avisos"]))
        self.assertTrue(self.sin_temporales())

    def test_ruta_con_puntos_o_absoluta_es_error_config(self):
        for mala in ("../x.xml", "/tmp/x.xml"):
            with self.subTest(mala=mala):
                config_local(self.repo).write_text(
                    f'gestion = "{self.gestion}"\ngate = "python3 gen.py"\n'
                    f'junit = "{mala}"\n')
                with self.assertRaises(ValueError):
                    contrato.junit(str(self.repo))
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "python3 gen.py"\n'
            'junit = "../x.xml"\n')
        self.git_fixture("add", ".agent-relay/local.toml")
        self.git_fixture("-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", "junit malo")
        sha = self.git_fixture("rev-parse", "HEAD")
        antes = len(self.filas())
        with patch.dict(os.environ, {"JUNIT_MODE": "ok"}):
            with self.assertRaisesRegex(ValueError, "junit debe ser relativo"):
                dw_gate.gate(str(self.repo), sha)
        self.assertEqual(len(self.filas()), antes, "un error de config no deja fila")
        self.assertTrue(self.sin_temporales())

    def test_pt_no_numerico_rechazado(self):
        for datos in ({"pt_fallos_max": "mucho"},
                      {"pt_test_max_s": True},
                      {"pt_test_max_s": [1]}):
            with self.subTest(datos=datos):
                with self.assertRaises(ValueError):
                    umbrales._validar(datos, "umbrales.json")
        self.assertEqual(umbrales.POR_DEFECTO["pt_fallos_max"], 0)
        self.assertEqual(umbrales.POR_DEFECTO["pt_test_max_s"], 10)

    def test_rojo_sin_fix_con_junit_deja_su_fila_sin_politica(self):
        # M-93 + MERGE-ETAPAS + ROJO-EN-REGISTRO: `_rojo_sin_fix` corre solo
        # los tests que toca el PR sobre la base. Aunque el proyecto declare
        # `junit` y el JUnit traiga fallos, no imprime `[politica-tests]` ni
        # trae `junit`/avisos; deja su fila de etapa (`rojo-sin-fix`) y no
        # cuelga estado global (la global `_POLITICA` ya no existe).
        (self.repo / "gen.py").write_text(GEN_ROJO)
        (self.repo / "prod.txt").write_text("viejo")
        (self.repo / "reports").mkdir(exist_ok=True)
        (self.repo / "reports" / "junit.xml").write_text(
            '<?xml version="1.0"?><testsuite tests="1" failures="0" errors="0" skipped="0">'
            '<testcase classname="a" name="t" time="0.1"/></testsuite>', encoding="utf-8")
        self.git_fixture("add", "gen.py", "prod.txt", "reports/junit.xml")
        self.git_fixture("-c", "user.name=t", "-c", "user.email=t@t",
                  "commit", "-qm", "base")
        base = self.git_fixture("rev-parse", "HEAD")
        (self.repo / "test_prod.py").write_text(
            "import unittest\nclass T(unittest.TestCase):\n"
            "    def test_nuevo(self):\n"
            "        self.assertEqual(open('prod.txt').read(), 'nuevo')\n")
        self.git_fixture("add", "test_prod.py")
        self.git_fixture("-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", "test que detecta el fix")
        head = self.commit_texto("prod.txt", "nuevo")
        self.assertEqual(self.filas(), [])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            dw_gate._rojo_sin_fix(str(self.repo), base, head)
        self.assertNotIn("[politica-tests]", buf.getvalue())
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["etapa"], filas[0]["resultado"]), ("rojo-sin-fix", "rojo"))
        self.assertNotIn("junit", filas[0])
        self.assertNotIn("avisos", filas[0])
        self.assertFalse(hasattr(dw, "_POLITICA"))
        self.assertTrue(self.sin_temporales())

    def test_rojo_sin_fix_sin_junit_deja_su_fila_sin_avisos(self):
        # SIN-TESTS + MERGE-ETAPAS + ROJO-EN-REGISTRO: `_rojo_sin_fix` corre
        # solo los tests que toca el PR sobre la base, nunca pasa por
        # `_politica_tests`: sin `junit` declarado tampoco imprime
        # `[politica-tests]` ni trae `junit`/avisos; deja su fila de etapa.
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "python3 gen.py"\n')
        (self.repo / "gen.py").write_text(GEN_ROJO)
        (self.repo / "prod.txt").write_text("viejo")
        (self.repo / "reports").mkdir(exist_ok=True)
        (self.repo / "reports" / "junit.xml").write_text(
            '<?xml version="1.0"?><testsuite tests="1" failures="0" errors="0" skipped="0">'
            '<testcase classname="a" name="t" time="0.1"/></testsuite>', encoding="utf-8")
        self.git_fixture("add", "gen.py", "prod.txt", ".agent-relay/local.toml", "reports/junit.xml")
        self.git_fixture("-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", "base")
        base = self.git_fixture("rev-parse", "HEAD")
        (self.repo / "test_prod.py").write_text(
            "import unittest\nclass T(unittest.TestCase):\n"
            "    def test_nuevo(self):\n"
            "        self.assertEqual(open('prod.txt').read(), 'nuevo')\n")
        self.git_fixture("add", "test_prod.py")
        self.git_fixture("-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", "test que detecta el fix")
        head = self.commit_texto("prod.txt", "nuevo")
        self.assertEqual(self.filas(), [])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            dw_gate._rojo_sin_fix(str(self.repo), base, head)
        self.assertNotIn("[politica-tests]", buf.getvalue())
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["etapa"], filas[0]["resultado"]), ("rojo-sin-fix", "rojo"))
        self.assertNotIn("junit", filas[0])
        self.assertNotIn("avisos", filas[0])
        self.assertTrue(self.sin_temporales())


if __name__ == "__main__":
    unittest.main()
