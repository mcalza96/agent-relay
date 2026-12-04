#!/usr/bin/env python3
"""Candados FONDO-PLIST-AL-DIA: el plist instalado sigue a la skill que avanza.

Rojo sin el fix: `reconciliar_fondo` no existe, y `verificar` no lanza nada tras
avanzar la skill. Todo con dobles: ni `launchctl`, ni `ps`, ni procesos nuevos.
"""
import contextlib
import io
import os
import plistlib
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.projects as proyectos  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402


class ReconciliarFondoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self.agentes = os.path.join(self.tmp.name, "LaunchAgents")
        os.makedirs(self.agentes)
        self.destino = os.path.join(self.agentes,
                                    proyectos.ETIQUETA_FONDO + ".plist")
        self.llamadas = []

    def _texto(self, python="/opt/homebrew/bin/python3"):
        # El `barrido.py` por defecto es el canónico de la skill instalada:
        # `reconciliar_fondo` no recibe ese parámetro y regenera con él.
        return proyectos.texto_plist_fondo(
            python=python, casa=self.casa, path="/ruta/vieja:/otra")

    def _escribe(self, datos):
        with open(self.destino, "wb") as f:
            plistlib.dump(datos, f)

    def _datos(self):
        with open(self.destino, "rb") as f:
            return plistlib.load(f)

    # -- candado 1: el drift real (StartInterval 120) se reescribe y recarga --

    def test_plist_con_start_interval_se_reinstala_y_recarga(self):
        datos = plistlib.loads(self._texto().encode("utf-8"))
        datos["StartInterval"] = 120
        self._escribe(datos)
        with (mock.patch.dict(os.environ, {"PATH": "/path/de/quien/avanza"}),
              mock.patch.object(proyectos.sys, "executable", "/otro/python"),
              contextlib.redirect_stderr(io.StringIO())):
            resultado = proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=self.llamadas.append, casa=self.casa)
        self.assertEqual(resultado, "reinstalado")
        nuevo = self._datos()
        self.assertNotIn("StartInterval", nuevo)
        # P4: reconciliar conserva el PATH del plist, no el de quien avanza.
        self.assertEqual(nuevo["EnvironmentVariables"]["PATH"],
                         "/ruta/vieja:/otra")
        self.assertEqual(self.llamadas,
                         [["launchctl", "unload", "-w", self.destino],
                          ["launchctl", "load", "-w", self.destino]])

    # -- candado 2: texto igual no se toca, venga de otro python y otro PATH --

    def test_plist_al_dia_no_escribe_ni_llama_launchctl(self):
        texto = self._texto()
        with open(self.destino, "w", encoding="utf-8") as f:
            f.write(texto)
        antes = os.stat(self.destino).st_mtime_ns
        with (mock.patch.dict(os.environ, {"PATH": "/path/de/quien/avanza"}),
              mock.patch.object(proyectos.sys, "executable", "/otro/python"),
              mock.patch.object(proyectos.subprocess, "run",
                                side_effect=AssertionError("launchctl real"))):
            resultado = proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=self.llamadas.append, casa=self.casa)
        self.assertEqual(resultado, "al día")
        self.assertEqual(self.llamadas, [])
        self.assertEqual(os.stat(self.destino).st_mtime_ns, antes)
        with open(self.destino, encoding="utf-8") as f:
            self.assertEqual(f.read(), texto)

    def test_sin_plist_reinstala_con_el_fail_closed_intacto(self):
        with (mock.patch.dict(os.environ, {"PATH": "/path/de/quien/avanza"}),
              contextlib.redirect_stderr(io.StringIO())):
            resultado = proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=self.llamadas.append, casa=self.casa)
        self.assertEqual(resultado, "reinstalado")
        self.assertTrue(os.path.isfile(self.destino))
        self.assertEqual(self.llamadas[-1],
                         ["launchctl", "load", "-w", self.destino])

    # -- FONDO-SE-APAGA: el job se relanza solo tras salir, con exit 0 o no --

    def test_texto_plist_lleva_keep_alive_activo(self):
        datos = plistlib.loads(self._texto().encode("utf-8"))
        self.assertIs(datos.get("KeepAlive"), True)

    def test_plist_sin_keep_alive_se_reinsta_y_recarga(self):
        # Instalado = generado salvo por el KeepAlive que falta. Sin el fix no
        # hay drift, `reconciliar_fondo` dice «al día» y este test falla; con
        # el fix se reescribe, se recarga y el plist vuelve a traer KeepAlive.
        texto = self._texto()
        with open(self.destino, "w", encoding="utf-8") as f:
            f.write(texto.replace("\t<key>KeepAlive</key>\n\t<true/>\n", ""))
        with (mock.patch.dict(os.environ, {"PATH": "/path/de/quien/avanza"}),
              mock.patch.object(proyectos.sys, "executable", "/otro/python"),
              contextlib.redirect_stderr(io.StringIO())):
            resultado = proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=self.llamadas.append, casa=self.casa)
        self.assertEqual(resultado, "reinstalado")
        self.assertIs(self._datos().get("KeepAlive"), True)
        self.assertEqual(self.llamadas,
                         [["launchctl", "unload", "-w", self.destino],
                          ["launchctl", "load", "-w", self.destino]])


class EsperaPadreFondoTest(unittest.TestCase):
    """P1: si el padre es el fondo, se espera a su pasada antes del `unload`."""

    def test_espera_solo_al_padre_fondo(self):
        dormidos = []
        vivos = iter([True, True, False])

        def vivo(pid):
            self.assertEqual(pid, 42)
            return next(vivos)

        self.assertTrue(proyectos.esperar_padre_fondo(
            pid=42, padre=lambda pid: True, vivo=vivo,
            dormir=dormidos.append, reintentos=5))
        self.assertEqual(dormidos, [proyectos.ESPERA_PADRE_PASO_S] * 2)
        # Otro padre (p. ej. `relay <módulo>`): no se espera nada.
        self.assertFalse(proyectos.esperar_padre_fondo(
            pid=42, padre=lambda pid: False, vivo=lambda pid: True,
            dormir=dormidos.append))
        self.assertEqual(len(dormidos), 2)


class ReconciliarAlAvanzarTest(unittest.TestCase):
    """Candado 3: `verificar` llama al reconciliador sólo tras avanzar."""

    VIEJO = "a" * 40
    NUEVO = "f" * 40

    def _git(self, atras=1, avanza=True):
        estado = {"head": self.VIEJO}

        def git(skill, *args):
            a = list(args)
            if a == ["rev-parse", "--git-dir"]:
                return ".git"
            if a == ["rev-parse", skill_al_dia.REMOTO]:
                return self.NUEVO
            if a == ["rev-parse", "HEAD"]:
                return estado["head"]
            if a == ["rev-parse", "--abbrev-ref", "HEAD"]:
                return "main"
            if a == ["status", "--porcelain"]:
                return ""
            if a[:2] == ["rev-list", "--count"]:
                return str(atras) if a[2] == self.VIEJO + ".." + self.NUEVO else "0"
            if a[:2] == ["merge", "--ff-only"]:
                if not avanza:
                    raise ValueError("merge rechazado")
                estado["head"] = self.NUEVO
                return "ok"
            if a[:2] == ["diff", "--name-only"]:
                return ""
            raise AssertionError("git inesperado: %r" % (a,))

        return git

    def _verificar(self, reconciliar, atras=1, avanza=True):
        return skill_al_dia.verificar(
            git=self._git(atras=atras, avanza=avanza), skill="/skill-instalada",
            enviar=lambda raiz, to, texto: None, buzones=lambda raiz: [],
            raiz_buzon="/inbox", en_binario=False, reconciliar=reconciliar)

    def test_avanzar_llama_una_vez_con_el_argv_de_la_skill(self):
        argv = []
        self.assertIsNone(self._verificar(argv.append))
        self.assertEqual(len(argv), 1)
        self.assertEqual(argv[0], [sys.executable,
                                   os.path.join("/skill-instalada", "scripts",
                                                "relay.py"),
                                   "proyectos", "reconciliar"])

    def test_sin_atras_no_reconcilia(self):
        argv = []
        self.assertIsNone(self._verificar(argv.append, atras=0))
        self.assertEqual(argv, [])

    def test_si_avanzar_falla_no_reconcilia(self):
        argv = []
        mensaje = self._verificar(argv.append, avanza=False)
        self.assertIsNotNone(mensaje)
        self.assertIn("skill atrasada", mensaje)
        self.assertEqual(argv, [])

    def test_reconciliar_que_falla_no_rompe_la_accion(self):
        def falla(argv):
            raise OSError("no se pudo lanzar")

        self.assertIsNone(self._verificar(falla))


if __name__ == "__main__":
    unittest.main()
