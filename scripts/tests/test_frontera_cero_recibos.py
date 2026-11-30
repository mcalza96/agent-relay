#!/usr/bin/env python3
"""FRONTERA-CERO-RECIBOS: la cola la arma un solo punto.

Candado rojo-sin-fix: antes del refactor los lectores armaban cada ruta a mano
y escribían el literal del directorio. Los valores de abajo están congelados de
lo que entregaba el código de main; si el punto único cambia aunque sea un byte,
este test rompe. El punto es `dw.nucleo.LANZAR_DIR`, la definición única que
usa también `lanzar.qdir_of`: se importa del núcleo para no depender de qué
copia de `lanzar` quede registrada en `sys.modules` al cargar la suite.
"""
from __future__ import annotations

import os
import re
import sys
import unittest
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(RAIZ / "scripts"))

from dw.nucleo import LANZAR_DIR, receipt  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

BUZON = "/tmp/buzon-frontera-cero"
LECTORES = (
    "scripts/archivar.py", str(script("archivo_sesiones")), "scripts/cierre_auto.py",
    "scripts/observe/compare_harness.py", "scripts/dev_worktree.py", "scripts/worktree/close.py",
    "scripts/worktree/freeze.py", "scripts/worktree/transition.py", "scripts/messaging/mailbox.py",
    "scripts/lanzables.py", "scripts/observe/observe.py", "scripts/observe/observe_devs.py",
    "scripts/observe/pulse.py", "scripts/registros.py", "scripts/status.py",
    script("tick_plazo"), "scripts/umbrales.py", str(script("vigilar")),
    "scripts/wake_nucleo.py",
)


class PuntoUnicoRutasTest(unittest.TestCase):
    """Rutas congeladas del código de main antes del refactor."""

    def test_directorio_de_la_cola(self):
        self.assertEqual(os.path.join(BUZON, LANZAR_DIR), f"{BUZON}/.lanzar")

    def test_candado_de_merge(self):
        self.assertEqual(os.path.join(BUZON, LANZAR_DIR, ".merge.lock"),
                         f"{BUZON}/.lanzar/.merge.lock")

    def test_aviso_dev(self):
        self.assertEqual(os.path.join(BUZON, LANZAR_DIR, ".aviso-dev"),
                         f"{BUZON}/.lanzar/.aviso-dev")

    def test_arriendo_del_tick(self):
        self.assertEqual(os.path.join(BUZON, LANZAR_DIR, "lanzar.plazo"),
                         f"{BUZON}/.lanzar/lanzar.plazo")

    def test_recibo(self):
        self.assertEqual(str(receipt(BUZON, "T-1--PM-x--001")),
                         f"{BUZON}/.lanzar/T-1--PM-x--001.delivery")

    def test_log(self):
        self.assertEqual(os.path.join(BUZON, LANZAR_DIR, "log"),
                         f"{BUZON}/.lanzar/log")

    def test_la_definicion_unica_sigue_siendo_la_misma(self):
        self.assertEqual(LANZAR_DIR, ".lanzar")


class CeroLiteralesTest(unittest.TestCase):
    def test_los_19_lectores_no_escriben_el_literal(self):
        """Rojo sin el fix: los 19 archivos tenían el literal armado a mano."""
        patron = re.compile(r"\.lanzar(?![\w(])")
        for rel in LECTORES:
            fuente = (RAIZ / rel).read_text(encoding="utf-8")
            self.assertEqual(patron.findall(fuente), [], rel)


if __name__ == "__main__":
    unittest.main()
