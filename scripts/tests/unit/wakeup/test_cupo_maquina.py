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

    def decidir(self, nombre, tope=12, proyectos=None, recursos=(100.0, False)):
        proyectos = proyectos or NOMBRES
        return wake_nucleo.puede_lanzar(
            self.gestiones[nombre], tope=tope,
            gestiones=[self.gestiones[p] for p in proyectos],
            tiene_demanda=self._demanda_de, recursos=recursos)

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
        args = dict(tope=12, gestiones=[], recursos=(100.0, False))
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
            self.gestiones["agent"], tope=12, gestiones=[], vivos_local=12,
            recursos=(100.0, False))
        self.assertFalse(puede)
        self.assertEqual(motivo, "sin cupo de máquina (12/12)")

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
