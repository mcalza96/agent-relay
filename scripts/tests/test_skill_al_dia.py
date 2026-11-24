"""Candados SKILL-AL-DIA: `mergear` actualiza la skill por el punto único.

Tras mergear, `dw/cierre.py:_actualizar_skill_instalada` delega en
`skill_al_dia.sincronizar()` (fetch + `verificar()`): el mismo camino que el
barrido (SKILL-SIGUE-MAIN). El rechazo y el aviso al PO los manda `verificar()`,
una sola vez por sha; `mergear` no agrega su propio `pull` ni su aviso
duplicado. Todo con dobles, sin procesos reales (protocolo-tests M-49):
`skill_al_dia.sincronizar`, `dw_cierre.git`, `install.skill_dir`, `inbox.send`,
`pr_watch._gh`, `dw_cierre._ancestor`, `dw_cierre._traer_revision` y
`dw_cierre._candados_borrados` son falsos; reales son
`dw_cierre._actualizar_skill_instalada`, `dw_cierre._merge_pr` y el registro en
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
import skill_al_dia  # noqa: E402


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
        self.skill_head = "9" * 40  # head de la skill tras sincronizar
        self.syncs = []
        self.sync_error = None

    def tearDown(self):
        self.temp.cleanup()

    # -- dobles -----------------------------------------------------------

    def _git(self, repo, *args):
        a = list(args)
        if repo == self.skill:
            if a == ["rev-parse", "HEAD"]:
                return self.skill_head
            raise AssertionError(f"git inesperado en la skill: {a!r}")
        if a == ["fetch", "origin", "main"]:
            return ""
        if a == ["rev-parse", "refs/remotes/origin/main"]:
            return self.nuevo
        raise AssertionError(f"git inesperado en el candado: {repo!r} {a!r}")

    def _sincronizar(self, raiz_buzon=None, **kw):
        """Doble del punto único: avisa al PO si no puede, como `verificar()`."""
        self.syncs.append(raiz_buzon)
        if self.sync_error is not None:
            texto = "[bloqueo] skill atrasada y no se puede avanzar"
            inbox.send(raiz_buzon, "PO", "relay", texto)
            return texto
        return None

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
                patch.object(inbox, "send", side_effect=enviar),
                patch.object(skill_al_dia, "sincronizar", side_effect=self._sincronizar))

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

        git, skill_dir, send, sync = self._parches_skill(_send)
        with git, skill_dir, send, sync, \
                patch.object(dw_cierre, "_ancestor", return_value=True), \
                patch.object(dw_cierre, "_traer_revision", return_value=None), \
                patch.object(dw_cierre, "_candados_borrados", return_value=None), \
                patch.object(pr_watch, "_gh", side_effect=self._gh):
            sha = dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-1",
                                      post_merge={"root": root, "pm": "PM-x"})
        return sha, avisos

    def _filas_total(self):
        import gestion
        gem = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(line) for line in gem.read_text(encoding="utf-8").splitlines()
                if json.loads(line).get("etapa") == "mergear-total"]

    # -- directo: _actualizar_skill_instalada -------------------------------

    def test_sincroniza_ok_deja_skill_al_dia_sin_bloqueo(self):
        avisos = []
        git, skill_dir, send, sync = self._parches_skill(
            lambda root, to, sender, text: avisos.append((to, sender, text)) or "M-1")
        with git, skill_dir, send, sync:
            head = dw_cierre._actualizar_skill_instalada("r", "PM-x", ticket="T-1", pr=1)
        self.assertEqual(head, self.skill_head)
        self.assertEqual(self.syncs, ["r"])
        self.assertEqual(avisos, [])

    def test_sincroniza_falla_no_rompe_y_no_duplica_aviso(self):
        self.sync_error = ValueError("git fetch: non-fast-forward")
        avisos = []
        git, skill_dir, send, sync = self._parches_skill(
            lambda root, to, sender, text: avisos.append((to, sender, text)) or "M-1")
        with git, skill_dir, send, sync:
            head = dw_cierre._actualizar_skill_instalada("r", "PM-x", ticket="T-1", pr=1)
        self.assertIsNone(head)
        self.assertEqual(self.syncs, ["r"])
        self.assertEqual([(to, sender) for to, sender, _ in avisos], [("PO", "relay")])
        self.assertTrue(all("[bloqueo]" in text for _, _, text in avisos))

    def test_falla_sin_pm_sigue_avisando_solo_el_punto_unico(self):
        self.sync_error = ValueError("git fetch: diverged")
        avisos = []
        git, skill_dir, send, sync = self._parches_skill(
            lambda root, to, sender, text: avisos.append((to, sender, text)) or "M-1")
        with git, skill_dir, send, sync:
            head = dw_cierre._actualizar_skill_instalada("r", None, ticket="T-1", pr=7)
        self.assertIsNone(head)
        self.assertEqual([(to, sender) for to, sender, _ in avisos], [("PO", "relay")])

    # -- cableado: _merge_pr ------------------------------------------------

    def test_merge_pr_actualiza_skill_tras_mergear(self):
        sha, avisos = self._mergea_al_dia()
        self.assertEqual(sha, self.nuevo)
        self.assertEqual(self.syncs, [str(Path(self.gestion) / "inbox")])
        self.assertEqual(avisos, [])
        totales = self._filas_total()
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]),
                         ("ok", "al-dia"))

    def test_merge_pr_con_skill_caida_igual_mergea(self):
        self.sync_error = ValueError("git fetch: not a git repository")
        sha, avisos = self._mergea_al_dia()
        self.assertEqual(sha, self.nuevo)  # el merge no se rompe
        self.assertEqual([(to, sender) for to, sender, _ in avisos], [("PO", "relay")])
        self.assertTrue(all("[bloqueo]" in text for _, _, text in avisos))


if __name__ == "__main__":
    unittest.main()
