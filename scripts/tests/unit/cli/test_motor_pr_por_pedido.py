"""MOTOR-PR-POR-PEDIDO: una PR por pedido por defecto; la línea solo si se declara.

Ocho candados, todos unitarios (dobles para git/gh). Los dobles del motor se
reutilizan de `test_motor_registrar` para no duplicar la tramoya.
"""
import glob
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import cli.dev_worktree as dev_worktree  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.engine as motor  # noqa: E402
from unit.worktree import test_motor_registrar  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from unittest.mock import patch  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

PID = test_motor_registrar.PID
SHA = test_motor_registrar.SHA
HEAD = test_motor_registrar.HEAD
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class LanzarLineaTest(unittest.TestCase):
    """`inbox.lanzar` no abre línea por defecto; la toma del ticket si la declara."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        self.project = os.path.join(self.tmp.name, "app")
        os.makedirs(self.root)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)
        os.makedirs(self.project)
        with open(str(config_local(self.project)), "w", encoding="utf-8") as f:
            f.write(f'gestion = "{self.gestion}"\n')
        os.makedirs(os.path.join(self.gestion, "epic-X", "tickets"))
        with open(os.path.join(self.gestion, "epic-X", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS X\n\n" + CABECERA)
        self.prompt = os.path.join(self.tmp.name, "prompt.md")
        with open(self.prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev-T-1\nhaz T-1\n")
        self.addCleanup(patch.stopall)

    def _ticket(self, cuerpo):
        with open(os.path.join(self.gestion, "epic-X", "tickets", "T-1.md"),
                  "w", encoding="utf-8") as f:
            f.write("# T-1\n\n" + cuerpo)

    def _pedido(self):
        rutas = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        self.assertEqual(len(rutas), 1, rutas)
        with open(rutas[0], encoding="utf-8") as f:
            return json.load(f)

    def _sin_pm_line(self):
        return patch.object(dev_worktree, "pm_line",
                            side_effect=AssertionError("pm_line no debe llamarse"))

    def test_ticket_sin_linea_declarada_no_entra_a_linea(self):
        self._ticket("## Files\n\n- `scripts/a.py`\n")
        with self._sin_pm_line():
            inbox.lanzar(self.root, "PM-x", "T-1", self.prompt, project=self.project)
        self.assertNotIn("linea", self._pedido())

    def test_ticket_con_linea_declarada_la_usa(self):
        self._ticket("**Línea:** x\n\n## Files\n\n- `scripts/a.py`\n")
        os.makedirs(os.path.join(self.root, ".lineas"))
        with open(os.path.join(self.root, ".lineas", "x.json"), "w", encoding="utf-8") as f:
            json.dump({"linea": "x", "pm": "PM-x", "project": self.project,
                       "branch": "pm/x", "status": "open"}, f)
        with self._sin_pm_line():
            inbox.lanzar(self.root, "PM-x", "T-1", self.prompt, project=self.project)
        self.assertEqual(self._pedido()["linea"], "x")


@integracion
@lento('lanzables va al binario real (el gather no tiene doble unitario)')
class SolapeSinLineaTest(unittest.TestCase):
    """Un pedido vivo sin línea bloquea sus Files hasta cerrarse."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)
        os.makedirs(os.path.join(self.gestion, "epic-X", "tickets"))
        with open(os.path.join(self.gestion, "epic-X", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS X\n\n" + CABECERA
                    + "| T1 algo | pm/x | - | in progress 2026-11-28 | dev | rep | 2026-11-28 |\n"
                    + "| T2 algo | pm/x | - | pending 2026-11-28 | - | rep | 2026-11-28 |\n")
        for ticket in ("T1", "T2"):
            with open(os.path.join(self.gestion, "epic-X", "tickets", ticket + ".md"),
                      "w", encoding="utf-8") as f:
                f.write(f"# {ticket}\n\n## Files\n\n- `scripts/x.py`\n")
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": "ped-t1", "pm": "PM-x", "ticket": "T1",
                                "session": "ses-t1", "status": "pending"}) + "\n")
        with open(os.path.join(self.root, ".lanzar", "ped-t1.delivery"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": "ped-t1", "ticket": "T1", "status": "delivered",
                       "commit": SHA, "project": os.path.join(self.tmp.name, "app")}, f)
        self.addCleanup(patch.stopall)

    def test_solape_entre_pedidos_sin_linea_espera(self):
        with patch("wakeup.wake_loop.puede_lanzar", return_value=(True, "")):
            filas = {f["ticket"]: f for f in lanzables.lanzables(self.gestion)}
        self.assertIsNone(lanzables._linea_ticket(self.gestion, "T1"))
        self.assertIsNone(filas["T2"]["linea"])
        self.assertEqual(filas["T2"]["motivo"], "espera a T1")


class _MotorFixture:
    """La fixture de `test_motor_registrar` sin sus `test_*`: se comparte, no se duplica."""

    setUp = test_motor_registrar.MotorRegistrarTest.setUp
    _recibo = test_motor_registrar.MotorRegistrarTest._recibo
    _leer = test_motor_registrar.MotorRegistrarTest._leer
    _encargos = test_motor_registrar.MotorRegistrarTest._encargos
    _git = test_motor_registrar.MotorRegistrarTest._git
    _pr_abierta = test_motor_registrar.MotorRegistrarTest._pr_abierta
    _gh = test_motor_registrar.MotorRegistrarTest._gh
    _registrar = test_motor_registrar.MotorRegistrarTest._registrar
    _parches = test_motor_registrar.MotorRegistrarTest._parches


class MotorPedidoTest(_MotorFixture, unittest.TestCase):
    """Los dobles del motor valen también para la rama de pedido (sin línea)."""

    def _sin_linea(self):
        self.entry.pop("linea", None)
        self.entry["branch"] = f"dev/{PID}"

    def _recibo_pedido(self, **campos):
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=PID, status="delivered", commit=SHA,
                     ticket="T-1", pm="PM-test")
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)

    def test_entregado_sin_linea_se_registra_solo(self):
        self._sin_linea()
        self._recibo_pedido()
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(len(self.creadas), 1)
        self.assertEqual(self.pushes, [("push", "origin", f"dev/{PID}")])
        self.assertEqual(self.registros, [(PID, 17, HEAD, False)])
        self.assertEqual(self._leer()["pr"], 17)

    def test_atrasada_limpia_no_se_reubica(self):
        self._sin_linea()
        self._recibo_pedido()  # `origin/main` ya está en "c"*40: main avanzó
        vistos = []
        real_git = self._git  # la regla T1 prohíbe llamar a `_git` desde el test

        def con_bitacora(repo, *args):
            vistos.append(args)
            return real_git(repo, *args)

        with self._parches(), patch.object(abrir_pr, "git", side_effect=con_bitacora):
            self.assertTrue(motor.avanzar(self.root))
        self.assertNotIn("excepcion", self._leer())
        self.assertFalse(any("rebase" in a or "--force" in a for a in vistos), vistos)
        self.assertEqual(self.registros, [(PID, 17, HEAD, False)])

    def test_conflicto_es_un_encargo_que_nombra_reubicar(self):
        self._sin_linea()
        self._recibo_pedido()

        def conflicto(root, pedido, pr, sha, **kw):
            raise ValueError(f"registrar-pr no registra el PR #{pr}: atrasado con conflicto "
                             "en (scripts/x.py)")

        with patch.object(abrir_pr, "git", side_effect=self._git), \
                patch.object(test_motor_registrar.pr_watch, "_gh", side_effect=self._gh), \
                patch.object(registro, "register_pr", side_effect=conflicto):
            motor.avanzar(self.root)
        excepcion = self._leer()["excepcion"]
        self.assertIn("reubicar", excepcion["motivo"])
        avisos = [m.text for m in self._encargos()]
        self.assertTrue(any("reubicar" in a and "T-1" in a for a in avisos), avisos)

    def test_linea_abierta_de_antes_sigue_igual(self):
        self._recibo(linea_integrada=HEAD)
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(self.registros, [(PID, 17, HEAD, True)])
        self.assertEqual(self.pushes, [("push", "origin", "pm/n")])


class DoctrinaTest(unittest.TestCase):
    def test_doctrina_sin_obligatoria(self):
        ruta = Path(__file__).resolve().parents[4] / "references" / "file-mode.md"
        texto = ruta.read_text(encoding="utf-8")
        titulo = next(l for l in texto.splitlines() if l.startswith("## Línea"))
        self.assertNotIn("(obligatoria)", titulo)


if __name__ == "__main__":
    unittest.main()
