"""Candado MERGE-SIN-REGATE-M1205: el gate selectivo deja sha/tree en la fila.

Camino que ningún test cubría: la fila incremental (`_gate_incremental`) no
traía `sha` (solo `base`, `modulos`, `gate_base`), así que `_gate_base_de`
(exige `fila.sha == head`) nunca encontraba G y todo PR con gate selectivo
caía en sin-gate con regate. Todo con dobles, sin procesos reales
(protocolo-tests M-49): `dw_nucleo.git`, `_ancestor`, `_previa_fusion`,
`_traer_revision`, `_candados_borrados`, `pr_watch._gh`,
`dw_gate._correr_en_temporal` y `dw_cierre._actualizar_skill_instalada` son
falsos; reales son `dw_gate._gate_incremental`, `dw_gate._gate_base_de`,
`dw_gate._via_sin_regate`, `dw_cierre._merge_pr` y el registro en gates.jsonl (archivos).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw import cierre as dw_cierre, gate as dw_gate, nucleo as dw_nucleo  # noqa: E402
import _junit_falso  # noqa: E402
import pr_watch  # noqa: E402


class GateSelectivoSinRegateTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        gestion = str(base / "gestion")
        os.makedirs(gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n'
            'junit = "reports/junit.xml"\nmerge_autoriza = ["po"]\n' % gestion)
        self.gitdir = str(base / "gitdir")
        os.makedirs(self.gitdir)
        self.head = "a" * 40  # head del PR, gateado con gate selectivo
        self.base_full = "9" * 40  # head del gate completo base
        self.g = "b" * 40  # main sobre el que pasó el gate (G)
        self.main = "c" * 40  # origin/main avanzado con archivo ajeno
        self.merge_base = "d" * 40  # merge-base(main, head)
        self.tree = "e" * 40
        self.nuevo = "f" * 40  # merge commit que nace en origin
        self.merges = []
        self.gestion = gestion

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, repo, *args):
        a = list(args)
        if a[0] == "fetch":
            return ""
        if a[0] == "rev-parse" and len(a) == 2 and a[1].endswith("^{commit}"):
            return a[1][:-9]
        if a[0] == "rev-parse" and len(a) == 2 and a[1].endswith("^{tree}"):
            return self.tree
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return self.gitdir
        if a == ["rev-parse", "refs/remotes/origin/main"]:
            return self.nuevo if self.merges else self.main
        if a[0] == "merge-base" and a[1:] == [self.main, self.head]:
            return self.merge_base
        if a == ["diff", "--name-only", "--no-renames", self.g, self.main]:
            return "ajeno.txt\n"
        if a == ["diff", "--name-only", "--no-renames", self.merge_base, self.head]:
            return "mio.txt\n"
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            # Escaneo unificado de CANDADO_GLOBAL: sin .py no hay show ni globales.
            return "ajeno.txt\nmio.txt\n"
        raise AssertionError(f"git inesperado en el candado: {a!r}")

    def _ancestor(self, project, older, newer):
        if (older, newer) == (self.main, self.head):
            return False  # el head atrasa origin/main
        self.assertIn((older, newer),
                      [(self.g, self.main), (self.g, self.head)])
        return True

    def _gh(self, repo, *args):
        if args[:2] == ("pr", "merge"):
            self.assertEqual(args[-2:], ("--match-head-commit", self.head))
            self.merges.append(args)
            return ""
        if args[:2] == ("pr", "view"):
            if self.merges:
                return json.dumps({"state": "MERGED",
                                   "mergeCommit": {"oid": self.nuevo}})
            return json.dumps({"state": "OPEN", "mergeCommit": None})
        raise AssertionError(f"gh inesperado en el candado: {args!r}")

    def _filas(self):
        import gestion
        gem = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(l) for l in gem.read_text(encoding="utf-8").splitlines()]

    def test_selectivo_deja_sha_y_tree_en_la_fila(self):
        # La fila incremental (`_gate_incremental`) trae `sha` y `tree` del head gateado.
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_nucleo, "git", side_effect=self._git), \
             patch.object(dw_gate, "_correr_en_temporal",
                          return_value=(0, "", (_junit_falso.resumen(), []))):
            tip = dw_gate._gate_incremental(self.project, self.head, ["test_mio"],
                                            self.base_full, ticket="T-1", pr=1,
                                            gate_base=self.g)
        self.assertEqual(tip, self.head)
        filas = self._filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["sha"], filas[0]["tree"],
                          filas[0]["gate_base"], filas[0]["resultado"]),
                         (self.head, self.tree, self.g, "ok-incremental"))


if __name__ == "__main__":
    unittest.main()
