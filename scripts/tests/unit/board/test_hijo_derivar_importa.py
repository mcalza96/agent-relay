#!/usr/bin/env python3
"""ESTADO-SIN-RETROCESO: el hijo de `_derivar_en` importa el módulo de estados del árbol real.

Regresión 2026-12-02: el hijo hacía `import status`, pero ESTRUCTURA-RETIRO-VENTANA
retiró el puente `scripts/status.py`; todo `registrar-pr` fallaba con
ESTADO-SIN-RETROCESO-ERROR. Ejecuta el preámbulo del hijo en este proceso, que
tiene el `scripts/` real en sys.path como el hijo (sin subprocess: regla T1).
"""
from __future__ import annotations

import unittest

import board.status as status  # noqa: E402


class HijoDerivarImporta(unittest.TestCase):
    def test_el_preambulo_del_hijo_carga_estado_derivado(self):
        espacio: dict = {}
        exec(status._HIJO_DERIVAR.split("tickets =")[0], espacio)  # noqa: S102 -- el código del hijo
        self.assertTrue(callable(espacio["status"].estado_derivado))


if __name__ == "__main__":
    unittest.main()
