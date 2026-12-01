"""Candados CUPO-MAQUINA (dueño 2026-11-24): un tope por máquina, repartido.

- Dos gestiones con 8 vivos cada una y cupo_maquina = 12: hoy las dos pueden
  lanzar (se cuenta por gestión); con el reparto, ninguna (16/12).
- Tres proyectos, tope 12: A con 4 vivos y demanda presta el cupo cuando B
  está lleno y C no tiene nada; en cuanto C tiene un lanzable, el cupo va a C.
- A con 6 vivos (préstamo) y C con demanda no lanza más; el préstamo no mata
  ni pausa a ningún dev vivo (la decisión es solo lectura).
- Sin registro: N = 1 y el tope es cupo_maquina (conducta de hoy).

Todo con dobles: `estado_pedido` se inyecta (como en los tests del cupo de hoy),
las gestiones y la demanda se pasan al núcleo; ningún proceso real.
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
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

NOMBRES = ("agent", "portafolio", "costos")


class CupoMaquinaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestiones = {}
        self.estados = {}
        self.demanda = {}
        for nombre in NOMBRES:
            gestion = os.path.join(self.tmp.name, nombre + "-gestion")
            os.makedirs(os.path.join(gestion, "inbox", ".lanzar"))
            self.gestiones[nombre] = gestion
        parche = mock.patch.object(wake_nucleo, "estado_pedido",
                                   side_effect=self._estado)
        parche.start()
        self.addCleanup(parche.stop)

    def _estado(self, entry, root, **kw):
        return self.estados.get(entry.get("session"), "terminal")

    def _demanda_de(self, gestion):
        nombre = os.path.basename(os.path.realpath(gestion)).split("-")[0]
        return self.demanda.get(nombre, False)

    def vivos(self, nombre, cantidad):
        log = os.path.join(self.gestiones[nombre], "inbox", ".lanzar", "log")
        with open(log, "a", encoding="utf-8") as f:
            for i in range(cantidad):
                sid = f"{nombre}-{i}"
                self.estados[sid] = "vivo"
                f.write(json.dumps({"id": sid, "session": sid,
                                    "ticket": "T-" + sid}) + "\n")

    def decidir(self, nombre, tope=12, proyectos=None):
        proyectos = proyectos or NOMBRES
        return wake_nucleo.puede_lanzar(
            self.gestiones[nombre], tope=tope,
            gestiones=[self.gestiones[p] for p in proyectos],
            tiene_demanda=self._demanda_de)

    def snapshot_logs(self):
        return {g: sorted(p.name for p in
                          Path(os.path.join(r, "inbox", ".lanzar")).iterdir())
                for g, r in self.gestiones.items()}

    def test_dos_gestiones_de_ocho_no_lanzan_over_el_tope_global(self):
        self.vivos("agent", 8)
        self.vivos("costos", 8)
        self.demanda = {"agent": True, "costos": True}
        for nombre in ("agent", "costos"):
            puede, motivo = self.decidir(nombre, proyectos=("agent", "costos"))
            self.assertFalse(puede)
            self.assertEqual(motivo, "sin cupo de máquina (16/12)")

    def test_presta_cuando_el_otro_esta_lleno_y_tercero_no_tiene_nada(self):
        self.vivos("agent", 4)
        self.vivos("portafolio", 4)
        self.demanda = {"agent": True}  # costos no tiene trabajo lanzable
        puede, motivo = self.decidir("agent")
        self.assertTrue(puede)
        self.assertIsNone(motivo)

    def test_con_demanda_de_c_el_siguiente_cupo_va_a_c(self):
        self.vivos("agent", 4)
        self.vivos("portafolio", 4)
        self.demanda = {"agent": True, "costos": True}
        puede, motivo = self.decidir("agent")
        self.assertFalse(puede)
        self.assertEqual(motivo, "parte justa llena (4/4) y costos espera")
        puede, motivo = self.decidir("costos")
        self.assertTrue(puede)
        self.assertIsNone(motivo)

    def test_no_mata_devs_al_devolver_un_prestamo(self):
        self.vivos("agent", 6)
        self.demanda = {"agent": True, "costos": True}
        antes = self.snapshot_logs()
        puede, motivo = self.decidir("agent")
        self.assertFalse(puede)
        self.assertEqual(motivo, "parte justa llena (6/4) y costos espera")
        self.assertEqual(self.snapshot_logs(), antes)

    def test_sin_registro_n_1_y_el_tope_es_el_de_la_maquina(self):
        self.vivos("agent", 11)
        args = dict(tope=12, gestiones=[])
        puede, motivo = wake_nucleo.puede_lanzar(
            self.gestiones["agent"], **args)
        self.assertTrue(puede)
        self.assertIsNone(motivo)
        self.vivos("agent", 1)
        puede, motivo = wake_nucleo.puede_lanzar(
            self.gestiones["agent"], **args)
        self.assertFalse(puede)
        self.assertEqual(motivo, "sin cupo de máquina (12/12)")

    def test_reutiliza_el_conteo_que_ya_hizo_el_lanzador(self):
        puede, motivo = wake_nucleo.puede_lanzar(
            self.gestiones["agent"], tope=12, gestiones=[], vivos_local=12)
        self.assertFalse(puede)
        self.assertEqual(motivo, "sin cupo de máquina (12/12)")

    def test_tope_y_alias_viven_en_umbrales(self):
        self.assertEqual(umbrales.cupo_maquina, 12)
        self.assertEqual(wake_nucleo.MAX_GLOBAL, umbrales.cupo_maquina)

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
