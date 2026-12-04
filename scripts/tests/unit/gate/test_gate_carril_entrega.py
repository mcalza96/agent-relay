#!/usr/bin/env python3
"""GATE-CARRIL-ENTREGA: criterios 1-4 del ticket, en tests deterministas.

Cada test falla en main con aserción (no con error de import): los módulos
nuevos se buscan dentro del test y su ausencia se convierte en `self.fail`.
Sin suites completas, sin procesos reales y sin tocar el config del dueño:
HOME y AGENT_RELAY_DIR se redirigen a un temporal en los tests de config.
"""
import contextlib
import io
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[3]

import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _lanes(test):
    try:
        from gate import lanes
    except ImportError:
        test.fail("scripts/gate/lanes.py no existe")
    return lanes


def _efectiva(test):
    try:
        return umbrales.gate_carril_entrega_efectiva
    except AttributeError:
        test.fail("umbrales.gate_carril_entrega_efectiva no existe")


def _pedido(id_, tipo, estado, seq):
    return {"id": id_, "tipo": tipo, "estado": estado, "seq": seq}


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class ReglaCuposTest(unittest.TestCase):
    def test_criterio1_entrega_entra_con_merge_y_segundo_merge_no(self):
        lanes = _lanes(self)
        pedidos = [_pedido("M1", "merge", "corriendo", 1),
                   _pedido("E1", "entrega", "encolado", 2),
                   _pedido("M2", "merge", "encolado", 3)]
        self.assertEqual(lanes.reclamable(pedidos, concurrencia=1, carril=1)["id"], "E1")
        pedidos[1]["estado"] = "corriendo"  # el carril ya está ocupado
        self.assertIsNone(lanes.reclamable(pedidos, concurrencia=1, carril=1))

    def test_criterio2_carril_cero_es_identico_a_hoy(self):
        lanes = _lanes(self)
        pedidos = [_pedido("M1", "merge", "corriendo", 1),
                   _pedido("E1", "entrega", "encolado", 2)]
        self.assertIsNone(lanes.reclamable(pedidos, concurrencia=1, carril=0))
        solos = [_pedido("E1", "entrega", "corriendo", 1),
                 _pedido("E2", "entrega", "encolado", 2)]
        self.assertIsNone(lanes.reclamable(solos, concurrencia=1, carril=0))
        self.assertEqual(lanes.reclamable(solos, concurrencia=2, carril=0)["id"], "E2")

    def test_criterio3_sin_merges_dos_entregas_usan_dos_cupos(self):
        lanes = _lanes(self)
        pedidos = [_pedido("E1", "entrega", "encolado", 1),
                   _pedido("E2", "entrega", "encolado", 2),
                   _pedido("E3", "entrega", "encolado", 3)]
        self.assertEqual(lanes.reclamable(pedidos, concurrencia=2, carril=1)["id"], "E1")
        pedidos[0]["estado"] = "corriendo"
        self.assertEqual(lanes.reclamable(pedidos, concurrencia=2, carril=1)["id"], "E2")
        pedidos[1]["estado"] = "corriendo"
        self.assertIsNone(lanes.reclamable(pedidos, concurrencia=2, carril=1))


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class DrenadorCarrilTest(unittest.TestCase):
    """El cupo extra existe de verdad en el pool, no solo en la regla pura."""

    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "doble"\n' % self.gest, encoding="utf-8")
        for nombre, reemplazo in (("_correr_hijo", lambda g, p: gate_cola._ejecutar(p)),
                                  ("_despertar", lambda g: None),
                                  ("_avisar", lambda *a, **k: None)):
            parche = mock.patch.object(gate_cola, nombre, reemplazo)
            parche.start()
            self.addCleanup(parche.stop)

    def test_criterio1_drenador_correa_entrega_mientras_merge_esta_adentro(self):
        _lanes(self)  # en main: self.fail con aserción, no ImportError
        merge = gate_cola.encolar(self.project, sha="a" * 40, tipo="merge", pr=1)
        entrega = gate_cola.encolar(self.project, sha="b" * 40, tipo="entrega")
        dentro, vistos = threading.Event(), []

        def falso(pedido):
            vistos.append(pedido["id"])
            if pedido["tipo"] == "merge":
                if not dentro.wait(2):
                    raise AssertionError("la entrega nunca tomó el carril")
            else:
                dentro.set()
            return "ok", ""

        parches = [
            mock.patch.object(gate_cola, "_ejecutar", side_effect=falso),
            mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1),
            mock.patch.object(umbrales, "gate_carril_entrega_efectiva",
                              return_value=1, create=True),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        hechos = gate_cola.avanzar(self.gest)
        self.assertEqual(set(vistos), {merge["id"], entrega["id"]})
        self.assertEqual(sorted(e for _, e in hechos), ["ok", "ok"])


class ConfigCarrilTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.dir_cfg = base / ".agent-relay"
        self.dir_cfg.mkdir()
        self.config = self.dir_cfg / "config.toml"
        entorno = mock.patch.dict(os.environ,
                                  {"AGENT_RELAY_DIR": str(self.dir_cfg), "HOME": str(base)})
        entorno.start()
        self.addCleanup(entorno.stop)

    def _valor(self, texto):
        self.config.write_text(texto, encoding="utf-8")
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            valor = _efectiva(self)()
        return valor, err.getvalue()

    def test_criterio4_valor_invalido_usa_default_y_avisa(self):
        valor, err = self._valor('[topes]\ngate_carril_entrega = "x"\n')
        self.assertEqual(valor, 1)
        self.assertIn("gate_carril_entrega inválido", err)
        self.assertIn("config.toml", err)

    def test_criterio4_ausente_y_roto_usan_default(self):
        valor, _ = self._valor('[topes]\ngate_concurrencia = 1\n')
        self.assertEqual(valor, 1)
        valor, err = self._valor('[topes\ngate_carril_entrega = 2\n')
        self.assertEqual(valor, 1)
        self.assertIn("config.toml ilegible", err)

    def test_cero_apaga_y_dos_se_respetan(self):
        valor, err = self._valor('[topes]\ngate_carril_entrega = 0\n')
        self.assertEqual(valor, 0)
        self.assertEqual(err, "")
        valor, _ = self._valor('[topes]\ngate_carril_entrega = 2\n')
        self.assertEqual(valor, 2)


if __name__ == "__main__":
    unittest.main()
