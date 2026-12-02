"""LANZAR-PROYECTO-NO-SKILL: ningún pedido queda atado a la skill ni a un snapshot.

Ocho casos deterministas con repos git temporales y dobles de entorno. Sin
procesos de fondo. Bajo suite `proyectos.base()` no lee el registro real:
`AGENT_RELAY_DIR` y `SCRUM_SKILL` se fijan a temporales en `setUp`.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)
import messaging.mailbox as inbox  # noqa: E402
from dist import install  # noqa: E402
import core.projects as proyectos  # noqa: E402
from core import paths as core_paths  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TEXTO = "skill instalada"


@integracion
@lento("git init y rev-parse reales en repos temporales de la skill y la aplicación")
class LanzarProyectoNoSkillTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        self.root.mkdir(parents=True)
        self.skill = base / "skill-checkout"
        self.app = base / "app-checkout"
        self._git_repo(self.skill)
        self._git_repo(self.app)
        self.agent_dir = base / "agent-relay"
        self.agent_dir.mkdir()
        entorno = mock.patch.dict(os.environ, {
            "SCRUM_SKILL": str(self.skill),
            "AGENT_RELAY_DIR": str(self.agent_dir),
        })
        entorno.start()
        self.addCleanup(entorno.stop)
        cwd = os.getcwd()
        self.addCleanup(os.chdir, cwd)
        self.prompt = base / "prompt.md"
        self.prompt.write_text("TO: dev T\n", encoding="utf-8")

    def _git_repo(self, ruta: Path) -> None:
        ruta.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "init", "-q", "-b", "main", str(ruta)],
                       check=True, capture_output=True)
        config_local(ruta).write_text(
            f'gestion = "{self.gestion}"\n', encoding="utf-8")

    def _encolados(self) -> list:
        return sorted((self.root / ".lanzar").glob("*.json"))

    def _rechaza(self, msg: str, origen: str | None = None) -> None:
        self.assertIn(TEXTO, msg)
        self.assertIn("--repo", msg)
        if origen:
            self.assertIn(origen, msg)

    # --- casos ----------------------------------------------------------

    def test_1_cwd_en_skill_sin_repo_rechaza_y_no_encola(self):
        os.chdir(self.skill)
        with self.assertRaises(ValueError) as ctx:
            inbox.lanzar(str(self.root), "PM-x", "T1", str(self.prompt))
        self._rechaza(str(ctx.exception), "cwd")
        self.assertEqual(self._encolados(), [])

    def test_2_repo_explicito_la_skill_rechaza(self):
        with self.assertRaises(ValueError) as ctx:
            inbox.lanzar(str(self.root), "PM-x", "T2", str(self.prompt),
                         project=str(self.skill))
        self._rechaza(str(ctx.exception), "--repo")
        self.assertEqual(self._encolados(), [])

    def test_3_symlink_a_la_skill_rechaza(self):
        enlace = Path(self.tmp.name) / "skill-link"
        enlace.symlink_to(self.skill, target_is_directory=True)
        with self.assertRaises(ValueError) as ctx:
            inbox.lanzar(str(self.root), "PM-x", "T3", str(self.prompt),
                         project=str(enlace))
        self._rechaza(str(ctx.exception), "--repo")
        self.assertEqual(self._encolados(), [])

    def test_4_snapshot_del_gate_rechaza(self):
        snapshot = self.agent_dir / "skill" / "abc123def456"
        snapshot.mkdir(parents=True)
        with self.assertRaises(ValueError) as ctx:
            inbox.lanzar(str(self.root), "PM-x", "T4", str(self.prompt),
                         project=str(snapshot))
        self._rechaza(str(ctx.exception), "--repo")
        self.assertEqual(self._encolados(), [])

    def test_5_checkout_de_la_aplicacion_encola(self):
        pid = inbox.lanzar(str(self.root), "PM-x", "T5", str(self.prompt),
                           project=str(self.app))
        encolados = self._encolados()
        self.assertEqual(len(encolados), 1)
        datos = json.loads((self.root / ".lanzar" / f"{pid}.json").read_text(
            encoding="utf-8"))
        self.assertEqual(datos["project"], os.path.realpath(str(self.app)))

    def test_6_binding_rechaza_skill_y_acepta_aplicacion(self):
        with self.assertRaises(ValueError) as ctx:
            nucleo._binding(str(self.root), str(self.skill))
        self._rechaza(str(ctx.exception))
        self.assertEqual(
            nucleo._binding(str(self.root), str(self.app)),
            os.path.realpath(str(self.app)))

    def test_7_skill_dir_delega_en_core_con_y_sin_SCRUM_SKILL(self):
        self.assertEqual(str(install.skill_dir()), str(core_paths.skill_dir()))
        with mock.patch.dict(os.environ, {"SCRUM_SKILL": str(self.app)}):
            self.assertEqual(str(install.skill_dir()), str(core_paths.skill_dir()))
            self.assertEqual(str(install.skill_dir()), str(self.app))
        with mock.patch.dict(os.environ, {}, clear=True):
            self.assertEqual(str(install.skill_dir()), str(core_paths.skill_dir()))

    def test_8_ruta_inexistente_no_es_copia_de_skill(self):
        self.assertIs(proyectos.es_copia_de_skill("/no/existe"), False)
