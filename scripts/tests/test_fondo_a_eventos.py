#!/usr/bin/env python3
"""FONDO-A-EVENTOS: cada tarea la dispara su evento, no un reloj global.

Parte 2, DESPERTAR-POR-EVENTO (dueño 2026-11-26: «sí, ve con (a)»):
1. Fuera de la suite, `inbox.send` lanza el despertar de ese buzón en su propio
   proceso (`relay despertar <root> <buzón>`, sesión nueva); dentro de la suite no.
2. Con la sesión ocupada, ese proceso reintenta hasta que se libera y sale.
3. Si sigue ocupada, sale al vencer `dp_turno_sin_tokens_s`, sin monitor global.
4. Con `inbox/.pausa`, solo despiertan su dueño y el PO.
5. Estático: el barrido no despierta, nadie escribe marcas `.correo-` y el
   plugin de opencode no observa el buzón.
"""
import glob
import inspect
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import barrido  # noqa: E402
import despertar  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import proyectos  # noqa: E402
import relay  # noqa: E402
import umbrales  # noqa: E402

RAIZ = os.path.dirname(os.path.dirname(HERE))
CANDADO_GLOBAL = True  # recorre scripts/ y adapters/


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name


class SendLanzaElDespertarTest(Base):
    def enviar(self, entorno):
        lanzados = []
        with mock.patch.dict(os.environ, entorno, clear=True), \
             mock.patch.object(proyectos.subprocess, "Popen",
                               side_effect=lambda argv, **kw: lanzados.append((argv, kw))), \
             mock.patch.object(inbox.al_dueno, "asistente", return_value="claude"):
            inbox.send(self.root, "PM-a", "PO", "[encargo] lanza el siguiente")
        return lanzados

    def test_send_lanza_el_despertar_de_ese_buzon(self):
        entorno = {k: v for k, v in os.environ.items() if k != gestion.TEST_REPO_ENV}
        lanzados = self.enviar(entorno)
        self.assertEqual([a for a, _ in lanzados], [relay.invoca("despertar", self.root, "PM-a")])
        self.assertTrue(lanzados[0][1]["start_new_session"])
        self.assertEqual([n for n in os.listdir(self.root) if n.startswith(".correo-")], [])

    def test_la_suite_no_lanza(self):
        self.assertEqual(self.enviar({**os.environ, gestion.TEST_REPO_ENV: "/repo"}), [])


class EsperaYSaleTest(Base):
    def correr(self, respuestas, buzon="PM-a"):
        llamadas, dormidas, t = [], [], [0.0]

        def falso(root, b, crear=None):
            llamadas.append(b)
            return respuestas[min(len(llamadas), len(respuestas)) - 1]

        def dormir(s):
            dormidas.append(s)
            t[0] += s

        with mock.patch.object(despertar, "despertar", side_effect=falso):
            rc, linea = despertar.esperar_y_despertar(
                self.root, buzon, dormir=dormir, reloj=lambda: t[0])
        return linea, llamadas, dormidas

    def test_ocupada_reintenta_hasta_que_se_libera(self):
        linea, llamadas, dormidas = self.correr(
            [(0, "busy: s1"), (0, "busy: s1"), (0, "nothing new unread")])
        self.assertEqual(linea, "nothing new unread")
        self.assertEqual(len(llamadas), 3)
        self.assertEqual(dormidas, [umbrales.despertar_poll_s] * 2)

    def test_ocupada_siempre_sale_al_vencer_el_tope(self):
        linea, llamadas, dormidas = self.correr([(0, "busy: s1")])
        self.assertEqual(linea, "busy: s1")
        tope = umbrales.leer(self.root)["dp_turno_sin_tokens_s"]
        self.assertGreaterEqual(sum(dormidas), tope)
        self.assertLessEqual(sum(dormidas), tope + umbrales.despertar_poll_s)

    def test_pausa_solo_despierta_al_dueno_y_al_po(self):
        with open(os.path.join(self.root, ".pausa"), "w", encoding="utf-8") as f:
            f.write("PM-dueno T-1 motivo\n")
        with mock.patch("roles.po", return_value="PO"):
            self.assertEqual(self.correr([(0, "woke")], "PM-otro")[1], [])
            self.assertEqual(self.correr([(0, "woke")], "PM-dueno")[1], ["PM-dueno"])
            self.assertEqual(self.correr([(0, "woke")], "PO")[1], ["PO"])


class SinRelojDeDespertarTest(unittest.TestCase):
    def test_el_barrido_no_despierta(self):
        self.assertNotIn("despertar", inspect.getsource(barrido.barrer))
        self.assertFalse(hasattr(barrido, "atender_marcas_correo"))

    def test_nadie_escribe_marcas_de_correo(self):
        fuentes = [f for patron in ("scripts/*.py", "adapters/**/*.py", "adapters/**/*.js")
                   for f in glob.glob(os.path.join(RAIZ, patron), recursive=True)]
        con_marca = [f for f in fuentes if ".correo-" in open(f, encoding="utf-8").read()]
        self.assertEqual(con_marca, [])

    def test_el_plugin_no_observa_el_buzon(self):
        with open(os.path.join(RAIZ, "adapters", "opencode", "inbox.js"), encoding="utf-8") as f:
            self.assertNotIn("watch(", f.read())


if __name__ == "__main__":
    unittest.main()
