"""LANZAR-SIN-GUARD (dueño 2026-11-24, candado mínimo separado de GUARD-CODEX).

El lanzador rechaza lanzar devs en un harness sin la capacidad GUARD, antes
de crear el worktree; con GUARD declarado (opencode, ficticio con GUARD) el
lanzamiento sigue igual. Sin variable ni opción para saltarlo.
"""
import glob
import inspect
import json
import os
import sys
import unittest
from unittest import mock

from integracion import salta_en_rapido

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
from integration.launcher import test_lanzar  # noqa: E402
from worktree_fixture import lento  # noqa: E402

# El puerto es el mismo módulo que usa el núcleo (`lanzar.puerto`): no se
# importa directo porque el path de los adapters lo sombrearía (circular).
puerto = lanzar.puerto


def _cargar_ficticio_sin_guard(real_cargar):
    """El adapter ficticio con GUARD pendiente (lo que declara codex/claude hoy)."""
    def cargar(dir_adapters, nombre):
        mod = real_cargar(dir_adapters, nombre)
        if nombre == "ficticio":
            matriz = dict(mod.MATRIZ)
            matriz[puerto.GUARD] = {"estado": "pendiente", "ticket": "GUARD-CODEX"}
            mod.MATRIZ = matriz
        return mod
    return cargar


@salta_en_rapido
@lento('lanzamiento con/sin GUARD sobre el worktree real del fixture de LanzarTest')
class LanzarSinGuardTest(unittest.TestCase):
    setUp, tearDown = test_lanzar.LanzarTest.setUp, test_lanzar.LanzarTest.tearDown
    enqueue, _prompt = test_lanzar.LanzarTest.enqueue, test_lanzar.LanzarTest._prompt
    _runner_once = test_lanzar.LanzarTest._runner_once

    def _sin_guard(self):
        return mock.patch.object(lanzar.puerto, "cargar",
                                 side_effect=_cargar_ficticio_sin_guard(puerto.cargar))

    def test_falso_sin_guard_se_rechaza_antes_del_worktree(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt(), harness="ficticio")
        runner = mock.Mock(return_value=("", "", 0))
        with self._sin_guard():
            self.assertIsNone(lanzar.try_launch_one(self.root, runner=runner, db_path=self.db))
        runner.assert_not_called()
        (ruta,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertEqual(pedido["status"], "blocked")
        self.assertIn("guard", pedido["error"])
        self.assertIn("GUARD-CODEX", pedido["error"])
        self.assertNotIn("directory", pedido)  # prepare no corrió: sin worktree
        self.assertEqual(glob.glob(os.path.join(self.root, ".lanzar", "*.claim")), [])
        self.assertEqual(inbox.launch_records(self.root), [])
        avisos = [m.text for m in inbox.messages(self.root, "PM-calidad")]
        self.assertTrue(any("GUARD-CODEX" in a for a in avisos), avisos)

    def test_falso_con_guard_sigue_lanzando(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt(), harness="ficticio")
        lanzar.try_launch_one(self.root, db_path=self.db)
        (claim,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json.claim"))
        with open(claim, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertIn("directory", pedido)
        self.assertTrue(os.path.isdir(pedido["directory"]))

    def test_opencode_sigue_igual(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        sid = lanzar.try_launch_one(self.root, runner=self._runner_once("ses_guard_ok"),
                                    db_path=self.db)
        self.assertEqual(sid, "ses_guard_ok")

    def test_codex_sin_guard_tambien_se_rechaza(self):
        # DEV-CLAUDE-GUARD: claude ya lleva el guard por --settings; codex sigue sin él.
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt(), harness="codex")
        runner = mock.Mock(return_value=("", "", 0))
        self.assertIsNone(lanzar.try_launch_one(self.root, runner=runner, db_path=self.db))
        runner.assert_not_called()
        (ruta,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertEqual(pedido["status"], "blocked")
        self.assertIn("GUARD-CODEX", pedido["error"])
        self.assertNotIn("directory", pedido)

    def test_sin_variable_ni_opcion_para_saltar_el_rechazo(self):
        fuente = inspect.getsource(lanzar._rechazo_sin_guard)
        for pista in ("environ", "getenv", "SIN_GUARD", "LANZAR_"):
            self.assertNotIn(pista, fuente)
        raiz = inspect.getsource(lanzar.main)
        for pista in ("--sin-guard", "--no-guard", "--guard"):
            self.assertNotIn(pista, raiz)


if __name__ == "__main__":
    unittest.main()
