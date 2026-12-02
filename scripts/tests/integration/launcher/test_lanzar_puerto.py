"""LANZAR-PUERTO (dueño, 2026-11-21): el lanzador lanza devs en otro harness por su puerto.

Sin llamar a codex de verdad: un runner falso recibe el argv y devuelve el
stream. Fija que `harness: "codex"` arma `codex exec` en el worktree del pedido
con el modelo de `.scrum.toml`, que el id de sesión sale del stream de codex, y
que un harness sin puerto que sepa lanzar sigue bloqueado.
"""
import glob
import json
import os
import sys
import unittest
from unittest import mock

from integracion import salta_en_rapido

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.config as gestion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from integration.launcher import test_lanzar  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

THREAD = "01a1fe38-bfbc-7e10-86a5-5d1b385346a3"
STREAM = (json.dumps({"type": "thread.started", "thread_id": THREAD}) + "\n"
          + json.dumps({"type": "turn.started"}) + "\n")


@salta_en_rapido
@lento('lanzamiento por puerto sobre el worktree real del fixture de LanzarTest')
class LanzarPuertoTest(unittest.TestCase):
    setUp, tearDown = test_lanzar.LanzarTest.setUp, test_lanzar.LanzarTest.tearDown
    enqueue, _prompt = test_lanzar.LanzarTest.enqueue, test_lanzar.LanzarTest._prompt

    def _runner(self):
        def runner(cmd, prompt_text):
            self.calls.append((cmd, prompt_text))
            return STREAM, "", 0
        return runner

    def _lanzar(self, **kw):
        with mock.patch.dict(os.environ, {"CODEX_BIN": "/fake/codex"}):
            return lanzar.try_launch_one(self.root, runner=self._runner(), db_path=self.db, **kw)

    def test_harness_codex_arma_codex_exec_en_el_worktree_con_el_prompt(self):
        # LANZAR-SIN-GUARD (dueño 2026-11-24, candado mínimo separado de
        # GUARD-CODEX): codex no declara GUARD (pendiente GUARD-CODEX), así
        # que el lanzador lo rechaza antes del worktree; no arma codex exec.
        qid = self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt(), harness="codex")
        self.assertIsNone(self._lanzar())
        self.assertEqual(self.calls, [])
        (ruta,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertEqual(pedido["status"], "blocked")
        self.assertIn("guard", pedido["error"])
        self.assertIn("GUARD-CODEX", pedido["error"])
        self.assertNotIn("directory", pedido)
        self.assertEqual(inbox.launch_records(self.root), [])

    def test_modelo_sale_de_scrum_toml_del_proyecto(self):
        # LANZAR-SIN-GUARD: aunque el proyecto configure modelo_codex, sin
        # GUARD el pedido se rechaza antes del CLI (el modelo por harness
        # sigue cubierto en test_modelo_por_harness_de_scrum_toml).
        with open(str(config_local(self.project)), "a", encoding="utf-8") as f:
            f.write('\nmodelo_codex = "modelo-del-proyecto"\n')
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt(), harness="codex")
        self.assertIsNone(self._lanzar())
        self.assertEqual(self.calls, [])
        (ruta,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertEqual(pedido["status"], "blocked")
        self.assertIn("GUARD-CODEX", pedido["error"])

    def test_sin_harness_sigue_siendo_opencode(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        out = lanzar.try_launch_one(self.root, opencode_bin="/fake/opencode",
                                    runner=test_lanzar.LanzarTest._runner_once(self), db_path=self.db)
        self.assertEqual(out, "ses_test123")
        self.assertEqual(self.calls[0][0][:2], ["/fake/opencode", "run"])

    def test_harness_desconocido_sigue_bloqueado(self):
        # El despacho rechaza el pedido aunque llegue a mano: `lanzar` ya no
        # deja encolar un harness inválido (LANZAR-HARNESS-NOMBRE), así que el
        # pedido se escribe directo en la cola sin pasar por `inbox.py lanzar`.
        pedido = {"id": "CAL-99--PM-calidad--directo", "pm": "PM-calidad", "ticket": "CAL-99",
                  "prompt": self._prompt(), "from": "PM-calidad", "created": inbox.now(),
                  "status": "pending", "retry": False, "project": self.project,
                  "harness": "desconocido-x"}
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        inbox.write_request(os.path.join(self.root, ".lanzar", pedido["id"] + ".json"), pedido)
        self.assertIsNone(self._lanzar())
        self.assertEqual(self.calls, [])
        (ruta,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertEqual(pedido["status"], "blocked")
        self.assertIn("harness desconocido", pedido["error"])

    def test_cupo_de_un_dev_codex_lo_dice_su_estado(self):
        lanzar._append_log(self.root, {"pm": "PM-calidad", "ticket": "CAL-99", "id": "p1", "session": THREAD,
                                       "title": "dev CAL-99 [p1]", "harness": "codex"})
        for ocupada in (True, False):
            adaptador = lanzar._puerto({"harness": "codex"}, self.root)
            # R1 paso el driver a biblioteca privada: `sesion_ocupada` → `_sesion_ocupada`.
            wake = mock.Mock(_sesion_ocupada=mock.Mock(return_value=ocupada))
            with mock.patch.dict(type(adaptador).estado.__globals__, {"_wake": lambda: wake}), \
                    mock.patch.object(lanzar, "_puerto", return_value=adaptador):
                self.assertEqual(len(wake_nucleo.vivos_en(self.root, db_path=self.db)[1]), int(ocupada))

    def test_modelo_por_harness_de_scrum_toml(self):
        with open(str(config_local(self.project)), "a", encoding="utf-8") as f:
            f.write('modelo_x = "m1"\nmodelo_y = \'m2\'  # nota\n')
        self.assertEqual((gestion.modelo(self.project, "x"), gestion.modelo(self.project, "y"),
                          gestion.modelo(self.project, "z")), ("m1", "m2", None))


if __name__ == "__main__":
    unittest.main()
