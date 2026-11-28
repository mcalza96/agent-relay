"""Candado MERGE-RAPIDO: mergear falla barato primero.

Un PR que borra una aserción sin `--candados-ok` se rechaza sin invocar
`_correr_en_temporal` (aunque haya verde para reusar). Los reusos de globales
sobre la fusión (al día y atrasado sin solape) se fueron con el atajo
(FILA-MERGE-ARBOL-EXACTO: la completa corre siempre sobre F y `gate()` reusa
por árbol).

Todo con dobles (protocolo-tests M-49): `dw_cierre.git`, `_ancestor`,
`_previa_fusion`, `_via_sin_regate`, `_traer_revision`, `_candados_borrados`,
`_stems_globales` y `pr_watch._gh` son falsos.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import cierre as dw_cierre  # noqa: E402
import pr_watch  # noqa: E402


class MergeRapidoTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po"]\n' % self.gestion)
        tests = Path(self.project, "scripts", "tests")
        tests.mkdir(parents=True)
        Path(tests, "test_global_rapido.py").write_text(
            "import unittest\n\nCANDADO_GLOBAL = True\n")
        self.head = "a" * 40
        self.main = "c" * 40
        self.tree = "e" * 40  # merge-tree(main, head)
        self.otro_tree = "0" * 40  # árbol de una fila verde vieja
        self.fusion = "f" * 40
        self.nuevo = "d" * 40
        self.g = "b" * 40
        self.merges = []
        self.corridas = []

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

    def _nunca(self, project, tip, comando, **kw):
        raise AssertionError("_correr_en_temporal no debe correrse con el verde reusado")

    def _corre(self, project, tip, comando, **kw):
        self.corridas.append((tip, comando))
        return 0, "Ran 1 test in 0.001s\n\nOK\n"

    def _verde(self, tree, resultado="ok"):
        import gestion
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a") as f:
            f.write(json.dumps({"proyecto": "app", "pr": 1, "sha": self.head,
                                "tree": tree, "gate_base": self.main,
                                "resultado": resultado, "fallos": []}) + "\n")

    def _filas(self):
        import gestion
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines()]

    def _total(self):
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        return totales[0]

    def _parches(self, *, al_dia, candados=None):
        def ancestor(project, older, newer):
            return True if al_dia else (older, newer) != (self.main, self.head)
        return (
            patch.object(dw_cierre, "git", side_effect=self._git),
            patch.object(dw_cierre, "_ancestor", side_effect=ancestor),
            patch.object(dw_cierre, "_previa_fusion", return_value=(True, 0.0, [])),
            patch.object(dw_cierre, "_via_sin_regate", return_value=(True, self.g, "")),
            patch.object(dw_cierre, "_traer_revision", return_value=None),
            patch.object(dw_cierre, "gate", return_value=self.head),
            patch.object(dw_cierre, "_candados_borrados",
                         side_effect=candados or (lambda *a: None)),
            patch.object(pr_watch, "_gh", side_effect=self._gh),
            patch.object(dw_cierre, "_stems_globales",
                         side_effect=lambda project, revs, **kw: {"test_global_rapido"}),
        )

    def test_candados_rechaza_sin_suite_aunque_haya_verde(self):
        self._verde(self.tree)
        def borrados(project, head, candados_ok=None):
            raise ValueError("candados: el PR borra 1 aserción sin justificación")
        with contextlib.ExitStack() as pila:
            for parche in self._parches(al_dia=True, candados=borrados):
                pila.enter_context(parche)
            pila.enter_context(patch.object(dw_cierre, "_correr_en_temporal",
                                            side_effect=self._nunca))
            with self.assertRaisesRegex(ValueError, "candados"):
                dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-R")
        self.assertEqual(self.merges, [])
        self.assertEqual(self.corridas, [])
        total = self._total()
        self.assertEqual(total["resultado"], "error")

if __name__ == "__main__":
    unittest.main()
