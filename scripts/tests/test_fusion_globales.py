"""Candado FUSION-GLOBALES (M-1582): mergear corre los candados globales sobre la fusión.

Dos ramas verdes por separado (173 y 171, M-1525) cuya fusión rompe un candado
global de tope: `_merge_pr` no mergea e informa qué candado falló. En seco, con
dobles y sin procesos reales (protocolo-tests M-49): `git`, `_previa_fusion`,
`_traer_revision`, `_candados_borrados`, `pr_watch._gh`,
`_correr_en_temporal`, `_lanzar_main_post_merge` y
`_actualizar_skill_instalada` son falsos; reales son `_globales_fusion`,
`_correr_globales`, `_via_sin_regate`, `_merge_pr` y el registro en
gates.jsonl (archivos).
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
from dw import cierre as dw_cierre, gate as dw_gate, nucleo as dw_nucleo  # noqa: E402
import pr_watch  # noqa: E402
import suite_semaforo  # noqa: E402


CABEZA_173 = "h" * 40  # head del PR (rama 173), verde por separado
MAIN_171 = "m" * 40  # origin/main con la 171, verde por separado
BASE = "b" * 40  # base común de ambas
G = "9" * 40  # main sobre el que pasó el gate del head (vía sin regate)
TREE_FUSION = "t" * 40  # árbol de la fusión 171+173
FUSION = "f" * 40  # commit temporal de la fusión (commit-tree, sin ref)
NUEVO = "n" * 40  # merge commit que nace en origin
MERGE_BASE = "d" * 40

SALIDA_VERDE = "..\n----------------------------------------------------------------------\nRan 2 tests in 0.400s\n\nOK\n"
SALIDA_ROJA = """\
======================================================================
FAIL: test_choque (test_tope.Tope)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "...", line 1, in test_choque
    self.assertEqual(1, 2)
AssertionError: 1 != 2

----------------------------------------------------------------------
Ran 3 tests in 0.500s

FAILED (failures=1)
"""


class FusionGlobalesTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        gestion = str(base / "gestion")
        os.makedirs(gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gestion)
        self.gitdir = str(base / "gitdir")
        os.makedirs(self.gitdir)
        self.merges = []
        self.corridas = []  # (sha, comando) de cada corrida de globales

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, repo, *args):
        a = list(args)
        if a[0] == "fetch":
            return ""
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return self.gitdir
        if a == ["rev-parse", "refs/remotes/origin/main"]:
            return NUEVO if self.merges else MAIN_171
        if a == ["merge-tree", "--write-tree", "--no-messages", MAIN_171, CABEZA_173]:
            return TREE_FUSION
        if a[:1] == ["commit-tree"]:
            self.assertEqual(a[1:6], [TREE_FUSION, "-p", MAIN_171, "-p", CABEZA_173])
            return FUSION
        if a == ["merge-base", MAIN_171, CABEZA_173]:
            return MERGE_BASE
        if a == ["diff", "--name-only", "--no-renames", G, MAIN_171]:
            return "a171.txt\n"
        if a == ["diff", "--name-only", "--no-renames", MERGE_BASE, CABEZA_173]:
            return "b173.txt\n"
        if a == ["ls-tree", "-r", "--name-only", FUSION]:
            return "tests/test_tope.py\ntests/test_otro.py\n"
        if a == ["show", FUSION + ":tests/test_tope.py"]:
            return "import unittest\n\nCANDADO_GLOBAL = True\n"
        if a == ["show", FUSION + ":tests/test_otro.py"]:
            return "import unittest\n"
        raise AssertionError(f"git inesperado en el candado: {a!r}")

    def _correr(self, repo, tip, comando):
        self.corridas.append((tip, comando))
        self.assertIn("test_tope", comando)
        self.assertNotIn("test_otro", comando)
        if tip == FUSION:
            print(self.roja and SALIDA_ROJA or SALIDA_VERDE)
            return self.roja and 1 or 0
        print(SALIDA_VERDE)
        return 0

    def _gh(self, repo, *args):
        if args[:2] == ("pr", "merge"):
            self.assertEqual(args[-2:], ("--match-head-commit", CABEZA_173))
            self.merges.append(args)
            return ""
        if args[:2] == ("pr", "view"):
            if self.merges:
                return json.dumps({"state": "MERGED",
                                   "mergeCommit": {"oid": NUEVO}})
            return json.dumps({"state": "OPEN", "mergeCommit": None})
        raise AssertionError(f"gh inesperado en el candado: {args!r}")

    @contextlib.contextmanager
    def _cupo(self, **_kw):
        yield 0.0

    def _fila_gate_base(self):
        import gestion
        gem = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        gem.parent.mkdir(parents=True, exist_ok=True)
        with gem.open("a", encoding="utf-8") as f:
            f.write(json.dumps({"proyecto": os.path.basename(os.path.abspath(self.project)),
                                "ticket": "T-1", "pr": 1, "sha": CABEZA_173,
                                "resultado": "ok", "gate_base": G}) + "\n")

    def _ancestor_fn(self, project, older, newer):
        if (older, newer) == (MAIN_171, CABEZA_173):
            return self.al_dia  # False: head atrasado (sin regate); True: head al día
        self.assertIn((older, newer), [(G, MAIN_171), (G, CABEZA_173)])
        return True

    def _parches(self):
        return (patch.object(dw_cierre, "git", side_effect=self._git),
                patch.object(dw_gate, "git", side_effect=self._git),
                patch.object(dw_nucleo, "git", side_effect=self._git),
                patch.object(dw_cierre, "_ancestor", side_effect=self._ancestor_fn),
                patch.object(dw_gate, "_ancestor", side_effect=self._ancestor_fn),
                patch.object(dw_cierre, "_previa_fusion", return_value=(True, 0.0, [])),
                patch.object(dw_cierre, "_traer_revision", return_value=None),
                patch.object(dw_cierre, "_candados_borrados", return_value=None),
                patch.object(dw_gate, "_correr_en_temporal", side_effect=self._correr),
                patch.object(suite_semaforo, "con_cupo", self._cupo),
                patch.object(pr_watch, "_gh", side_effect=self._gh),
                patch.object(dw_cierre, "_lanzar_main_post_merge"),
                patch.object(dw_cierre, "_actualizar_skill_instalada"))

    def _merge_pr(self, *parches):
        for p in parches:
            p.start()
        self.addCleanup(lambda: [p.stop() for p in parches])
        return dw_cierre._merge_pr(self.project, 1, lambda: CABEZA_173, ticket="T-1",
                                   post_merge={"root": "r", "pm": "PM-x"})

    def test_fusion_roja_no_mergea_e_informa_el_candado(self):
        """173 y 171 verdes por separado; su fusión rompe test_tope: no mergea y lo nombra."""
        self.roja, self.al_dia = True, False
        self._fila_gate_base()  # el head trae gate ok (verde por separado)
        with self.assertRaisesRegex(ValueError, "candado global test_tope"):
            self._merge_pr(*self._parches())
        self.assertEqual(self.merges, [])  # no se tocó main ni la rama
        corridas_fusion = [c for c in self.corridas if c[0] == FUSION]
        self.assertEqual(len(corridas_fusion), 1)  # los globales corrieron sobre la fusión

    def test_ramas_verdes_por_separado(self):
        """Premisa del caso 173/171: cada lado pasa el mismo candado que la fusión rompe."""
        self.roja = True
        for lado in (MAIN_171, CABEZA_173):
            with patch.object(dw_cierre, "git", side_effect=self._git), \
                 patch.object(dw_gate, "_correr_en_temporal", side_effect=self._correr):
                import gestion
                codigo, _ = dw_cierre._correr_globales(self.project, lado, ["test_tope"],
                                                       gestion.gate(self.project))
                self.assertEqual(codigo, 0)

    def test_fusion_verde_al_dia_mergea(self):
        """Vía con regate (head al día): fusión verde → mergea."""
        self.roja, self.al_dia = False, True
        sha = self._merge_pr(*self._parches())
        self.assertEqual(sha, NUEVO)
        self.assertEqual(len(self.merges), 1)
        self.assertEqual([c[0] for c in self.corridas], [FUSION])

    def test_fusion_verde_sin_regate_mergea(self):
        """Vía sin regate (head atrasado disjunto): fusión verde → mergea."""
        self.roja, self.al_dia = False, False
        self._fila_gate_base()
        sha = self._merge_pr(*self._parches())
        self.assertEqual(sha, NUEVO)
        self.assertEqual(len(self.merges), 1)
        self.assertEqual([c[0] for c in self.corridas], [FUSION])


class SinDuplicadoTest(unittest.TestCase):
    def test_cierre_sin_regex_propia_de_candado_global(self):
        """Candado R2 (M-1602): la regex canónica vive solo en gate.py.

        Falla si alguien reintroduce en cierre.py una regex propia de
        CANDADO_GLOBAL o un descubrimiento paralelo (`_FUSION_GLOBAL_RE`,
        `_globales_en`).
        """
        fuente_cierre = Path(dw_cierre.__file__).read_text(encoding="utf-8")
        self.assertNotIn("_FUSION_GLOBAL_RE", fuente_cierre)
        self.assertNotIn("_globales_en", fuente_cierre)
        self.assertNotRegex(fuente_cierre, r"re\.compile\(.*CANDADO_GLOBAL")
        self.assertIn("puerta._globales(", fuente_cierre)  # usa la canónica vía gate
        fuente_gate = Path(dw_gate.__file__).read_text(encoding="utf-8")
        self.assertIn("_CANDADO_GLOBAL_RE", fuente_gate)
        self.assertIn("def _globales(", fuente_gate)


if __name__ == "__main__":
    unittest.main()
