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
6. El EOF del drenador del dev avisa a su vigía después de cosechar al dev,
   y el lanzador le da a cada dev su `drenador_dev.Vigia`.
7. `mergear`, `cerrar` y `descartar` lanzan el tick; un cierre que falla, no.
8. `status.py marcar` lanza el tick del inbox de esa gestión; un rechazo, no.
9. `inbox.py lanzar` del PM lanza el tick, no el barrido (candado en
   `test_wake.test_lanzar_dispara_el_tick_suelto`).
10. `lanzar.py` encadena: un lanzamiento es otro evento; sin lanzamiento, para.

Parte 5, el dev lo vigila su drenador (REAP-FUERA 1-2, decisiones (a)-(c)):
11. Callado un plazo sin herramienta: se interrumpe una vez; el EOF que sigue
    avisa `[bloqueo]` al PM al tiro y no corre el aviso de terminado.
12. Callado con herramienta larga: aviso al PO y al asistente una vez, sin cortar.
13. Sin soporte de interrumpir: `[bloqueo]` en el acto; sin historial, no se toca.
14. EOF sin corte: aviso de terminado solo de esa sesión, citando el job
    pendiente sin esperarlo; siempre termina con el tick suelto.
15. `lanzar.py` sincroniza STATUS antes del tick; un fallo no lo frena.
16. Estático: la pasada del reap ya no corta turnos ni avisa busy largo.

Parte 6, el fondo reconcilia una vez y sale (decisión (d)):
17. El plist del job tiene `RunAtLoad` y ningún `StartInterval`.
18. `barrer_fondo`: despierta el drenador y luego una fase 1, sin hilo; el fallo de
    uno no tumba al otro.
19. `barrer` es exclusivo por buzón (flock): con el candado tomado no barre;
    el tick por evento y el reap no consultan a ningún líder.
20. Estático: sin `barrido_lider`, sin `alarma_fondo` ni `ultima_pasada`.
"""
import io
import plistlib
from contextlib import redirect_stdout
import glob
import inspect
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import sweep.sweep as barrido  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import cli.dev_worktree as dev_worktree  # noqa: E402
import launcher.dev_drainer as drenador_dev  # noqa: E402
import harness as puerto  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
from gate import drain  # noqa: E402
import core.config as gestion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import core.projects as proyectos  # noqa: E402
import cli.relay as relay  # noqa: E402
import board.status as status  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
from worktree import approvals as dw_aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402

import importlib.util  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
# P10: el reap que se prueba es el del nucleo; el adapter solo es un stub.
def _cargar_wake_nucleo():
    spec = importlib.util.spec_from_file_location("wake_nucleo_cli", str(script("wake")))
    mod = importlib.util.module_from_spec(spec)
    sys.modules["wake_nucleo_cli"] = mod
    spec.loader.exec_module(mod)
    return mod


wake = _cargar_wake_nucleo()

RAIZ = os.path.dirname(os.path.dirname(HERE))
CANDADO_GLOBAL = True  # recorre scripts/ y adapters/


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name


class SendLanzaElDespertarTest(Base):
    def enviar(self, *, en_suite):
        lanzados = []
        with mock.patch.object(gestion, "en_suite", return_value=en_suite), \
             mock.patch.object(proyectos.subprocess, "Popen",
                               side_effect=lambda argv, **kw: lanzados.append((argv, kw))), \
             mock.patch.object(inbox.al_dueno, "asistente", return_value="claude"):
            inbox.send(self.root, "PM-a", "PO", "[encargo] lanza el siguiente")
        return lanzados

    def test_send_lanza_el_despertar_de_ese_buzon(self):
        lanzados = self.enviar(en_suite=False)
        self.assertEqual([a for a, _ in lanzados], [relay.invoca("despertar", self.root, "PM-a")])
        self.assertTrue(lanzados[0][1]["start_new_session"])
        self.assertEqual([n for n in os.listdir(self.root) if n.startswith(".correo-")], [])

    def test_la_suite_no_lanza(self):
        self.assertEqual(self.enviar(en_suite=True), [])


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
        with mock.patch("core.roles.po", return_value="PO"):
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
        with mock.patch.object(gestion, "en_suite", return_value=False):
            proyectos.suelto("lanzar", self.root, lanzar=lambda a, **kw: lanzados.append((a, kw)))
        (argv, kw), = lanzados
        self.assertEqual(argv, relay.invoca("lanzar", self.root))
        self.assertTrue(kw["start_new_session"])
        # La segunda llamada debe callarse dentro de la suite: se parchea el
        # predicado, que ahora también corta sin la variable de aislamiento.
        with mock.patch.object(gestion, "en_suite", return_value=True):
            proyectos.suelto("lanzar", self.root, lanzar=lambda a, **kw: lanzados.append(a))
        self.assertEqual(len(lanzados), 1)

    def _nieto(self, listos):
        """Corre el nieto de `_detach_reap` con `select` doblado: cada valor de
        `listos` dice si hubo salida en ese plazo; devuelve el orden visto."""
        orden = []
        proc = mock.Mock()
        proc.stdout.fileno.return_value = 5
        proc.wait.side_effect = lambda: orden.append("wait")
        errores = mock.Mock()
        errores.fileno.return_value = 6
        vigia = mock.Mock(plazo_s=300, silencio=lambda: orden.append("silencio"),
                          eof=lambda: orden.append("eof"))
        so = mock.Mock(fork=mock.Mock(side_effect=[0, 0]),
                       read=mock.Mock(side_effect=lambda fd, n: orden.append("read") or (
                           b"x" if orden.count("read") == 1 else b"")),
                       sysconf=mock.Mock(return_value=8), _exit=mock.Mock(side_effect=_SalidaNieto))
        sel = mock.Mock(side_effect=[([5], [], []) if x else ([], [], []) for x in listos])
        with mock.patch.object(lanzar, "os", so), mock.patch.object(lanzar.select, "select", sel), \
                self.assertRaises(_SalidaNieto):
            lanzar._detach_reap(proc, errores, vigia)
        self.assertTrue(all(c.args[3] == 300 for c in sel.call_args_list))
        return orden

    def test_eof_del_drenador_avisa_despues_de_cosechar_al_dev(self):
        self.assertEqual(self._nieto([True, True]), ["read", "read", "wait", "eof"])

    def test_cada_plazo_callado_avisa_al_vigia_sin_leer(self):
        self.assertEqual(self._nieto([False, False, True, True]),
                         ["silencio", "silencio", "read", "read", "wait", "eof"])

    def test_el_lanzador_da_a_cada_dev_su_vigia(self):
        fuente = inspect.getsource(lanzar._launch_entry)
        self.assertIn("vigia=drenador_dev.Vigia(root, entry, harness, lambda: sid)", fuente)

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

    def test_lanzar_encadena_por_generacion_no_por_sid(self):
        # Reemplazo 1:1 del caso (None, 0), que fijaba el bug: `main` ya no
        # decide con `sid`; el relevo lo decide `consumidor.correr` (candado 6).
        fuente = inspect.getsource(lanzar.main)
        self.assertNotIn("proyectos.suelto(", fuente)
        with mock.patch.object(lanzar, "tick", return_value=None), \
             mock.patch.object(proyectos, "suelto") as suelto, mock.patch("sys.stdout"):
            self.assertEqual(lanzar.main([self.root]), 0)
        suelto.assert_not_called()


class _Harness:
    def __init__(self, turno=None, interrumpe=True):
        self.turno, self.interrumpe, self.cortes = turno, interrumpe, []

    def ultimo_turno(self, sid):
        if self.turno is None:
            raise puerto.NoSoportado("historial")
        return self.turno

    def interrumpir(self, sid):
        if not self.interrumpe:
            raise puerto.NoSoportado("interrumpir")
        self.cortes.append(sid)


class VigiaDelDrenadorTest(Base):
    AHORA = 1_800_000_000_000

    def vigia(self, h):
        self.enviados = []
        for p in (mock.patch.object(drenador_dev.inbox, "send",
                                    lambda root, to, frm, txt: self.enviados.append((to, txt))),
                  mock.patch.object(drenador_dev.roles, "po", return_value="PO"),
                  mock.patch.object(drenador_dev.al_dueno, "asistente", return_value="claude"),
                  mock.patch.object(drenador_dev.wake_nucleo, "detectar_terminados"),
                  mock.patch.object(proyectos, "suelto")):
            p.start()
            self.addCleanup(p.stop)
        self.terminados, self.suelto = drenador_dev.wake_nucleo.detectar_terminados, proyectos.suelto
        return drenador_dev.Vigia(self.root, {"pm": "PM-x", "ticket": "T-1"}, h, lambda: "ses_1",
                                  ahora_ms=lambda: self.AHORA)

    def test_callado_sin_herramienta_se_corta_una_vez_y_el_eof_bloquea(self):
        h = _Harness(turno={"herramientas": []})
        v = self.vigia(h)
        self.assertEqual(v.plazo_s, umbrales.leer(self.root)["dp_turno_sin_tokens_s"])
        v.silencio()
        v.silencio()
        self.assertEqual(h.cortes, ["ses_1"])
        self.assertEqual(self.enviados, [])
        v.eof()
        (to, texto), = self.enviados
        self.assertEqual(to, "PM-x")
        self.assertTrue(texto.startswith("[bloqueo] T-1 ses_1"), texto)
        self.terminados.assert_not_called()
        self.suelto.assert_called_once_with("lanzar", self.root)

    def test_herramienta_larga_avisa_una_vez_sin_cortar(self):
        busy = umbrales.leer(self.root)["busy_largo_min"]
        inicio = self.AHORA - (busy + 1) * umbrales.MS_POR_MIN
        iso = __import__("datetime").datetime.fromtimestamp(
            inicio / 1000, tz=__import__("datetime").timezone.utc).isoformat()
        h = _Harness(turno={"herramientas": [{"tool": "shell", "inicio": iso}]})
        v = self.vigia(h)
        v.silencio()
        v.silencio()
        self.assertEqual(h.cortes, [])
        self.assertEqual(sorted(to for to, _ in self.enviados), ["PO", "claude"])
        self.assertIn("tool shell en running", self.enviados[0][1])

    def test_herramienta_corta_no_avisa(self):
        iso = __import__("datetime").datetime.fromtimestamp(
            (self.AHORA - umbrales.MS_POR_MIN) / 1000, tz=__import__("datetime").timezone.utc).isoformat()
        v = self.vigia(_Harness(turno={"herramientas": [{"tool": "shell", "inicio": iso}]}))
        v.silencio()
        self.assertEqual(self.enviados, [])

    def test_sin_soporte_bloquea_al_tiro_y_sin_historial_no_toca(self):
        v = self.vigia(_Harness(turno={"herramientas": []}, interrumpe=False))
        v.silencio()
        (to, texto), = self.enviados
        self.assertEqual(to, "PM-x")
        self.assertIn("no soporta interrumpir", texto)
        v.eof()
        self.assertEqual(len(self.enviados), 1)
        h = _Harness(turno=None)
        v = self.vigia(h)
        v.silencio()
        self.assertEqual((h.cortes, self.enviados), ([], []))

    def test_eof_sin_corte_avisa_terminado_de_esa_sesion_sin_esperar_el_job(self):
        v = self.vigia(_Harness(turno={"herramientas": []}))
        v.eof()
        self.terminados.assert_called_once_with(
            v._h, self.root, candidatas={"ses_1"},
            sesiones=[{"id": "ses_1", "buzon": "PM-x", "ticket": "T-1"}], esperar_job=False)
        self.suelto.assert_called_once_with("lanzar", self.root)

    def test_eof_que_falla_igual_lanza_el_tick(self):
        v = self.vigia(_Harness(turno={"herramientas": []}))
        self.terminados.side_effect = RuntimeError("x")
        v.eof()
        self.suelto.assert_called_once_with("lanzar", self.root)


class StatusPorEventoTest(Base):
    def test_lanzar_sincroniza_status_antes_del_tick_y_un_fallo_no_lo_frena(self):
        for efecto in (None, RuntimeError("x")):
            orden = []
            with mock.patch.object(status, "sincronizar",
                                   side_effect=lambda gr: orden.append(("sync", gr)) or (
                                       efecto and (_ for _ in ()).throw(efecto))), \
                 mock.patch.object(lanzar, "tick", side_effect=lambda *a, **k: orden.append("tick")), \
                 mock.patch.object(proyectos, "suelto"), mock.patch("sys.stdout"), mock.patch("sys.stderr"):
                self.assertEqual(lanzar.main([self.root]), 0)
            self.assertEqual(orden, [("sync", os.path.dirname(self.root)), "tick"])


class ReapSinCorteTest(unittest.TestCase):
    def test_la_pasada_ya_no_corta_turnos_ni_avisa_busy_largo(self):
        for nombre in ("vigilar_turnos", "avisar_busy_largo", "BUSY_LARGO_MARCA", "VIGILANTE_CONTINUA"):
            self.assertFalse(hasattr(vigilar, nombre), nombre)
        fuente = inspect.getsource(vigilar.ciclo)
        self.assertNotIn("interrumpir", fuente)


class FondoUnaVezTest(Base):
    def _fondo(self, barrer=None, drenar=None):
        orden = []
        with mock.patch.dict(os.environ, {"AGENT_RELAY_DIR": self.root}), \
             mock.patch.object(barrido.proyectos, "gestiones", return_value=["/g"]), \
             mock.patch.object(barrido, "_pasada_barrido_fondo",
                               side_effect=barrer or (lambda casa: orden.append("fase 1") or ["ok"])), \
             mock.patch.object(drain, "despertar",
                               side_effect=drenar or (lambda g: orden.append("gate"))), \
             mock.patch.object(gate_cola, "drenar", side_effect=AssertionError("in-process drain")):
            return orden, barrido.barrer_fondo()

    def test_una_fase_1_y_un_drenado_en_orden(self):
        # GATE-DRAIN-FIRST: the detached drainer is woken before the sweep,
        # which alone outlives the motor's 600 s cap.
        orden, salidas = self._fondo()
        self.assertEqual(orden, ["gate", "fase 1"])
        self.assertEqual(salidas, ["gate: drenador despertado en 1", "ok"])

    def test_un_fallo_no_tumba_al_otro(self):
        _, salidas = self._fondo(barrer=RuntimeError("barrido roto"))
        self.assertEqual(salidas[-1], "fase 1: error (barrido roto)")
        self.assertTrue(salidas[0].startswith("gate: "))
        _, salidas = self._fondo(drenar=RuntimeError("gate roto"))
        self.assertEqual(salidas, ["gate: error (gate roto)", "ok"])

    def test_barrer_es_exclusivo_por_buzon(self):
        repo = os.path.join(self.root, "app")
        os.makedirs(os.path.join(repo, ".git"))
        os.makedirs(os.path.join(repo, "inbox"))
        root = os.path.join(repo, "inbox")
        with mock.patch.object(barrido, "_barrer", return_value=["barrió"]) as trabajo:
            with barrido._exclusivo(root) as mio:
                self.assertTrue(mio)
                self.assertEqual(barrido.barrer(repo), ["otro barrido en curso, se omite este"])
            trabajo.assert_not_called()
            self.assertEqual(barrido.barrer(repo), ["barrió"])

    def test_lanzar_y_reap_trabajan_sin_lider(self):
        with mock.patch.object(lanzar, "try_launch_one", return_value=None) as trabajo, \
             mock.patch.object(status, "sincronizar"), redirect_stdout(io.StringIO()):
            self.assertEqual(lanzar.main([self.root]), 0)
        trabajo.assert_called_once()
        repo = os.path.join(self.root, "app")
        os.makedirs(os.path.join(repo, ".git"))
        os.makedirs(os.path.join(repo, "inbox"))
        with mock.patch.object(wake._vigilar(), "ciclo", return_value=None) as ciclo, \
             redirect_stdout(io.StringIO()):
            self.assertEqual(wake.main(["--reap", repo]), 0)
        ciclo.assert_called_once()

    def test_sin_lider_ni_alarma_del_fondo(self):
        for modulo in ("barrido_lider.py", "alarma_fondo.py"):
            self.assertFalse(os.path.exists(os.path.join(RAIZ, "scripts", modulo)), modulo)
        fuentes = [f for patron in ("scripts/*.py", "adapters/**/*.py")
                   for f in glob.glob(os.path.join(RAIZ, patron), recursive=True)]
        for f in fuentes:
            with open(f, encoding="utf-8") as fh:
                texto = fh.read()
            for prohibido in ("barrido_lider", "ultima_pasada", "alarma_fondo", "StartInterval"):
                self.assertFalse(prohibido in texto, f"{f}: {prohibido}")
        self.assertNotIn("threading", inspect.getsource(barrido.barrer_fondo))


if __name__ == "__main__":
    unittest.main()
