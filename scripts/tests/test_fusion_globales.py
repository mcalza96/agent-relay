"""Candado FUSION-GLOBALES-R2: los CANDADO_GLOBAL corren sobre la fusión head↔main.

Dos ramas verdes por separado pueden romper un candado global al fundirse.
`_merge_pr` corre la completa (SUITE-AL-MERGEAR); `_candados_globales_fusion` corre
SOLO los módulos marcados CANDADO_GLOBAL sobre la fusión, antes del push, en
el camino al-día y en el sin-regate. Todo con dobles (protocolo-tests M-49):
`dw_cierre.git`, `_ancestor`, `_previa_fusion`, `_via_sin_regate`,
`_traer_revision`, `_candados_borrados`, `_stems_globales`, `_correr_en_temporal` y `pr_watch._gh`
son falsos; reales son `_merge_pr`,
`_candados_globales_fusion`, el lector del JUnit y el registro en gates.jsonl.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import cierre as dw_cierre  # noqa: E402
from dw import fallos  # noqa: E402
import pr_watch  # noqa: E402


class FusionGlobalesTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 adapters/gate/python_unittest.py correr '
            '--junit reports/junit.xml -- discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\nmerge_autoriza = ["po"]\n' % self.gestion)
        self.scratch = base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        # Un módulo global de verdad en el checkout (el gate lo incluye siempre).
        tests = Path(self.project, "scripts", "tests")
        tests.mkdir(parents=True)
        Path(tests, "test_global_fusion.py").write_text(
            "import unittest\n\nCANDADO_GLOBAL = True\n")
        self.head = "a" * 40
        self.otra = "b" * 40  # rama verde que ya está en main
        self.main = "c" * 40
        self.tree = "e" * 40
        self.fusion = "f" * 40
        self.nuevo = "d" * 40
        self.merges = []
        self.corridas = []
        self.codigo = 1
        self.salida = ("FAIL: test_choque (test_global_fusion.Choque)\n"
                       "FAILED (failures=1)\n")

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, repo, *args):
        a = list(args)
        if a == ["fetch", "origin", "main"]:
            return ""
        if a == ["rev-parse", "refs/remotes/origin/main"]:
            return self.nuevo if self.merges else self.main
        if a == ["merge-tree", "--write-tree", "--no-messages", self.main, self.head]:
            return self.tree
        if a == ["-c", "user.name=gate", "-c", "user.email=gate@local", "commit-tree",
                 self.tree, "-p", self.main, "-p", self.head,
                 "-m", "fusion temporal: candados globales"]:
            return self.fusion
        raise AssertionError(f"git inesperado en el candado: {a!r}")

    def _ancestor(self, project, older, newer):
        return (older, newer) in [(self.main, self.otra), (self.otra, self.main)]

    def _gh(self, repo, *args):
        if args[:2] == ("pr", "merge"):
            self.assertEqual(args[-2:], ("--match-head-commit", self.head))
            self.merges.append(args)
            return ""
        if args[:2] == ("pr", "view"):
            if self.merges:
                return json.dumps({"state": "MERGED", "mergeCommit": {"oid": self.nuevo}})
            return json.dumps({"state": "OPEN", "mergeCommit": None})
        raise AssertionError(f"gh inesperado en el candado: {args!r}")

    def _junit(self):
        if self.codigo:
            xml = ('<?xml version="1.0"?><testsuite tests="1" failures="1" errors="0" skipped="0">'
                   '<testcase classname="test_global_fusion" name="choque" time="0.1">'
                   '<failure message="boom">boom</failure></testcase></testsuite>')
        elif "Ran 0 tests" in self.salida:
            xml = ('<?xml version="1.0"?><testsuite tests="0" failures="0" errors="0" '
                   'skipped="0"></testsuite>')
        else:
            xml = ('<?xml version="1.0"?><testsuite tests="1" failures="0" errors="0" '
                   'skipped="0"></testsuite>')
        (self.scratch / "reports" / "junit.xml").write_text(xml, encoding="utf-8")
        return fallos._leer_junit(str(self.scratch), "reports/junit.xml", str(self.project))

    def _correr(self, project, tip, comando, **kw):
        self.corridas.append((tip, comando, kw.get("extra_env")))
        return self.codigo, self.salida, self._junit()

    def _filas(self):
        import gestion
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines()]

    def _dos_verdes(self):
        """Dos ramas verdes por separado: head y la que ya entró a main."""
        import gestion
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        for pr, sha in ((1, self.head), (2, self.otra)):
            with ruta.open("a") as f:
                f.write(json.dumps({"proyecto": "app", "pr": pr, "sha": sha,
                                    "resultado": "ok", "fallos": []}) + "\n")

    def _parches(self):
        return (
            patch.object(dw_cierre, "git", side_effect=self._git),
            patch.object(dw_cierre, "_ancestor", side_effect=self._ancestor),
            patch.object(dw_cierre, "_previa_fusion", return_value=(True, 0.0, [])),
            patch.object(dw_cierre, "_via_sin_regate",
                         return_value=(True, self.otra, "")),
            patch.object(dw_cierre, "_traer_revision", return_value=None),
            patch.object(dw_cierre, "gate", return_value=self.head),
            patch.object(dw_cierre, "_candados_borrados", return_value=None),
            patch.object(dw_cierre, "_correr_en_temporal", side_effect=self._correr),
            patch.object(dw_cierre, "_stems_globales",
                         side_effect=lambda project, revs, **kw: {"test_global_fusion"}),
            patch.object(pr_watch, "_gh", side_effect=self._gh),
        )

    def test_fusion_rompe_candado_no_mergea_y_nombra_el_modulo(self):
        self._dos_verdes()
        with contextlib.ExitStack() as pila:
            for parche in self._parches():
                pila.enter_context(parche)
            with self.assertRaises(ValueError) as ctx:
                dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-R2")
        mensaje = str(ctx.exception)
        self.assertIn("test_global_fusion", mensaje)
        self.assertIn("no se mergeó", mensaje)
        self.assertEqual(self.merges, [])
        self.assertEqual(len(self.corridas), 1)
        self.assertEqual(self.corridas[0][0], self.fusion)
        self.assertEqual(self.corridas[0][1],
                         "python3 adapters/gate/python_unittest.py correr --junit "
                         "reports/junit.xml -- test_global_fusion")
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        self.assertEqual(totales[0]["resultado"], "error")
        self.assertEqual(totales[0]["regate"], "requerido")

    def test_fusion_verde_mergea_igual(self):
        self.codigo = 0
        self.salida = "Ran 1 test in 0.001s\n\nOK\n"
        with contextlib.ExitStack() as pila:
            for parche in self._parches():
                pila.enter_context(parche)
            sha = dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-R2")
        self.assertEqual(sha, self.nuevo)
        self.assertEqual(len(self.merges), 1)
        self.assertEqual(len(self.corridas), 1)
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(totales[0]["regate"], "omitido")

    def test_camino_al_dia_tambien_corre_los_globales(self):
        self.codigo = 0
        self.salida = "Ran 1 test in 0.001s\n\nOK\n"
        def al_dia(project, older, newer):
            return True
        with contextlib.ExitStack() as pila:
            for parche in self._parches():
                pila.enter_context(parche)
            pila.enter_context(patch.object(dw_cierre, "_ancestor", side_effect=al_dia))
            sha = dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-R2")
        self.assertEqual(sha, self.nuevo)
        self.assertEqual(self.corridas[0][0], self.fusion)

    def test_suite_vacia_es_rojo_fail_closed(self):
        self.codigo = 0
        self.salida = "Ran 0 tests in 0.001s\n\nOK\n"
        with contextlib.ExitStack() as pila:
            for parche in self._parches():
                pila.enter_context(parche)
            with self.assertRaises(ValueError) as ctx:
                dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-R2")
        self.assertIn("test_global_fusion", str(ctx.exception))
        self.assertEqual(self.merges, [])


if __name__ == "__main__":
    unittest.main()
