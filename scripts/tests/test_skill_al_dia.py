"""Candados SKILL-AL-DIA: el paso post-merge de mergear actualiza la skill instalada.

Tras mergear, `mergear` hace `git pull --ff-only` en la skill instalada (clon de
este repo; PO M-91: estaba 59 commits atrás y bloquea todo lanzar), junto a
`_lanzar_main_post_merge`, de modo que su head queda en origin/main. Si el pull
falla (no es clon, diverge) avisa con [bloqueo] y no rompe el merge. Todo con
dobles, sin procesos reales (protocolo-tests M-49): `dw_cierre.git`,
`install.skill_dir`, `inbox.send`, `pr_watch._gh`, `dw_cierre._ancestor`,
`dw_cierre._traer_revision`, `dw_cierre._candados_borrados` y `dw_cierre._lanzar_main_post_merge` son falsos;
reales son `dw_cierre._actualizar_skill_instalada`, `dw_cierre._merge_pr` y el registro en
gates.jsonl (archivos).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from dw import cierre as dw_cierre  # noqa: E402
import inbox  # noqa: E402
import install  # noqa: E402
import pr_watch  # noqa: E402


class SkillAlDiaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        gestion = str(base / "gestion")
        os.makedirs(gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\nmerge_autoriza = ["po"]\n' % gestion)
        self.gestion = gestion
        self.skill = str(base / "skill-instalada")
        self.head = "a" * 40  # head del PR, al día con origin/main
        self.nuevo = "f" * 40  # merge commit que nace en origin
        self.skill_head = "9" * 40  # head de la skill tras el pull
        self.pulls = []
        self.pull_error = None

    def tearDown(self):
        self.temp.cleanup()

    # -- dobles -----------------------------------------------------------

    def _git(self, repo, *args):
        a = list(args)
        if repo == self.skill:
            if a == ["pull", "--ff-only"]:
                self.pulls.append(a)
                if self.pull_error is not None:
                    raise self.pull_error
                return ""
            if a == ["rev-parse", "HEAD"]:
                return self.skill_head
            raise AssertionError(f"git inesperado en la skill: {a!r}")
        if a == ["fetch", "origin", "main"]:
            return ""
        if a == ["rev-parse", "refs/remotes/origin/main"]:
            return self.nuevo
        raise AssertionError(f"git inesperado en el candado: {repo!r} {a!r}")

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

    def _parches_skill(self, enviar):
        return (patch.object(dw_cierre, "git", side_effect=self._git),
                patch.object(install, "skill_dir", return_value=Path(self.skill)),
                patch.object(inbox, "send", side_effect=enviar))

    def _mergea_al_dia(self):
        """_merge_pr por el camino al-día, con la skill real y el resto falso."""
        self.merges = []
        from dw.aprobaciones import aprobar
        root = str(Path(self.gestion) / "inbox")
        Path(root, ".lanzar").mkdir(parents=True, exist_ok=True)
        Path(root, ".lanzar", "log").write_text(json.dumps({"project": self.project}) + "\n")
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            aprobar(root, 1, self.head)
        avisos = []

        def _send(root, to, sender, text):
            avisos.append((to, sender, text))
            return "M-1"

        git, skill_dir, send = self._parches_skill(_send)
        with git, skill_dir, send, \
                patch.object(dw_cierre, "_ancestor", return_value=True), \
                patch.object(dw_cierre, "_traer_revision", return_value=None), \
                patch.object(dw_cierre, "_candados_borrados", return_value=None), \
                patch.object(pr_watch, "_gh", side_effect=self._gh), \
                patch.object(dw_cierre, "_lanzar_main_post_merge") as lanzar:
            sha = dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-1",
                post_merge={"root": root, "pm": "PM-x"})
        return sha, lanzar, avisos

    def _filas_total(self):
        import gestion
        gem = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(line) for line in gem.read_text(encoding="utf-8").splitlines()
                if json.loads(line).get("etapa") == "mergear-total"]

    # -- directo: _actualizar_skill_instalada -------------------------------

    def test_pull_ok_deja_skill_al_dia_sin_bloqueo(self):
        avisos = []
        git, skill_dir, send = self._parches_skill(
            lambda root, to, sender, text: avisos.append((to, text)))
        with git, skill_dir, send:
            head = dw_cierre._actualizar_skill_instalada("r", "PM-x", ticket="T-1", pr=1)
        self.assertEqual(head, self.skill_head)
        self.assertEqual(self.pulls, [["pull", "--ff-only"]])
        self.assertEqual(avisos, [])

    def test_pull_falla_si_no_es_clon_avisa_bloqueo(self):
        self.pull_error = ValueError("git pull --ff-only: not a git repository")
        avisos = []
        git, skill_dir, send = self._parches_skill(
            lambda root, to, sender, text: avisos.append((to, sender, text)) or "M-1")
        with git, skill_dir, send:
            head = dw_cierre._actualizar_skill_instalada("r", "PM-x", ticket="T-1", pr=1)
        self.assertIsNone(head)
        self.assertEqual([to for to, _, _ in avisos], ["PO", "PM-x"])
        for _, sender, text in avisos:
            self.assertEqual(sender, "mergear")
            self.assertIn("[bloqueo]", text)

    def test_pull_diverge_avisa_bloqueo(self):
        self.pull_error = ValueError("git pull --ff-only: non-fast-forward")
        avisos = []
        git, skill_dir, send = self._parches_skill(
            lambda root, to, sender, text: avisos.append((to, text)) or "M-1")
        with git, skill_dir, send:
            head = dw_cierre._actualizar_skill_instalada("r", "PM-x", ticket="T-1", pr=1)
        self.assertIsNone(head)
        self.assertEqual([to for to, _ in avisos], ["PO", "PM-x"])
        self.assertTrue(all("[bloqueo]" in text for _, text in avisos))

    def test_pull_falla_sin_pm_avisa_solo_al_po(self):
        self.pull_error = ValueError("git pull --ff-only: diverged")
        avisos = []
        git, skill_dir, send = self._parches_skill(
            lambda root, to, sender, text: avisos.append(to) or "M-1")
        with git, skill_dir, send:
            head = dw_cierre._actualizar_skill_instalada("r", None, ticket="T-1", pr=7)
        self.assertIsNone(head)
        self.assertEqual(avisos, ["PO"])

    # -- cableado: _merge_pr ------------------------------------------------

    def test_merge_pr_actualiza_skill_tras_mergear(self):
        sha, lanzar, avisos = self._mergea_al_dia()
        self.assertEqual(sha, self.nuevo)
        lanzar.assert_called_once()
        self.assertEqual(self.pulls, [["pull", "--ff-only"]])
        self.assertEqual(avisos, [])
        totales = self._filas_total()
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]),
                         ("ok", "al-dia"))

    def test_merge_pr_con_skill_caida_igual_mergea(self):
        self.pull_error = ValueError("git pull --ff-only: not a git repository")
        sha, lanzar, avisos = self._mergea_al_dia()
        self.assertEqual(sha, self.nuevo)  # el merge no se rompe
        lanzar.assert_called_once()
        self.assertEqual([to for to, _, _ in avisos], ["PO", "PM-x"])
        self.assertTrue(all("[bloqueo]" in text for _, _, text in avisos))


if __name__ == "__main__":
    unittest.main()
