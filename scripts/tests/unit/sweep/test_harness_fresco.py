#!/usr/bin/env python3
"""HARNESS-FRESCO: ningún servicio de harness corre código viejo de la skill.

Candados deterministas: reloj, tabla de procesos, lector, envío y log inyectados.
Obsoleto = el hash del contenido cambió para el mismo pid (dueño: «sí al hash»).
Ningún test lanza `ps`, reinicia un servicio real ni corre la suite completa.
"""
import datetime
import os
import sys
import tempfile
import types
import unittest
from unittest import mock

_HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_SCRIPTS = os.path.dirname(_HERE)
_ADAPTERS = os.path.abspath(os.path.join(_HERE, "../../adapters"))

import sweep.sweep as barrido  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.projects as proyectos  # noqa: E402
import wakeup.fresh_service as servicio_fresco  # noqa: E402
import sweep.watch as vigilar  # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 17, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


class FrescoBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self.archivo = os.path.join(self.tmp.name, "inbox.js")
        self.reinicios, self.avisos, self.lineas = [], [], []
        self.pid = 4242
        self.puerto_mod = types.SimpleNamespace(
            servicio=lambda tabla=None: (self.pid, [self.archivo]),
            reiniciar_servicio=lambda **kw: self.reinicios.append("reiniciado"))
        self.h = types.SimpleNamespace(activas=lambda root, entradas: self.vivos)
        self.vivos = []
        self._viejos = {k: os.environ.get(k) for k in ("AGENT_RELAY_DIR",)}
        os.environ["AGENT_RELAY_DIR"] = self.casa
        self.addCleanup(self._restaurar)

    def _restaurar(self):
        for k, v in self._viejos.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v

    def _pasar(self, contenido, **kw):
        opciones = dict(ahora=AHORA, leer=lambda ruta: contenido, entradas=[],
                        enviar=lambda root, to, sender, texto: self.avisos.append((to, sender, texto)),
                        registrar=lambda root, pm, que: self.lineas.append((pm, que)),
                        casa=self.casa)
        opciones.update(kw)
        return servicio_fresco.revision_servicio(self.root, "opencode", self.puerto_mod, self.h, **opciones)

    def _cambia(self, **kw):
        """El pid se ve con v1 (fija la huella) y luego la skill cambia a v2."""
        self.assertEqual(self._pasar(b"v1", **kw), [])
        return self._pasar(b"v2", **kw)


class CandadoTresCasosTest(FrescoBase):
    def test_contenido_cambiado_con_cero_devs_reinicia_una_vez_y_anota(self):
        self.assertEqual(self._cambia(),
                         ["opencode: servicio 4242 obsoleto sin devs vivos: reiniciado"])
        self.assertEqual(self.reinicios, ["reiniciado"])
        self.assertEqual(len(self.lineas), 1)
        self.assertIn("reiniciado", self.lineas[0][1])
        self.assertEqual(servicio_fresco.alarma_servicio(casa=self.casa), [])
        self.assertEqual(self.avisos, [])

    def test_contenido_cambiado_con_un_dev_no_reinicia_y_check_alarma(self):
        self.vivos = [{"id": "pedido-1"}]
        salida = self._cambia()
        self.assertEqual(salida,
                         ["opencode: servicio 4242 obsoleto con 1 devs vivos: sin reinicio"])
        self.assertEqual(self.reinicios, [])
        self.assertTrue(all("reiniciado" not in q for _, q in self.lineas))
        flags = servicio_fresco.alarma_servicio(casa=self.casa)
        self.assertEqual(len(flags), 1)
        self.assertIn("sin reinicio", flags[0])
        self.assertIn(flags[0], inbox.check(self.root, 4, today=AHORA))
        self.assertEqual(len(self.avisos), 1)
        self.assertEqual(self.avisos[0][0], "PO")
        # La alarma no se reinicia sola: se reintenta en la pasada siguiente.
        self._pasar(b"v2")
        self.assertEqual(self.reinicios, [])
        self.assertEqual(len(self.avisos), 1)  # un solo aviso por episodio

    def test_contenido_igual_no_hace_nada(self):
        self.assertEqual(self._pasar(b"v1"), [])
        self.assertEqual(self._pasar(b"v1"), [])
        self.assertEqual(self.reinicios, [])
        self.assertEqual(self.lineas, [])
        self.assertEqual(self.avisos, [])
        self.assertEqual(servicio_fresco.alarma_servicio(casa=self.casa), [])
        self.assertEqual(inbox.check(self.root, 4, today=AHORA), [])

    def test_la_alarma_se_cierra_cuando_el_servicio_ya_no_esta_obsoleto(self):
        self.vivos = [{"id": "pedido-1"}]
        self._cambia()
        self.assertEqual(len(servicio_fresco.alarma_servicio(casa=self.casa)), 1)
        self.vivos, self.pid = [], 4343  # otro arranque: carga el código nuevo
        self._pasar(b"v2")
        self.assertEqual(servicio_fresco.alarma_servicio(casa=self.casa), [])
        self.assertEqual(self.reinicios, [])  # ya fresco: nada que reiniciar

    def test_duda_en_el_cupo_cuenta_como_dev_vivo(self):
        self.h.activas = lambda root, entradas: (_ for _ in ()).throw(RuntimeError("sin cupo"))
        self._cambia()
        self.assertEqual(self.reinicios, [])
        self.assertEqual(len(servicio_fresco.alarma_servicio(casa=self.casa)), 1)


class CapacidadOpcionalTest(FrescoBase):
    def test_adapter_sin_servicio_no_declara_nada(self):
        base = puerto.Harness(self.root)
        self.assertIsNone(base.servicio())
        self.assertFalse(base.reiniciar_servicio())
        salida = servicio_fresco.revision_servicio(self.root, "sin-servicio", types.SimpleNamespace(),
                                        base, ahora=AHORA, casa=self.casa)
        self.assertEqual(salida, [])
        self.assertEqual(self.reinicios, [])

    def test_pid_nuevo_fija_su_huella_y_no_es_obsoleto(self):
        self.assertEqual(self._pasar(b"v1"), [])
        self.pid = 4343
        self.assertEqual(self._pasar(b"v2"), [])
        self.assertEqual(self.reinicios, [])

    def test_mtime_no_decide_solo_el_contenido(self):
        with open(self.archivo, "wb") as f:
            f.write(b"igual")
        real = dict(leer=None, tabla=["4242 1 opencode-real serve --service"])  # lee el disco
        self.assertEqual(self._pasar(None, **real), [])
        os.utime(self.archivo, (AHORA.timestamp() + 999, AHORA.timestamp() + 999))
        self.assertEqual(self._pasar(None, **real), [])
        with open(self.archivo, "wb") as f:
            f.write(b"otro")
        self.assertIn("reiniciado", self._pasar(None, **real)[0])

    def test_reinicio_fallido_no_escribe_reiniciado_ni_cierra_alarma(self):
        self.puerto_mod.reiniciar_servicio = lambda **kw: (_ for _ in ()).throw(RuntimeError("no mató"))
        salida = self._cambia()
        self.assertIn("reinicio falló", salida[0])
        self.assertIn("falló", self.lineas[0][1])
        self.assertEqual(len(servicio_fresco.alarma_servicio(casa=self.casa)), 1)


class AdapterOpencodeTest(FrescoBase):
    def _modulo(self):
        return puerto.cargar(_ADAPTERS, "opencode")

    def test_servicio_declara_pid_y_archivos_desde_la_tabla_inyectada(self):
        modulo = self._modulo()
        self.assertTrue(callable(modulo.servicio))
        self.assertTrue(callable(modulo.reiniciar_servicio))
        lineas = ["1234 1 /usr/bin/bash", "4242 1 /usr/bin/opencode-real serve --service --port 4096"]
        pid, archivos = modulo.servicio(tabla=lineas)
        self.assertEqual(pid, 4242)
        self.assertTrue(any(a.endswith("inbox.js") for a in archivos))
        self.assertTrue(any(os.sep + "lib" + os.sep in a and a.endswith(".js") for a in archivos))
        self.assertIsNone(modulo.servicio(tabla=["1234 1 /usr/bin/bash"]))

    def test_reiniciar_servicio_usa_opencode_service_restart(self):
        modulo = self._modulo()
        comandos = []
        self.assertTrue(modulo.reiniciar_servicio(
            binario="/fake/opencode",
            ejecutar=lambda cmd: (comandos.append(cmd), (0, ""))[1]))
        self.assertEqual(comandos, [["/fake/opencode", "service", "restart"]])
        with self.assertRaises(RuntimeError):
            modulo.reiniciar_servicio(binario="/fake/opencode",
                                      ejecutar=lambda cmd: (1, "rc=1"))


class BarridoUnaPasadaTest(FrescoBase):
    def test_barrer_preguna_el_servicio_una_vez_por_harness_con_reloj_inyectado(self):
        registros = {"PM-a": {"id": "a", "harness": "opencode"}}
        vistos = []
        parches = [
            mock.patch.object(barrido.wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(barrido.wake_nucleo, "mailbox_root", return_value=self.root),
            mock.patch.object(pm_sessions, "registry", return_value=registros),
            mock.patch.object(inbox, "messages", return_value=[]),
            mock.patch.object(inbox, "pause", return_value=None),
            mock.patch.object(barrido.harness, "cargar",
                              return_value=types.SimpleNamespace(crear=lambda r: object())),
            mock.patch.object(vigilar, "ciclo"),
            mock.patch.object(servicio_fresco, "revision_servicio",
                              side_effect=lambda *a, **kw: vistos.append(kw) or []),
        ]
        for p in parches:
            p.start()
            self.addCleanup(p.stop)
        barrido.barrer("/repo", ahora=AHORA, tabla=["4242 1 opencode-real serve --service"])
        self.assertEqual(len(vistos), 1)
        self.assertEqual(vistos[0]["ahora"], AHORA)
        self.assertEqual(vistos[0]["tabla"], ["4242 1 opencode-real serve --service"])


if __name__ == "__main__":
    unittest.main()
