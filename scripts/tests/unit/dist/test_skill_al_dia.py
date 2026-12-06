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
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import close as dw_cierre  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from dist import install  # noqa: E402
from core import installation  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
import wakeup.sessions as pm_sessions  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: aprobar decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: aprobar decide en el binario real


@integracion  # RUST-61: aprobar (request.approve) decide en el binario real
@lento("firma de la PR en el binario relay")
class SkillAlDiaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        gestion = str(base / "gestion")
        os.makedirs(gestion)
        config_local(self.project).write_text(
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

    def _parches_skill(self, enviar):
        return (patch.object(dw_cierre, "git", side_effect=self._git),
                patch.object(installation, "skill_dir", return_value=Path(self.skill)),
                patch.object(inbox, "send", side_effect=enviar),
                patch.object(skill_al_dia, "sincronizar", side_effect=self._sincronizar))

    def _mergea_al_dia(self):
        """_merge_pr por el camino al-día, con la skill real y el resto falso."""
        from worktree.approvals import aprobar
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
                patch.object(dw_cierre, "_traer_revision", return_value=None), \
                patch.object(dw_cierre, "gate", side_effect=lambda proyecto, commit, **k: commit), \
                patch.object(dw_cierre, "_candados_borrados", return_value=None), \
                patch.object(dw_cierre, "_exigir_frontera", return_value=None), \
                patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                             return_value={"state": "OPEN", "headRefOid": self.head}), \
                patch.object(dw_cierre.fila_merge, "candado", return_value=contextlib.nullcontext()), \
                patch.object(dw_cierre.fila_merge, "traer_main", return_value=self.nuevo), \
                patch.object(dw_cierre.fila_merge, "fusion", return_value=self.nuevo), \
                patch.object(dw_cierre.fila_merge, "empujar"), \
                patch.object(dw_cierre.fila_merge, "confirmar"):
            sha = dw_cierre._merge_pr(self.project, 1, lambda: self.head, ticket="T-1",
                                      post_merge={"root": root, "pm": "PM-x"})
        return sha, avisos

    def _filas_total(self):
        import core.config as gestion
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
                         ("ok", "arbol-exacto"))

    def test_merge_pr_con_skill_caida_igual_mergea(self):
        self.sync_error = ValueError("git fetch: not a git repository")
        sha, avisos = self._mergea_al_dia()
        self.assertEqual(sha, self.nuevo)  # el merge no se rompe
        self.assertEqual([(to, sender) for to, sender, _ in avisos], [("PO", "relay")])
        self.assertTrue(all("[bloqueo]" in text for _, _, text in avisos))


class AvisoSoloMDTest(unittest.TestCase):
    """SKILL-AVISO-SOLO-MD: sin .md no hay aviso; con .md solo a roles con sesión.

    Todo con dobles: `git` responde shas y el diff, `enviar` guarda los avisos,
    `inbox.mailboxes` y `pm_sessions.registry` se parchean con datos fijos. Sin
    procesos, sin red y sin archivos de estado nuevos (un aviso por sha lo
    garantiza SKILL-SIGUE-MAIN).
    """

    VIEJO = "a" * 40
    NUEVO = "f" * 40

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.raiz = self.temp.name
        self.envios = []

    def tearDown(self):
        self.temp.cleanup()

    def _enviar(self, raiz, to, texto):
        self.envios.append((to, texto))
        return "M-1"

    def doble_git(self, diff):
        """Doble de git con un avance limpio y el diff dado (sin red)."""
        llamadas = []
        estado = {"head": self.VIEJO}

        def git(skill, *args):
            a = list(args)
            llamadas.append(tuple(a))
            if a == ["rev-parse", "--git-dir"]:
                return ".git"
            if a == ["rev-parse", skill_al_dia.REMOTO]:
                return self.NUEVO
            if a == ["rev-parse", "HEAD"]:
                return estado["head"]
            if a == ["rev-parse", "--abbrev-ref", "HEAD"]:
                return "main"
            if a == ["status", "--porcelain"]:
                return ""
            if a[:2] == ["rev-list", "--count"]:
                return "1" if a[2] == self.VIEJO + ".." + self.NUEVO else "0"
            if a[:2] == ["merge", "--ff-only"]:
                estado["head"] = self.NUEVO
                return "ok"
            if a[:2] == ["diff", "--name-only"]:
                return diff
            raise AssertionError("git inesperado: %r" % (a,))

        git.llamadas = llamadas
        return git

    @staticmethod
    def _sin_red(git):
        for llamada in git.llamadas:
            for prohibido in ("fetch", "pull", "clone", "ls-remote"):
                assert prohibido not in llamada, llamada

    # -- candado 1: sin .md cambiados, cero avisos ----------------------------

    def test_avance_sin_md_cambiados_no_envia_nada(self):
        git = self.doble_git("dream.py\nreference.txt\n")
        self.assertIsNone(skill_al_dia.verificar(
            git=git, skill="/skill-instalada", enviar=self._enviar,
            buzones=lambda raiz: ["PO", "PM-x", "dev-QTEST-6", "check", "barrido"],
            raiz_buzon=self.raiz, en_binario=False))
        self.assertEqual(self.envios, [])
        self._sin_red(git)

    def test_texto_actualizada_no_tiene_rama_sin_cambios(self):
        sha = self.NUEVO
        self.assertEqual(skill_al_dia.texto_actualizada(sha, []), "")
        self.assertEqual(skill_al_dia.texto_actualizada(sha, ["SKILL.md"]),
                         "[aviso] skill actualizada a %s: relee SKILL.md" % sha)
        self.assertEqual(
            skill_al_dia.texto_actualizada(sha, ["SKILL.md", "references/inbox.md"]),
            "[aviso] skill actualizada a %s: relee SKILL.md y references/inbox.md" % sha)
        self.assertNotIn("sin cambios en .md",
                         skill_al_dia.texto_actualizada(sha, []) +
                         skill_al_dia.texto_actualizada(sha, ["SKILL.md"]))

    # -- candado 2: con .md, solo roles con sesión registrada ------------------

    def test_buzones_por_defecto_solo_roles_con_sesion(self):
        todos = ["PO", "PM-x", "PM-y", "claude", "codex", "check", "barrido",
                 "dev-QTEST-6", "dev-PID-ZOMBIE"]
        registro = {"PO": {"id": "ses_po"}, "PM-x": {"id": "ses_x"},
                    "claude": {"id": "ses_claude"}}
        # WAKE-AGRUPADO: este candado mira SOLO el filtro de roles; el filtro
        # de actividad se neutraliza aquí y se cubre en test_wake_agrupado.
        with patch.object(inbox, "mailboxes", return_value=todos), \
                patch.object(pm_sessions, "registry", return_value=registro), \
                patch.object(skill_al_dia, "_con_actividad", return_value=True):
            self.assertEqual(skill_al_dia._buzones(self.raiz), ["PO", "PM-x"])

    def test_sin_sesiones_registradas_no_hay_destinos(self):
        todos = ["PO", "PM-x", "check", "codex", "dev-QTEST-6"]
        with patch.object(inbox, "mailboxes", return_value=todos), \
                patch.object(pm_sessions, "registry", return_value={}):
            self.assertEqual(skill_al_dia._buzones(self.raiz), [])

    def test_avance_con_md_solo_avisa_a_roles_registrados(self):
        git = self.doble_git("SKILL.md\nreferences/inbox.md\ndream.py\n")
        todos = ["PO", "PM-x", "PM-y", "claude", "codex", "check", "barrido",
                 "dev-QTEST-6"]
        registro = {"PO": {"id": "ses_po"}, "PM-x": {"id": "ses_x"},
                    "claude": {"id": "ses_claude"}}
        with patch.object(inbox, "mailboxes", return_value=todos), \
                patch.object(pm_sessions, "registry", return_value=registro), \
                patch.object(skill_al_dia, "_con_actividad", return_value=True):
            self.assertIsNone(skill_al_dia.verificar(
                git=git, skill="/skill-instalada", enviar=self._enviar,
                raiz_buzon=self.raiz, en_binario=False))
        self.assertEqual([to for to, _ in self.envios], ["PO", "PM-x"])
        for to, texto in self.envios:
            self.assertIn("skill actualizada a %s: relee SKILL.md y " % self.NUEVO,
                          texto)
            self.assertIn("references/inbox.md", texto)
            self.assertNotIn("dream.py", texto)
        self._sin_red(git)


class ReconciliarFondoSkillTest(unittest.TestCase):
    """FONDO-PLIST-AL-DIA: el reconciliador es una costura y nunca va en suite."""

    def test_sincronizar_pasa_la_costura_al_verificar(self):
        reconciliar = lambda argv: None
        with patch.object(skill_al_dia, "verificar", return_value=None) as verificar:
            self.assertIsNone(skill_al_dia.sincronizar(
                git=lambda skill, *args: "", skill="/skill-instalada",
                en_binario=False, reconciliar=reconciliar))
        self.assertIs(verificar.call_args.kwargs["reconciliar"], reconciliar)

    def test_reconciliador_por_defecto_no_lanza_proceso_en_suite(self):
        # Bajo unittest, `gestion.en_suite()` corta antes de tocar Popen.
        with patch.object(skill_al_dia.subprocess, "Popen",
                          side_effect=AssertionError("proceso suelto")):
            self.assertIsNone(skill_al_dia._reconciliar(
                ["python", "core/projects.py", "reconciliar"]))


if __name__ == "__main__":
    unittest.main()


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
