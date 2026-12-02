"""CANDADO 1 (ORG-ESTABLE): ninguna operación del flujo ensucia el checkout.

Una clase, un repo git temporal con `.agent-relay/` commiteado y una línea que
cambia entre pasadas. Barrido, `relay generar` y `relay registrar` corren sobre
ese repo; al final `git status --porcelain --untracked-files=no` debe estar
vacío. Cualquier escritor futuro a un archivo versionado rompe este test.

Integración: usa git real. Los pasos del barrido que escriben en la gestión o
lanzan procesos se doblan; la escritura en el checkout NO se dobla.
"""
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

_TESTS = Path(__file__).resolve().parents[2]
_SCRIPTS = _TESTS.parent

import tests  # noqa: F401,E402 -- aísla la gestión de la máquina en la suite
from tests.integracion import integracion  # noqa: E402
from tests.worktree_fixture import lento  # noqa: E402
import sweep.sweep as barrido  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args], check=True,
                          capture_output=True, text=True).stdout.strip()


@integracion
@lento('git real: repo temporal con .agent-relay/ commiteado y status de git por pasada')
class CheckoutSinCambiosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.repo = self.base / "repo"
        self.gestion = self.base / "gestion"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (self.gestion / "inbox" / ".lineas").mkdir(parents=True)
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\n', encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            'gate = "gate de prueba"\nskill_min = "0.10.0"\n'
            '[roles.po]\nharness = "codex"\n'
            '[roles.tecnica]\nharness = "claude"\n', encoding="utf-8")
        relay.generar(self.repo)
        _git(self.repo, "init", "-q")
        _git(self.repo, "config", "user.email", "dev@example.invalid")
        _git(self.repo, "config", "user.name", "dev")
        _git(self.repo, "add", ".agent-relay/local.toml", ".agent-relay")
        _git(self.repo, "commit", "-qm", "base")
        self.assertEqual(self.estado(), "")

    def tearDown(self):
        self.tmp.cleanup()

    def estado(self):
        return _git(self.repo, "status", "--porcelain", "--untracked-files=no")

    def linea(self, nombre, pm):
        (self.gestion / "inbox" / ".lineas" / f"{nombre}.json").write_text(
            json.dumps({"linea": nombre, "pm": pm}), encoding="utf-8")

    def test_ninguna_operacion_del_flujo_ensucia_el_checkout(self):
        # Cambia la línea de la gestión: antes del fix el barrido reescribía ORG.md.
        self.linea("ejecutable", "PM-ejecutable")
        with (mock.patch.object(barrido, "_sincronizar_skill", return_value=[]),
              mock.patch.object(barrido, "verificar_harnesses", return_value=[]),
              mock.patch.object(barrido.motor, "despertar", return_value=None),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido, "_commitear_pendiente", return_value=[]),
              mock.patch.object(barrido, "check_y_archivar", return_value=[]),
              mock.patch.object(barrido.wake_nucleo, "repo_arg",
                                side_effect=lambda ruta: ruta)):
            barrido.barrer(str(self.repo))
        self.assertEqual(self.estado(), "")

        # `relay generar` sin cambio de config no reescribe nada.
        self.linea("urgencias", "PM-urgencias")
        self.assertEqual(relay.generar(self.repo), [])
        self.assertEqual(self.estado(), "")

        # `relay registrar` sobre el mismo checkout tampoco.
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = relay.main(["registrar", "--rol", "po", str(self.repo)])
        self.assertEqual(rc, 0)
        self.assertIn("registrado con hash", salida.getvalue())
        self.assertEqual(self.estado(), "")


if __name__ == "__main__":
    unittest.main()
