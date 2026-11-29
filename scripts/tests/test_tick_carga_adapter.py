#!/usr/bin/env python3
"""TICK-CARGA-ADAPTER · el fondo importa el núcleo del lanzador sin el adapter.

Desde PLUGIN-NO-LANZA nadie carga `adapters/opencode/lanzar.py` antes del tick y
cada `try_launch_one` moría con `NameError: _reconcile_claims` (relay-fondo.log,
2026-11-26 14:0x): no se lanzaba ningún dev. El candado importa el núcleo limpio,
como el fondo, y exige que el tick pase la reconciliación.
"""
import importlib.util
import os
import sys
import tempfile
import unittest
from unittest import mock

SCRIPTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, SCRIPTS)
from core.paths import script  # noqa: E402 -- fuente real del módulo movido


class TickSinAdapterTest(unittest.TestCase):
    def test_nucleo_importado_solo_reconcilia_sin_nameerror(self):
        with mock.patch.dict(sys.modules), tempfile.TemporaryDirectory() as root:
            for nombre in ("lanzar", "lanzar_nucleo"):
                sys.modules.pop(nombre, None)
            spec = importlib.util.spec_from_file_location("lanzar", script("lanzar"))
            nucleo = sys.modules["lanzar"] = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(nucleo)
            self.assertFalse(hasattr(nucleo, "_reconcile_claims"))

            class Reconcilio(Exception):
                pass

            with mock.patch.object(nucleo.wake_nucleo, "vivos_en", side_effect=Reconcilio):
                with self.assertRaises(Reconcilio):
                    nucleo.try_launch_one(root, db_path=os.path.join(root, "sin.db"))


if __name__ == "__main__":
    unittest.main()
