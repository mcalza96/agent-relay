"""ROJO-JUNIT-CON-ERRORES: fallos más errores solo es rojo si cada error lo es.

Unitarios con el mismo doble de `test_rojo_en_registro.py`: `self.politica` es
el resumen del JUnit y `dw_gate.git` dobla el diff. Sin procesos ni login.
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from core import receipt_contract as contrato; from gate import runner as dw_gate; from worktree import state as dw_nucleo  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class JuntoConErroresTest(unittest.TestCase):
    """El veredicto JUnit-mile: los errores se clasifican todos, con el doble."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.commondir = Path(self.tmp.name) / "common"
        self.commondir.mkdir()
        self.temporal = Path(self.tmp.name) / "temporal"
        self.temporal.mkdir()
        self.difflines = []
        self.headfiles = []
        self.base_docs = {}
        self.head_docs = {}
        self.politica = None
        self.salida_acotada = ""
        self.filas = []
        dobles = [
            patch.object(dw_gate, "git", side_effect=self.git_falso),
            patch.object(dw_nucleo, "git", side_effect=self.git_falso),
            patch.object(contrato, "rojo", return_value="python3 -m unittest {tests}"),
            patch.object(dw_gate, "_correr_en_temporal", side_effect=self.correr_falso),
            patch.object(dw_gate, "_registrar_gate",
                         side_effect=lambda proyecto, f: self.filas.append(f)),
            patch.object(dw_gate, "gate",
                         side_effect=AssertionError("el rojo nunca corre la suite completa")),
        ]
        for doble in dobles:
            doble.start()
            self.addCleanup(doble.stop)

    def git_falso(self, repo, *args):
        if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
            return str(self.commondir)
        if args[0] == "rev-parse" and args[1].endswith("^{commit}"):
            return args[1][:-9]
        if args[0] == "rev-parse" and ":" in args[1]:
            return "blob-de-" + args[1]
        if args[0] == "diff":
            return "\n".join(self.difflines)
        if args[0] == "ls-tree":
            return "\n".join(self.headfiles)
        if args[0] == "show":
            rev, _, ruta = args[1].partition(":")
            docs = self.head_docs if rev == HEAD else self.base_docs
            return docs.get(ruta, "import unittest\n")
        raise AssertionError(f"git inesperado: {args}")

    def correr_falso(self, project, tip, comando, extra_env=None, superponer=None):
        for ruta in (superponer or ("", []))[1]:  # the tree run writes these files of the head
            (self.temporal / ruta).parent.mkdir(parents=True, exist_ok=True)
            (self.temporal / ruta).write_text("")
        return 1, self.salida_acotada, self.politica

    def resumen(self, **campos):
        base = {"tests": 2, "fallos": 0, "fallidos": 0, "errores": 0,
                "saltados": 0, "flaky": 0, "lentos": [], "nombres": [],
                "errores_mensajes": []}
        base.update(campos)
        return base

    def prepara(self, *, difflines=None, headfiles=None):
        self.difflines = difflines if difflines is not None else ["pkg/test_x.py"]
        self.headfiles = headfiles if headfiles is not None else ["pkg/test_x.py"]

    def rojo(self):
        return dw_gate._rojo_sin_fix("proyecto", BASE, HEAD)

    def test_1_fallos_sin_errores_detecta(self):
        self.prepara(difflines=["pkg/test_x.py", "pkg/test_y.py"],
                     headfiles=["pkg/test_x.py", "pkg/test_y.py"])
        self.politica = (self.resumen(tests=2, fallos=2, fallidos=2), [])
        self.assertIsNone(self.rojo())
        self.assertEqual([(f["etapa"], f["resultado"], f["cache"]) for f in self.filas],
                         [("rojo-sin-fix", "rojo", None)])

    def test_2_fallos_mas_un_error_ilegitimo_rechaza(self):
        # Candado 2 = reemplazo 1:1 de test_fallo_real_mas_carga_sigue_siendo_rojo.
        self.prepara(difflines=["pkg/test_x.py", "pkg/test_y.py"],
                     headfiles=["pkg/test_x.py", "pkg/test_y.py"])
        self.politica = (self.resumen(tests=2, fallos=2, fallidos=1, errores=1,
                                      errores_mensajes=["list index out of range"]), [])
        self.salida_acotada = (
            "ERROR: test_y (pkg.test_y.TestY.test_y)\n"
            "IndexError: list index out of range\n"
            "FAIL: test_algo (pkg.test_x.TestX.test_algo)\n"
            "AssertionError: 1 != 2\n")
        with self.assertRaisesRegex(ValueError, "el test no carga sobre la base"):
            self.rojo()
        with self.assertRaisesRegex(ValueError,
                                    "1 de 1 errores no es legítimo: list index out of range"):
            self.rojo()
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas],
                         [("rojo-sin-fix", "carga"), ("rojo-sin-fix", "carga")])

    def test_3_fallos_mas_errores_legitimos_detecta(self):
        self.prepara(difflines=["A\tsrc.py", "scripts/tests/test_x.py"],
                     headfiles=["src.py", "scripts/tests/test_x.py"])
        self.base_docs = {"src.py": "x = 1\n"}
        self.head_docs = {"src.py": "x = 1\nnuevo = 2\n"}
        mensaje = "AttributeError: <module 'dw.aprobaciones'> does not have the attribute 'nuevo'"
        self.politica = (self.resumen(tests=20, fallos=20, fallidos=18, errores=2,
                                      errores_mensajes=[mensaje, mensaje]), [])
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertIsNone(self.rojo())
        self.assertIn("rojo legítimo", buf.getvalue())
        self.assertEqual([(f["etapa"], f["resultado"], f["cache"]) for f in self.filas],
                         [("rojo-sin-fix", "rojo", None)])

    def test_4_todos_los_errores_no_solo_el_ultimo(self):
        self.prepara(difflines=["A\tsrc.py", "scripts/tests/test_x.py"],
                     headfiles=["src.py", "scripts/tests/test_x.py"])
        self.base_docs = {"src.py": "x = 1\n"}
        self.head_docs = {"src.py": "x = 1\nnuevo = 2\n"}
        legitimo = "AttributeError: does not have the attribute 'nuevo'"
        self.politica = (self.resumen(tests=3, fallos=3, fallidos=1, errores=2,
                                      errores_mensajes=["list index out of range",
                                                        legitimo]), [])
        self.salida_acotada = (
            "ERROR: test_malo\nIndexError: list index out of range\n"
            f"ERROR: test_bueno\n{legitimo}\n")  # el último del log es el legítimo
        with self.assertRaisesRegex(ValueError,
                                    "1 de 2 errores no es legítimo: list index out of range"):
            self.rojo()
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas],
                         [("rojo-sin-fix", "carga")])

    def test_5_regresion_pr_527(self):
        self.prepara(difflines=["A\tsrc.py", "scripts/tests/test_x.py"],
                     headfiles=["src.py", "scripts/tests/test_x.py"])
        self.base_docs = {"src.py": "x = 1\n"}
        self.head_docs = {"src.py": "x = 1\ndef encolar_merge():\n    pass\n"}
        legitimo = "AttributeError: does not have the attribute 'encolar_merge'"
        mensajes = [legitimo] * 6 + ["list index out of range"] * 3
        self.politica = (self.resumen(tests=27, fallos=27, fallidos=18, errores=9,
                                      errores_mensajes=mensajes), [])
        with self.assertRaisesRegex(ValueError,
                                    "3 de 9 errores no es legítimo: list index out of range"):
            self.rojo()
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas],
                         [("rojo-sin-fix", "carga")])

    def test_6_parsear_trae_un_mensaje_por_error(self):
        junit = (
            '<testsuite tests="4">'
            '<testcase classname="pkg.test_x" name="test_a">'
            '<error message="list index out of range"/></testcase>'
            '<testcase classname="pkg.test_x" name="test_b">'
            '<error message="does not have the attribute \'nuevo\'"/></testcase>'
            '<testcase classname="pkg.test_x" name="test_c">'
            '<failure message="1 != 2"/></testcase>'
            '<testcase classname="pkg.test_x" name="test_conocido">'
            '<error message="error conocido"/></testcase>'
            '</testsuite>')
        ruta = Path(self.tmp.name) / "junit.xml"
        ruta.write_text(junit, encoding="utf-8")
        resumen, aviso, _ = frontera._parsear(
            str(ruta), 0, frozenset({"pkg.test_x > test_conocido"}))
        self.assertIsNone(aviso)
        self.assertEqual((resumen["errores"], resumen["fallidos"]), (2, 1))
        self.assertEqual(resumen["errores_mensajes"],
                         ["list index out of range", "does not have the attribute 'nuevo'"])
        self.assertEqual(resumen["conocidos"], ["pkg.test_x > test_conocido"])


if __name__ == "__main__":
    unittest.main()
