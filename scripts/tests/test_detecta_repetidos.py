import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import detecta_repetidos as dr


BASE = '''
import unittest

class Base(unittest.TestCase):
    def setUp(self):
        self.x = 1

    def test_uno(self):
        self.assertEqual(self.x, 1)

    def test_dos(self):
        self.assertEqual(self.x, 1)
'''

SUB_MISMA = BASE + '''

class Sub(Base):
    def test_nuevo(self):
        self.assertEqual(self.x, 1)
'''

SUB_OTRO_FIXTURE = BASE + '''

class Sub(Base):
    def setUp(self):
        self.x = 2

    def test_nuevo(self):
        self.assertEqual(self.x, 2)
'''

SUB_REDEFINE = BASE + '''

class Sub(Base):
    def test_uno(self):
        self.assertEqual(self.x, 1)
'''

SIN_HERENCIA = '''
import unittest

class Uno(unittest.TestCase):
    def test_uno(self):
        self.assertEqual(1, 1)

class Dos(unittest.TestCase):
    def test_uno(self):
        self.assertEqual(1, 1)
'''

TRIVIALES = '''
import unittest

class T(unittest.TestCase):
    def test_const(self):
        assert True

    def test_true(self):
        self.assertTrue(True)

    def test_false(self):
        self.assertFalse(False)

    def test_helper(self):
        self.verifica_algo()

    def verifica_algo(self):
        self.assertTrue(True)
'''


def reglas(texto):
    hallazgos, errores = dr.analiza_fuente(texto, "t.py")
    assert errores == []
    return hallazgos


class HeredadoTest(unittest.TestCase):
    def test_subclase_con_nuevo_repite_los_heredados(self):
        hs = reglas(SUB_MISMA)
        dups = [h for h in hs if h.regla == "HEREDADO-DUPLICADO"]
        self.assertEqual(sorted(h.simbolo for h in dups),
                         ["Sub.test_dos", "Sub.test_uno"])

    def test_fixture_distinto_no_es_hallazgo(self):
        hs = reglas(SUB_OTRO_FIXTURE)
        self.assertEqual([h for h in hs if h.regla == "HEREDADO-DUPLICADO"], [])

    def test_redefinido_corre_una_vez(self):
        hs = reglas(SUB_REDEFINE)
        dups = [h for h in hs if h.regla == "HEREDADO-DUPLICADO"]
        self.assertEqual([h.simbolo for h in dups], ["Sub.test_dos"])

    def test_mismo_nombre_sin_herencia_no_es_hallazgo(self):
        hs = reglas(SIN_HERENCIA)
        self.assertEqual([h for h in hs if h.regla == "HEREDADO-DUPLICADO"], [])

    def test_orden_estable(self):
        hs = reglas(SUB_MISMA)
        claves = [(h.regla, h.ruta, h.linea, h.simbolo) for h in hs]
        self.assertEqual(claves, sorted(claves))


class TrivialTest(unittest.TestCase):
    def test_constantes_que_siempre_pasan(self):
        hs = reglas(TRIVIALES)
        triv = sorted(h.simbolo for h in hs if h.regla == "ASERCION-TRIVIAL")
        self.assertEqual(triv, ["T.test_const", "T.test_false",
                                "T.test_true", "T.verifica_algo"])

    def test_llamar_a_un_helper_es_valido(self):
        hs = reglas(TRIVIALES)
        triv = [h for h in hs if h.regla == "ASERCION-TRIVIAL"
                and h.simbolo == "T.test_helper"]
        self.assertEqual(triv, [])


class ModosTest(unittest.TestCase):
    def test_audita_y_fallo_de_analisis(self):
        with tempfile.TemporaryDirectory() as tmp:
            malo = Path(tmp) / "malo.py"
            malo.write_text("def rota(:\n", encoding="utf-8")
            codigo = dr.main(["audita", tmp])
            self.assertEqual(codigo, 2)

    def test_entrega_compara_base_con_head(self):
        with tempfile.TemporaryDirectory() as tmp:
            sh = lambda *a: subprocess.run(
                ["git", "-C", tmp, *a], check=True, capture_output=True, text=True)
            sh("init", "-q", "-b", "main")
            sh("config", "user.email", "t@t")
            sh("config", "user.name", "t")
            f = Path(tmp) / "t_test.py"
            f.write_text(SUB_MISMA, encoding="utf-8")
            sh("add", ".")
            sh("commit", "-qm", "base")
            base = sh("rev-parse", "HEAD").stdout.strip()
            self.assertEqual(len(base), 40)
            f.write_text(SIN_HERENCIA, encoding="utf-8")
            sh("commit", "-qam", "limpia")
            head = sh("rev-parse", "HEAD").stdout.strip()
            antes = dr.cmd_entrega(type("A", (), {"repo": tmp, "base": base,
                                                  "head": head})())
            self.assertEqual(antes, 0)

    def test_entrega_con_ref_desconocida_falla(self):
        with tempfile.TemporaryDirectory() as tmp:
            subprocess.run(["git", "-C", tmp, "init", "-q", "-b", "main"],
                           check=True, capture_output=True)
            codigo = dr.main(["entrega", "--base", "0" * 40, "--head", "1" * 40,
                              "--repo", tmp])
            self.assertEqual(codigo, 2)


class RegresionDefectosTest(unittest.TestCase):
    def test_d1_nombres_unicode_no_se_pierden_en_el_delta(self):
        import contextlib
        import io
        with tempfile.TemporaryDirectory() as tmp:
            sh = lambda *a: subprocess.run(
                ["git", "-C", tmp, *a], check=True, capture_output=True, text=True)
            sh("init", "-q", "-b", "main")
            sh("config", "user.email", "t@t")
            sh("config", "user.name", "t")
            (Path(tmp) / "otro.py").write_text("x = 1\n", encoding="utf-8")
            sh("add", ".")
            sh("commit", "-qm", "base")
            base = sh("rev-parse", "HEAD").stdout.strip()
            f = Path(tmp) / "test_año.py"
            f.write_text("import unittest\n\nclass T(unittest.TestCase):\n"
                         "    def test_x(self):\n        assert True\n",
                         encoding="utf-8")
            sh("add", ".")
            sh("commit", "-qm", "head")
            head = sh("rev-parse", "HEAD").stdout.strip()
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                codigo = dr.main(["entrega", "--base", base, "--head", head,
                                  "--repo", tmp])
            salida = buf.getvalue()
            self.assertEqual(codigo, 0)
            self.assertIn("ASERCION-TRIVIAL", salida)

    def test_d2_segunda_ocurrencia_nueva_no_es_heredada(self):
        import contextlib
        import io
        with tempfile.TemporaryDirectory() as tmp:
            sh = lambda *a: subprocess.run(
                ["git", "-C", tmp, *a], check=True, capture_output=True, text=True)
            sh("init", "-q", "-b", "main")
            sh("config", "user.email", "t@t")
            sh("config", "user.name", "t")
            f = Path(tmp) / "t_test.py"
            f.write_text("import unittest\n\nclass T(unittest.TestCase):\n"
                         "    def test_m(self):\n        assert True\n",
                         encoding="utf-8")
            sh("add", ".")
            sh("commit", "-qm", "base")
            base = sh("rev-parse", "HEAD").stdout.strip()
            f.write_text("import unittest\n\nclass T(unittest.TestCase):\n"
                         "    def test_m(self):\n        assert True\n"
                         "        assert True\n",
                         encoding="utf-8")
            sh("commit", "-qam", "head")
            head = sh("rev-parse", "HEAD").stdout.strip()
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                codigo = dr.main(["entrega", "--base", base, "--head", head,
                                  "--repo", tmp])
            salida = buf.getvalue()
            self.assertEqual(codigo, 0)
            self.assertIn("(1 nuevos, 1 heredados de base)", salida)

    def test_d3_override_none_excluye_el_id_como_unittest(self):
        texto = ("import unittest\n\nclass Base(unittest.TestCase):\n"
                 "    def test_with_fixture(self):\n"
                 "        self.assertEqual(1, 1)\n\n"
                 "class DisabledCase(Base):\n"
                 "    test_with_fixture = None\n")
        hallazgos, errores = dr.analiza_fuente(texto, "t.py")
        self.assertEqual(errores, [])
        dups = [h for h in hallazgos if h.regla == "HEREDADO-DUPLICADO"
                and h.simbolo == "DisabledCase.test_with_fixture"]
        self.assertEqual(dups, [])


class SinRepeticionCandadoTest(unittest.TestCase):
    """Candado: las tres suites comparten fixtures sin heredar test methods."""

    ARCHIVOS = ("test_dev_worktree.py", "test_pm_sessions.py",
                "test_stale_worktrees.py")

    def test_ningun_testcase_hereda_tests_con_la_misma_preparacion(self):
        raiz = Path(__file__).resolve().parent
        dups = []
        for nombre in self.ARCHIVOS:
            texto = (raiz / nombre).read_text(encoding="utf-8")
            hallazgos, errores = dr.analiza_fuente(texto, nombre)
            self.assertEqual(errores, [])
            dups.extend(h for h in hallazgos if h.regla == "HEREDADO-DUPLICADO")
        self.assertEqual([h.linea_informe() for h in dups], [])


if __name__ == "__main__":
    unittest.main()
