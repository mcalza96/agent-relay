"""PANEL-AHORA-Y-TOKENS P1: el AHORA mide vivos, suites y carga al pintar.

Criterios 1 y 2 del ticket: con un registro viejo gana la medición en vivo y
no aparece «hist»; si la medición da None queda el registro con su hora.
Dobles en los públicos `carga.maquina`, `carga.devs` y `carga.suites`: ni `ps`,
ni `sysctl`, ni `vm_stat` reales. La fila AHORA se lee de `panel.render`, así
que sin el fix estas pruebas fallan por aserción, no por excepción ni error de
import.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import launcher.load as carga  # noqa: E402
import observe.panel as panel  # noqa: E402
import core.records as registros  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 12, 1, 9, 26, tzinfo=TZ)
VIEJA = datetime.datetime(2026, 12, 1, 9, 14, tzinfo=TZ)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        with open(registros.ruta(self.gestion, "carga"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"ts": VIEJA.isoformat(), "devs": 0, "suites": 0,
                                "carga_1m": 22.2}) + "\n")
        for parche in (
            mock.patch.object(carga, "maquina", return_value={
                "cubierto": True, "registro": None, "carga_1m": 6.7}),
            mock.patch.object(carga, "devs", return_value=3, create=True),
            mock.patch.object(carga, "suites", return_value=2, create=True),
        ):
            parche.start()
            self.addCleanup(parche.stop)

    def texto(self):
        foto = panel.Panel(self.gestion, ahora=AHORA).refresco()
        return panel.render(foto).splitlines()[0], foto["ahora"]["carga"]


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class AhoraVivoTest(Base):
    def test_vivo_gana_al_registro_y_no_muestra_hist(self):
        texto, fila = self.texto()
        self.assertIn("vivos 3", texto)
        self.assertIn("suites 2", texto)
        self.assertIn("carga 6,7", texto)
        self.assertNotIn("hist", texto)
        self.assertNotIn("en vivo", texto)
        self.assertEqual(fila["carga_1m"], 6.7)
        self.assertEqual(fila["devs"], 3)
        self.assertEqual(fila["suites"], 2)

    def test_sin_medicion_el_registro_queda_con_hist(self):
        carga.maquina.return_value = {"cubierto": True, "registro": None,
                                      "carga_1m": None}
        carga.devs.return_value = None
        carga.suites.return_value = None
        texto, fila = self.texto()
        self.assertIn("carga 22,2 (hist 09:14)", texto)
        self.assertIn("vivos 0", texto)
        self.assertIn("suites 0", texto)
        self.assertEqual(fila["hora"], "09:14")

    def test_carga_sin_medicion_no_borra_los_vivos_y_suites_medidos(self):
        carga.maquina.return_value = {"cubierto": True, "registro": None,
                                      "carga_1m": None}
        texto, fila = self.texto()
        self.assertIn("vivos 3", texto)
        self.assertIn("suites 2", texto)
        self.assertIn("carga 22,2 (hist 09:14)", texto)
        self.assertEqual(fila["carga_1m"], 22.2)


if __name__ == "__main__":
    unittest.main()
