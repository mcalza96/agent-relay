"""Wiring around the machine quota (CUPO-MAQUINA, owner 2026-11-24).

The quota decision lives in Rust now (`cupo.puede_lanzar`, covered by
`crates/relay-engine/tests/supervisor.rs` plus the double-vs-binary parity
test); this file keeps the Python wiring: the thresholds alias, the
`lanzables`/`lanzar` call sites, the `lanzables` reason mapping, and the
resource refusals with probe doubles (no real `vm_stat`, no real disk).
"""
import ast
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")

import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- real source of the moved module

NOMBRES = ("agent", "portafolio", "costos")


class CupoMaquinaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestiones = {}
        for nombre in NOMBRES:
            gestion = os.path.join(self.tmp.name, nombre + "-gestion")
            os.makedirs(os.path.join(gestion, "inbox", ".lanzar"))
            self.gestiones[nombre] = gestion

    def decidir(self, nombre, tope=12, proyectos=None, recursos=None):
        proyectos = proyectos or NOMBRES
        return wake_nucleo.puede_lanzar(
            self.gestiones[nombre], tope=tope,
            gestiones=[self.gestiones[p] for p in proyectos],
            recursos=recursos)

    def test_disco_bajo_rechaza_antes_que_el_cupo(self):
        puede, motivo = self.decidir("agent", recursos=(12.0, False))
        self.assertFalse(puede)
        self.assertEqual(motivo, "free disk 12 GB < 20 GB")

    def test_memoria_baja_rechaza_antes_que_el_cupo(self):
        puede, motivo = self.decidir("agent", recursos=(100.0, True))
        self.assertFalse(puede)
        self.assertIn("low memory", motivo or "")

    def test_recursos_sanos_lanzan_bajo_el_tope(self):
        puede, motivo = self.decidir("agent", recursos=(100.0, False))
        self.assertTrue(puede)
        self.assertIsNone(motivo)

    def test_tope_y_alias_viven_en_umbrales(self):
        self.assertEqual(umbrales.cupo_maquina, 12)
        self.assertEqual(wake_nucleo.MAX_GLOBAL, umbrales.cupo_maquina)
        self.assertEqual(umbrales.POR_DEFECTO["gate_disco_min_gb"], 20)
        self.assertEqual(umbrales.POR_DEFECTO["relay_procesos_alarma"], 200)

    def test_lanzables_y_lanzar_consumen_puede_lanzar(self):
        raiz = Path(SCRIPTS).resolve()
        for nombre in (script("lanzables"), script("lanzar")):
            arbol = ast.parse((raiz / nombre).read_text(encoding="utf-8"))
            llamadas = [n for n in ast.walk(arbol)
                        if isinstance(n, ast.Call)
                        and ((isinstance(n.func, ast.Attribute)
                              and n.func.attr == "puede_lanzar")
                             or (isinstance(n.func, ast.Name)
                                 and n.func.id == "puede_lanzar"))]
            self.assertTrue(llamadas, f"{nombre} no consume puede_lanzar")

    def test_lanzables_muestra_la_parte_llena_y_traduce_el_tope(self):
        import board.launchable as lanzables
        gestion = self.gestiones["agent"]
        with open(os.path.join(gestion, "epic-Q-STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write("no status")
        os.makedirs(os.path.join(gestion, "epic-Q", "tickets"), exist_ok=True)
        with open(os.path.join(gestion, "epic-Q", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n"
                    "| QQ-1 algo | pm/a | - | pending 2026-11-24 | - | - | 2026-11-24 |\n")
        with open(os.path.join(gestion, "epic-Q", "tickets", "QQ-1.md"), "w",
                  encoding="utf-8") as f:
            f.write("# QQ-1\n\n## Files\n- `scripts/a.py`\n")
        with open(os.path.join(gestion, "inbox", ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)
        # CORTE-CAPAS-BOARD: `lanzables` trae el cupo de core.records; el doble
        # se reapunta al nombre que usa el llamador, no al módulo de origen.
        with mock.patch.object(lanzables, "puede_lanzar",
                               return_value=(False, "parte justa llena (4/4) y costos espera")):
            fila = lanzables.lanzables(gestion)[0]
        self.assertEqual(fila["motivo"], "parte justa llena (4/4) y costos espera")
        with mock.patch.object(lanzables, "puede_lanzar",
                               return_value=(False, "sin cupo de máquina (12/12)")):
            fila = lanzables.lanzables(gestion)[0]
        self.assertEqual(fila["motivo"], "sin cupo")


if __name__ == "__main__":
    unittest.main()
