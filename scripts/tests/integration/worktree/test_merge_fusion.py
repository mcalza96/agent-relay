"""MERGE-FUSION · la PR atrasada sin G gatea la fusión y mergea sin rebotar al PM.

Candados del alcance sobre el ecosistema falso (`fixtures/eco_falso`): el gate
es `sh` y el veredicto sale del JUnit, sin Python ni Node como sujeto. Un caso
por candado: sin G con fusión limpia mergea (rojo sin el fix: «re-registra»);
fusión limpia que rompe un test no mergea y nombra el test; conflicto vuelve
al PM. Todo con git real y el gate real; solo `gh` y el post-merge son dobles.
"""
import json
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import repo_base  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

FIXTURA = HERE.parents[1] / "fixtures" / "eco_falso"


def _git(repo, *args):
    return repo_base.ejecutar(repo, *args)


@integracion
class MergeFusionEcoFalsoTest(unittest.TestCase):
    """Tres candados con el runner sh: fusión limpia, rota y en conflicto."""

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="merge-fusion-plantilla-")
        base = Path(cls.tmp_plantilla.name)
        project = base / "app"
        repo_base.clonar(project)
        repo_base.escribir_config(project, "[user]\n\temail = fixture@test\n\tname = Fixture\n")
        gate = f"sh {shlex.quote(str(FIXTURA / 'correr.sh'))} ."
        config_local(project).write_text(
            f'gestion = "{base / "gestion"}"\ngate = "{gate}"\njunit = "resultados.xml"\n',
            encoding="utf-8")
        # `ejemplo_falla.prueba` queda fuera: siempre falla y el gate sería rojo
        # también en el head y en main (el candado exige verde por separado).
        shutil.copy(FIXTURA / "ejemplo_ok.prueba", project)
        (project / "fusion.prueba").write_text(
            "#!/bin/sh\n"
            "# verde en cada rama por separado; rojo si las dos marcas coexisten\n"
            "if [ -e de_pr.txt ] && [ -e de_main.txt ]; then exit 1; fi\n"
            "exit 0\n", encoding="utf-8")
        (project / "conflicto.txt").write_text("base\n", encoding="utf-8")
        repo_base.ejecutar(project, "add", ".")
        repo_base.ejecutar(project, "commit", "-qm", "base")
        bare = base / "origin.git"
        subprocess.run(["git", "init", "-q", "--bare", str(bare)],
                       check=True, capture_output=True)
        repo_base.configurar_remote(project, str(bare))
        repo_base.ejecutar(project, "push", "-q", "origin", "main")
        cls.tpl_project = project
        cls.tpl_bare = bare

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.bare = base / "origin.git"
        repo_base.clonar(self.project, origen=self.tpl_project)
        repo_base.clonar(self.bare, origen=self.tpl_bare)
        repo_base.configurar_remote(self.project, str(self.bare))
        # El .scrum.toml de la plantilla apunta a su gestion: se reescribe y
        # commitea para que el árbol quede limpio como antes.
        gate = f"sh {shlex.quote(str(FIXTURA / 'correr.sh'))} ."
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\ngate = "{gate}"\njunit = "resultados.xml"\n',
            encoding="utf-8")
        _git(self.project, "add", ".agent-relay/local.toml")
        _git(self.project, "commit", "-qm", "gestion del test")

    def _pr_atrasada(self, *, fusion_rota=False, conflicto=False):
        """PR con `de_pr.txt`; main avanza en archivos ajenos (o con solape)."""
        _git(self.project, "checkout", "-qb", "pr")
        (self.project / "de_pr.txt").write_text("pr\n", encoding="utf-8")
        if conflicto:
            (self.project / "conflicto.txt").write_text("pr\n", encoding="utf-8")
        _git(self.project, "add", "-A")
        _git(self.project, "commit", "-qm", "cambio del PR")
        head = _git(self.project, "rev-parse", "HEAD")
        _git(self.project, "push", "-q", "origin", "pr")
        _git(self.project, "checkout", "-q", "main")
        if conflicto:
            (self.project / "conflicto.txt").write_text("main\n", encoding="utf-8")
        elif fusion_rota:
            (self.project / "de_main.txt").write_text("main\n", encoding="utf-8")
        else:
            (self.project / "ajeno.txt").write_text("main\n", encoding="utf-8")
        _git(self.project, "add", "-A")
        _git(self.project, "commit", "-qm", "main avanza")
        _git(self.project, "push", "-q", "origin", "main")
        return head

    def _main_remoto(self):
        return _git(self.bare, "rev-parse", "refs/heads/main")

    def _padre_pr(self, sha):
        return _git(self.bare, "rev-parse", f"{sha}^2")

    def _dobles(self, head, merges):
        """`gh` doble: la PR está MERGED cuando su head entró a origin/main (la fila empuja F)."""
        def gh(repo, *args):
            if args[:2] == ("pr", "merge"):
                raise AssertionError("la fila empuja F; no usa gh pr merge")
            if args[:2] == ("pr", "view"):
                entro = subprocess.run(["git", "-C", str(self.bare), "merge-base", "--is-ancestor",
                                        head, "refs/heads/main"]).returncode == 0
                oid = self._main_remoto() if entro else None
                return json.dumps({"state": "MERGED" if entro else "OPEN",
                                   "mergeCommit": {"oid": oid}, "headRefOid": head,
                                   "headRefName": "pr", "headRepositoryOwner": {"login": "dueno"}})
            raise AssertionError(f"gh inesperado: {args!r}")
        return [
            patch.object(pr_watch, "_gh", side_effect=gh),
            patch.object(dw_cierre, "_exigir_aprobacion", return_value=[]),
            patch.object(dw_cierre, "_actualizar_skill_instalada", return_value=None),
        ]

    def _filas(self):
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        if not ruta.is_file():
            return []
        return [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]

    def _mergear(self, head, parches):
        import contextlib
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            return dw_cierre._merge_pr(str(self.project), 1, lambda: head,
                                       ticket="T-MF",
                                       post_merge={"root": str(self.gestion), "pm": "PM-x"})

    def _tree_de_fusion(self, head):
        """Árbol del merge head↔main, fuera del método de test (frontera T1)."""
        return _git(self.project, "merge-tree", "--write-tree", "--no-messages",
                    "refs/remotes/origin/main", head).splitlines()[0].strip()

    @lento("git real + gate sh sobre el ecosistema falso, tres fuses por test")
    def test_sin_g_fusion_limpia_mergea_y_gatea_la_fusion(self):
        """Rojo sin el fix: con `sin-gate` hoy devuelve «re-registra» al PM."""
        head = self._pr_atrasada()
        merges = []
        sha = self._mergear(head, self._dobles(head, merges))
        self.assertEqual(sha, self._main_remoto())  # entró F, el commit probado
        self.assertEqual(self._padre_pr(sha), head)  # con el head revisado como padre
        filas = [f for f in self._filas() if f.get("etapa") == "mergear"]
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["resultado"], "ok")
        self.assertEqual(filas[0]["tree"], self._tree_de_fusion(head))  # gateó la fusión
        self.assertNotEqual(filas[0]["sha"], head)
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]), ("ok", "arbol-exacto"))

    @lento("git real + gate sh sobre el ecosistema falso, tres fuses por test")
    def test_fusion_limpia_que_rompe_un_test_no_mergea_y_nombra_el_test(self):
        """El test pasa en el head y en main; falla en la fusión: sin merge."""
        head = self._pr_atrasada(fusion_rota=True)
        merges = []
        antes = self._main_remoto()
        with self.assertRaises(ValueError) as ctx:
            self._mergear(head, self._dobles(head, merges))
        self.assertEqual(self._main_remoto(), antes)  # main no se movió
        self.assertIn("tests fallidos: eco > fusion", str(ctx.exception))
        filas = [f for f in self._filas() if f.get("etapa") == "mergear"]
        self.assertEqual(filas[0]["resultado"], "rojo")
        self.assertEqual(filas[0]["fallos"], ["eco > fusion"])

    @lento("git real + gate sh sobre el ecosistema falso, tres fuses por test")
    def test_conflicto_vuelve_al_pm_sin_suite_ni_merge(self):
        """Con conflicto de texto sigue rechazando igual que hoy."""
        head = self._pr_atrasada(conflicto=True)
        merges = []
        antes = self._main_remoto()
        with self.assertRaisesRegex(ValueError, "conflictos de texto"):
            self._mergear(head, self._dobles(head, merges))
        self.assertEqual(self._main_remoto(), antes)  # main no se movió
        self.assertEqual([f for f in self._filas() if f.get("etapa") == "mergear"], [])
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]), ("error", "conflicto"))


if __name__ == "__main__":
    unittest.main()
