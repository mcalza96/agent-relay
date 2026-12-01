#!/usr/bin/env python3
"""DEV-SIN-HUERFANOS: 12 casos con solo dobles (T1/T2/T3 de frontera).

Sin subprocesos, sin ``time.sleep`` real, sin procesos reales. El worktree de
dev es falso: un archivo ``.git`` con ``gitdir:`` y una ficha dentro del
gitdir. ``en_suite``, ``popen``, ``matar``, ``identidad`` y ``dormir`` son dobles.
"""
import inspect
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent
SCRIPTS = AQUI.parent
sys.path.insert(0, str(SCRIPTS))

import sweep.sweep as barrido  # noqa: E402
import core.consumer as consumidor  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import core.config as gestion  # noqa: E402
import procesos  # noqa: E402
import core.projects as proyectos  # noqa: E402
import cli.relay as relay  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


FICHA = "scrum-dev.json"


def _dev_wt(base: Path, nombre: str) -> Path:
    """Worktree de dev falso, sin git ni subprocesos."""
    wt = base / nombre
    wt.mkdir()
    gd = base / (nombre + "-gitdir")
    gd.mkdir()
    (wt / ".git").write_text("gitdir: %s\n" % gd, encoding="utf-8")
    (gd / FICHA).write_text("{}\n", encoding="utf-8")
    return wt


class DevSinHuerfanosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="dev-sin-huerfanos-")
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.root = self.base / "inbox"
        self.root.mkdir()
        self.wt = _dev_wt(self.base, "wt")
        self.relay_dev = self.wt / "scripts/cli/relay.py"
        self.relay_dev.parent.mkdir(parents=True, exist_ok=True)
        self.relay_dev.write_text("", encoding="utf-8")
        self.skill = self.base / "skill"
        (self.skill / "scripts").mkdir(parents=True)
        (self.skill / "scripts" / "relay.py").write_text("", encoding="utf-8")

    def _sin_suite(self):
        return mock.patch.object(gestion, "en_suite", return_value=False)

    def _skill(self, ruta):
        return mock.patch.dict(os.environ, {"SCRUM_SKILL": str(ruta)})

    def _log(self, nombre):
        return Path(consumidor.ruta(str(self.root), nombre, "log"))

    def _terminar(self, tabla, tabla_argv, identidad=None, matar=None):
        """Terminación con todos los dobles; ningún ps, sleep ni proceso real."""
        matados = [] if matar is None else matar
        señal = matar if matar is not None else (lambda pid, sig: matados.append(pid))
        con_id = identidad if identidad is not None else (lambda pid: "igual")
        with mock.patch.object(wake_nucleo, "_propios_y_ancestros",
                               return_value={os.getpid()}), \
             mock.patch.object(wake_nucleo.pid_vivo, "pid_vivo",
                               return_value=False):
            res = wake_nucleo.terminar_procesos_worktree(
                str(self.wt), tabla=tabla, tabla_argv=tabla_argv,
                identidad=con_id, matar=señal, dormir=lambda s: None)
        return res, matados

    def _comando(self, relay, modulo="despertar"):
        return "python3 %s %s %s PM-x" % (relay, modulo, self.root)

    # 1 -- primitive -----------------------------------------------------
    def test_1_worktree_de_dev(self):
        fn = getattr(consumidor, "worktree_de_dev", None)
        if fn is None:
            self.fail("falta consumidor.worktree_de_dev")
        self.assertEqual(fn(str(self.relay_dev)), str(self.wt))
        checkout = self.base / "checkout"
        (checkout / ".git").mkdir(parents=True)
        self.assertIsNone(fn(str(checkout / "scripts")))
        sin_ficha = self.base / "sin-ficha"
        gd = self.base / "gd-sin-ficha"
        gd.mkdir()
        sin_ficha.mkdir()
        (sin_ficha / ".git").write_text("gitdir: %s\n" % gd, encoding="utf-8")
        self.assertIsNone(fn(str(sin_ficha / "scripts")))

    # 2 -- el evento lanza el relay instalado ----------------------------
    def test_2_suelto_desde_codigo_de_dev_usa_el_relay_instalado(self):
        argv = []
        with self._sin_suite(), self._skill(self.skill), \
             mock.patch.object(relay, "ruta", return_value=self.relay_dev):
            proyectos.suelto("despertar", str(self.root), "PM-x",
                             lanzar=lambda a, **kw: argv.append(a))
        self.assertEqual(len(argv), 1, "suelto no lanzó el consumidor")
        esperado = str(self.skill / "scripts/cli/relay.py")
        self.assertEqual(argv[0][1], esperado,
                         "lanzó el relay del worktree: %s" % argv[0])
        self.assertEqual(argv[0][2:4], ["despertar", str(self.root)])

    # 3 -- sin relay instalado -------------------------------------------
    def test_3_sin_relay_instalado_o_de_dev_no_lanza(self):
        for skill in (self.base / "skill-vacia", self.wt):
            skill.mkdir(exist_ok=True)
            argv = []
            with self._sin_suite(), self._skill(skill), \
                 mock.patch.object(relay, "ruta", return_value=self.relay_dev):
                proyectos.suelto("despertar", str(self.root), "PM-x",
                                 lanzar=lambda a, **kw: argv.append(a))
            self.assertEqual(argv, [], "lanzó con skill %s" % skill)
        self.assertIn("negado: sin relay instalado",
                      self._log("despertar").read_text(encoding="utf-8"))

    # 4 -- ultima barrera en asegurar ------------------------------------
    def test_4_asegurar_no_lanza_script_de_dev(self):
        argv = ["python3", str(self.relay_dev), "despertar", str(self.root), "PM-x"]
        with self._sin_suite():
            consumidor.asegurar(
                "despertar", str(self.root), argv,
                popen=lambda *a, **kw: self.fail("asegurar lanzó código de dev"))
        self.assertIn("negado: código de worktree de dev",
                      self._log("despertar").read_text(encoding="utf-8"))

    # 5 -- correr --------------------------------------------------------
    def test_5_correr_rechaza_codigo_de_dev_y_corre_fuera(self):
        trabajos, relanzos = [], []
        with self._sin_suite(), \
             mock.patch.object(consumidor, "_CODIGO", str(self.relay_dev)):
            consumidor.correr("despertar", str(self.root),
                              lambda: trabajos.append(1),
                              relanzar=lambda: relanzos.append(1))
        self.assertEqual(trabajos, [])
        self.assertEqual(relanzos, [])
        self.assertIn("negado: código de worktree de dev",
                      self._log("despertar").read_text(encoding="utf-8"))

        fuera = self.base / "fuera"
        fuera.mkdir()
        trabajos2, relanzos2 = [], []
        with mock.patch.object(consumidor, "_CODIGO", str(fuera / "cli/relay.py")):
            consumidor.correr("despertar", str(self.root),
                              lambda: trabajos2.append(1) or True,
                              relanzar=lambda: relanzos2.append(1))
        self.assertEqual(trabajos2, [1])
        self.assertEqual(relanzos2, [1])

    # 6 -- entry points ---------------------------------------------------
    def test_6_main_de_consumidores_con_codigo_de_dev_no_trabaja(self):
        (self.root / "PM-x.md").write_text("# PM-x\n", encoding="utf-8")
        with self._sin_suite(), \
             mock.patch.object(consumidor, "_CODIGO", str(self.relay_dev)):
            with mock.patch.object(despertar, "esperar_y_despertar",
                                   side_effect=AssertionError("despertó")):
                self.assertEqual(despertar.main([str(self.root), "PM-x"]), 0)
            with mock.patch.object(barrido, "barrer_fondo",
                                   side_effect=AssertionError("barrió")), \
                 mock.patch.object(barrido.os, "getcwd",
                                   return_value=str(self.base)):
                self.assertEqual(barrido.main(["--fondo"]), 0)

    # 7 -- suite ----------------------------------------------------------
    def test_7_bajo_suite_negar_desde_dev_es_none(self):
        fn = getattr(consumidor, "negar_desde_dev", None)
        if fn is None:
            self.fail("falta consumidor.negar_desde_dev")
        with mock.patch.object(consumidor, "_CODIGO", str(self.relay_dev)), \
             mock.patch.object(gestion, "en_suite", return_value=True):
            self.assertIsNone(fn("despertar", str(self.root)))

    # 8 -- script dentro del worktree ------------------------------------
    def test_8_termina_por_script_con_cwd_fuera(self):
        tabla = {1001: str(self.base / "fuera")}
        tabla_argv = {1001: (1, self._comando(self.relay_dev))}
        res, matados = self._terminar(tabla, tabla_argv)
        self.assertIn(1001, matados, res)
        self.assertIn(1001, res["terminados"], res)

    # 9 -- argumento posterior -------------------------------------------
    def test_9_argumento_posterior_y_skill_no_cuentan(self):
        comandos = (
            "python3 %s dev_worktree entregar %s" % (
                self.skill / "scripts/cli/relay.py", self.wt),
            self._comando(self.skill / "scripts/cli/relay.py"),
        )
        for comando in comandos:
            tabla = {1002: str(self.base / "fuera")}
            tabla_argv = {1002: (1, comando)}
            res, matados = self._terminar(tabla, tabla_argv)
            self.assertEqual(matados, [], comando)
            self.assertEqual(res["terminados"], [], comando)

    # 10 -- identidad -----------------------------------------------------
    def test_10_identidad_cambiada_no_envia_senal(self):
        estado = {"n": 0}

        def identidad(pid):
            estado["n"] += 1
            return "antes" if estado["n"] == 1 else "despues"

        tabla = {1003: str(self.base / "fuera")}
        tabla_argv = {1003: (1, self._comando(self.relay_dev))}
        res, matados = self._terminar(tabla, tabla_argv, identidad=identidad)
        self.assertEqual(matados, [], res)
        self.assertTrue(any("identidad cambió" in f for f in res["fallos"]), res)

    # 11 -- dos pasadas ---------------------------------------------------
    def test_11_sucesor_en_segunda_pasada_y_tope_de_dos(self):
        tabla = {1004: str(self.base / "fuera")}
        tabla_argv = {1004: (1, self._comando(self.relay_dev))}
        matados = []

        def matar(pid, sig):
            matados.append(pid)
            if pid in (1004, 1005):
                siguiente = 1005 if pid == 1004 else 1006
                tabla_argv[siguiente] = (1, self._comando(self.relay_dev))

        res, _ = self._terminar(tabla, tabla_argv, matar=matar)
        self.assertEqual(matados, [1004, 1005], res)
        self.assertEqual(res["terminados"], [1004, 1005], res)

    # 12 -- estático ------------------------------------------------------
    def test_12_suelto_no_llama_a_relay_invoca(self):
        self.assertNotIn("relay.invoca(", inspect.getsource(proyectos.suelto))


if __name__ == "__main__":
    unittest.main()
