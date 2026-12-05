"""CARGA-EN-FONDO (enmienda 2026-11-27): el panel mide la máquina al mostrarla.

La carga en vivo sale de `carga.maquina()` (`getloadavg` y memoria), nunca de
`carga.jsonl`. La historia solo se escribe en un evento que ya ocurre (un
lanzamiento), jamás en la pasada del fondo ni en el tick líder.

Candados:
1. Con `carga.jsonl` vacío o con una fila de hace 5 h, el panel muestra la
   carga real del momento (`getloadavg` falso en el test).
2. Ni la pasada del fondo ni el tick líder escriben en `carga.jsonl`.
3. Un lanzamiento escribe una fila (se conserva la historia).
"""
import ast
import datetime
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[3]
import launcher.load as carga  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import observe.panel as panel  # noqa: E402
import observe.pulse as pulso  # noqa: E402
import board.status as status  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 11, 26, 19, 56, tzinfo=TZ)
CARGA_REAL = 6.69


class CargaEnFondoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        # Dobles: ni un `ps`/`sysctl` real ni un `sleep`.
        for parche in (
            mock.patch.object(carga.os, "getloadavg",
                              return_value=(CARGA_REAL, 6.7, 6.6)),
            mock.patch.object(carga, "_memoria",
                              return_value={"mem_total_mb": 16000.0,
                                            "mem_libre_mb": 1000.0,
                                            "mem_recuperable_mb": 500.0}),
            mock.patch.object(carga, "_top", return_value=[]),
        ):
            parche.start()
            self.addCleanup(parche.stop)
        carga._top_memo[:] = [None, None]

    def escribe_fila_vieja(self, hace_s):
        ts = (AHORA - datetime.timedelta(seconds=hace_s)).isoformat()
        with open(carga.ruta(self.root), "w", encoding="utf-8") as f:
            f.write(json.dumps({"ts": ts, "carga_1m": 22.2,
                                "suites": 1, "ncpu": 10}) + "\n")

    def texto_ahora(self):
        foto = panel.Panel(self.gestion, ahora=AHORA).refresco()
        return panel._ahora(foto)[0]

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_fila_de_hace_cinco_horas_sale_como_historia_y_la_carga_es_la_real(self):
        self.escribe_fila_vieja(5 * 3600)
        texto = self.texto_ahora()
        self.assertIn("carga 6,7", texto)                # la medida gana al registro
        self.assertNotIn("hist", texto)                  # sin marca de historia
        self.assertNotIn("22,2", texto)                  # la fila vieja no se muestra
        estado = pulso.Pulso(self.gestion, ahora=AHORA)
        estado.foto()
        fila = estado.ultima_carga()
        self.assertEqual(fila["hora"], "14:56")
        self.assertFalse(fila["es_actual"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_registro_la_carga_es_la_real(self):
        texto = self.texto_ahora()
        self.assertIn("carga 6,7", texto)                # medido al pintar
        self.assertNotIn("hist", texto)
        foto = panel.Panel(self.gestion, ahora=AHORA).refresco()
        actual = foto["ahora"]["carga"]
        self.assertEqual(actual["carga_1m"], CARGA_REAL)
        self.assertNotIn("en_vivo", actual)              # un solo valor, sin dos caminos

    def test_ni_el_fondo_ni_el_tick_escriben_carga(self):
        def llama_registrar(modulo):
            fuente = script(modulo)
            arbol = ast.parse(fuente.read_text(encoding="utf-8"))
            return any(isinstance(n, ast.Attribute) and n.attr == "registrar"
                       and isinstance(n.value, ast.Name) and n.value.id == "carga"
                       for n in ast.walk(arbol))

        self.assertFalse(llama_registrar("barrido"))
        self.assertFalse(llama_registrar("costo_fondo"))
        self.assertTrue(llama_registrar("lanzar"))

    def test_un_lanzamiento_escribe_una_fila(self):
        with mock.patch.object(status, "sincronizar", return_value=[]), \
             mock.patch.object(lanzar, "tick", return_value=None), \
             mock.patch.object(carga, "muestrear",
                               return_value={"ts": "x", "buzon": self.root,
                                             "carga_1m": CARGA_REAL}):
            self.assertEqual(lanzar.main([self.root]), 0)
        ruta = carga.ruta(self.root)
        self.assertTrue(os.path.isfile(ruta))
        with open(ruta, encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["carga_1m"], CARGA_REAL)


if __name__ == "__main__":
    unittest.main()
