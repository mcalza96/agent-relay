#!/usr/bin/env python3
"""LANZAMIENTOS-UN-LECTOR: los lectores del log usan el canónico.

Candado funcional: con una línea rota en el log, tick, reap y check ven los
mismos N−1 registros y ninguno levanta. Candado estático: las tres funciones
copiadas ya no existen y el único lector del log vive en `core.records` (`dw.nucleo` solo reexporta).
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = Path(HERE).resolve().parents[1]
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

import core.session_archive as archivo_sesiones  # noqa: E402
import observe.compare_harness as comparar_harness  # noqa: E402
import observe.dream as dream  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

N = 3


class UnLectorTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.root, ".lineas"))
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "artefactos"))
        self.registros = [
            {"id": f"p{i}", "ticket": f"T-{i}", "pm": "PM-x",
             "session": f"ses-{i}", "title": f"dev T-{i}",
             "expected": f"epic-x/artefactos/T-{i}.md",
             "ts": f"2026-11-26T10:{i:02d}:00-03:00"}
            for i in range(N)
        ]
        # La rota va en medio: los registros posteriores no se pierden.
        entradas = self.registros[:1] + ["{rota"] + self.registros[1:]
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            for entrada in entradas:
                f.write((json.dumps(entrada) if isinstance(entrada, dict) else entrada) + "\n")
        self._recibo("p0", {"id": "p0", "ticket": "T-0", "status": "delivered"})
        Path(self.gestion, "epic-x", "artefactos", "T-0.md").write_text("hecho")

    def _recibo(self, pid, datos):
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)

    def test_canonico_ve_n_menos_uno_desde_buzon_y_desde_gestion(self):
        self.assertEqual(nucleo.launch_records(self.root), self.registros)
        self.assertEqual(inbox.launch_records(self.root), self.registros)
        self.assertEqual(nucleo.launch_records(self.gestion), self.registros)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_reap_tick_y_check_ven_los_mismos_registros_sin_levantar(self):
        # reap: el sid → pm del log, con la rota en medio.
        por_sid = {e.get("session"): e.get("pm") for e in inbox.launch_records(self.root)}
        self.assertEqual(por_sid, {e["session"]: e["pm"] for e in self.registros})
        # tick: entregas abiertas toman pm y ticket del mismo lanzamiento.
        abiertas = lanzables._entregas_abiertas(self.root)
        self.assertEqual([(pid, pm, ticket) for pid, _, _, pm, ticket in abiertas],
                         [("p0", "PM-x", "T-0")])
        # check: la línea rota no tumba la búsqueda de pedido abierto.
        self.assertIsNone(inbox.pedido_abierto(self.root, "T-inexistente"))
        # evidencia de entrega (reap/check) lee el expected por el canónico.
        with (mock.patch.object(wake_nucleo, "_is_reported", return_value=False),
              mock.patch.object(wake_nucleo.gestion, "raiz_gestion",
                                side_effect=lambda repo: self.gestion)):
            self.assertTrue(wake_nucleo.evidencia_entrega(
                "ses-0", "T-0", self.gestion, self.root, lambda: False))
            self.assertFalse(wake_nucleo.evidencia_entrega(
                "ses-1", "T-1", self.gestion, self.root, lambda: False))
        # artefacto del aviso de terminados, mismo log.
        self.assertTrue(vigilar._artefacto("T-0", "ses-0", self.root, self.gestion))
        self.assertFalse(vigilar._artefacto("T-1", "ses-1", self.root, self.gestion))

    def test_dream_y_comparar_harness_ven_el_mismo_log(self):
        ciclos = dream._ciclo_lanzamientos(self.gestion)
        self.assertEqual(set(ciclos), {f"T-{i}" for i in range(N)})
        for i in range(N):
            self.assertEqual(ciclos[f"T-{i}"][0][1], f"p{i}")
        self.assertEqual([e["id"] for e in comparar_harness.pedidos(self.gestion)],
                         [f"p{i}" for i in range(N)])

    def test_archivo_sesiones_toma_el_pm_del_mismo_log(self):
        self.assertEqual(archivo_sesiones._buzon(
            {"id": "ses-2"}, [], "dev", self.gestion), "PM-x")


class EstructuraTest(unittest.TestCase):
    def test_lectores_copiados_ya_no_existen(self):
        for modulo, nombres in ((vigilar, ("_lanzar_pm",)),
                                (wake_nucleo, ("_load_log_sids", "_load_log_expected"))):
            for nombre in nombres:
                self.assertFalse(hasattr(modulo, nombre), f"{modulo.__name__}.{nombre} sigue vivo")

    def test_log_tiene_un_solo_lector_y_los_lectores_llaman_al_canonico(self):
        self.assertEqual(nucleo.LANZAR_DIR, ".lanzar")
        self.assertEqual(nucleo.launch_records.__module__, "core.records")
        for rel in ("scripts/observe/dream.py", str(script("archivo_sesiones")),
                    "scripts/observe/compare_harness.py", script("lanzables"),
                    str(script("vigilar")), str(script("wake_nucleo")),
                    "adapters/opencode/wake.py"):
            self.assertIn("launch_records(", (RAIZ / rel).read_text(encoding="utf-8"), rel)
        # El implementation sale de inbox: CORTE-CAPAS-MAILBOX bajó los lectores a
        # core/records (capa 0), así que el buzón importa de ahí y no de dw.nucleo.
        self.assertIn("from core.records import", (RAIZ / "scripts/messaging/mailbox.py").read_text())


if __name__ == "__main__":
    unittest.main()
