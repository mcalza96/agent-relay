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

Parte 4, LANZAR-POR-EVENTO: cada evento que libera cupo o un lanzable lanza
`relay lanzar <buzón>` suelto (`proyectos.suelto`), sin esperar al fondo:
6. El EOF del drenador del dev llama a su `al_eof` después de cosechar al dev,
   y el lanzador lo conecta al tick suelto de ese buzón.
7. `mergear`, `cerrar` y `descartar` lanzan el tick; un cierre que falla, no.
8. `status.py marcar` lanza el tick del inbox de esa gestión; un rechazo, no.
9. `inbox.py lanzar` del PM lanza el tick, no el barrido (candado en
   `test_wake.test_lanzar_dispara_el_tick_suelto`).
10. `lanzar.py` encadena: un lanzamiento es otro evento; sin lanzamiento, para.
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
import dev_worktree  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import lanzar  # noqa: E402
import proyectos  # noqa: E402
import relay  # noqa: E402
import status  # noqa: E402
import umbrales  # noqa: E402
from dw import aprobaciones as dw_aprobaciones  # noqa: E402
from dw import cierre as dw_cierre  # noqa: E402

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


class _SalidaNieto(Exception):
    """Corta el nieto simulado en lugar de un os._exit real."""


class LanzarPorEventoTest(Base):
    def test_suelto_lanza_relay_en_sesion_propia_y_la_suite_no(self):
        lanzados = []
        sin_suite = {k: v for k, v in os.environ.items() if k != gestion.TEST_REPO_ENV}
        with mock.patch.dict(os.environ, sin_suite, clear=True):
            proyectos.suelto("lanzar", self.root, lanzar=lambda a, **kw: lanzados.append((a, kw)))
        (argv, kw), = lanzados
        self.assertEqual(argv, relay.invoca("lanzar", self.root))
        self.assertTrue(kw["start_new_session"])
        # La segunda llamada debe callarse dentro de la suite: fijamos la marca
        # aunque la sesión que lanza los tests no la traiga (entorno hermético).
        with mock.patch.dict(os.environ, {gestion.TEST_REPO_ENV: "/repo"}):
            proyectos.suelto("lanzar", self.root, lanzar=lambda a, **kw: lanzados.append(a))
        self.assertEqual(len(lanzados), 1)

    def test_eof_del_drenador_avisa_despues_de_cosechar_al_dev(self):
        orden = []
        proc = mock.Mock()
        proc.stdout.fileno.return_value = 5
        proc.wait.side_effect = lambda: orden.append("wait")
        errores = mock.Mock()
        errores.fileno.return_value = 6
        so = mock.Mock(fork=mock.Mock(side_effect=[0, 0]), read=mock.Mock(side_effect=[b"x", b""]),
                       sysconf=mock.Mock(return_value=8), _exit=mock.Mock(side_effect=_SalidaNieto))
        with mock.patch.object(lanzar, "os", so), self.assertRaises(_SalidaNieto):
            lanzar._detach_reap(proc, errores, lambda: orden.append("eof"))
        self.assertEqual(orden, ["wait", "eof"])

    def test_el_lanzador_conecta_el_eof_al_tick_suelto(self):
        fuente = inspect.getsource(lanzar._launch_entry)
        self.assertIn('al_eof=lambda: proyectos.suelto("lanzar", root)', fuente)

    def _cli_dw(self, accion, extra, falla=False):
        # MERGE-EN-COLA: `mergear` de la CLI ya no llama a dw_cierre.mergear,
        # encola en aprobaciones; el doble se muda al choque nuevo (mismo efecto).
        modulo, nombre = {
            "mergear": (dw_aprobaciones, "_mergear_encolado"),
            "cerrar": (dw_cierre, "close"),
            "descartar": (dw_cierre, "descartar"),
        }[accion]
        efecto = ValueError("no") if falla else (lambda *a, **kw: {"id": "R-1"})
        with mock.patch.object(modulo, nombre, side_effect=efecto), \
             mock.patch.object(proyectos, "suelto") as suelto, \
             mock.patch("sys.stdout"), mock.patch("sys.stderr"):
            try:
                dev_worktree.main([accion, self.root, "--pedido", "R-1", *extra])
            except SystemExit:
                pass
        return suelto

    def test_cierres_lanzan_el_tick(self):
        for accion, extra in (("mergear", []), ("cerrar", ["--integrado", "abc"]),
                              ("descartar", ["--motivo", "m"])):
            with self.subTest(accion):
                self._cli_dw(accion, extra).assert_called_once_with("lanzar", self.root)

    def test_cierre_fallido_no_lanza(self):
        self._cli_dw("mergear", [], falla=True).assert_not_called()

    def test_status_marcar_lanza_el_tick_y_el_rechazo_no(self):
        for efecto, llamadas in (("T-1: open → deferred", 1), (ValueError("no"), 0)):
            with mock.patch.object(status, "marcar", side_effect=[efecto]), \
                 mock.patch.object(proyectos, "suelto") as suelto, \
                 mock.patch("sys.stdout"), mock.patch("sys.stderr"):
                status.main(["marcar", self.root, "T-1", "deferred", "--nota", "n"])
            self.assertEqual(suelto.call_count, llamadas)

    def test_status_marcar_apunta_al_inbox_de_la_gestion(self):
        with mock.patch.object(status, "marcar", return_value="ok"), \
             mock.patch.object(proyectos, "suelto") as suelto, mock.patch("sys.stdout"):
            status.main(["marcar", self.root, "T-1", "deferred", "--nota", "n"])
        suelto.assert_called_once_with("lanzar", status._root(self.root))

    def test_lanzar_encadena_mientras_lanza(self):
        for sid, llamadas in (("S-1", 1), (None, 0)):
            with mock.patch.object(lanzar, "tick", return_value=sid), \
                 mock.patch.object(proyectos, "suelto") as suelto, mock.patch("sys.stdout"):
                self.assertEqual(lanzar.main([self.root]), 0)
            self.assertEqual(suelto.call_count, llamadas)


if __name__ == "__main__":
    unittest.main()
