#!/usr/bin/env python3
"""Candados de FONDO-UNICO fase 1: un job por máquina para todos los proyectos.

- Registro en `~/.agent-relay/proyectos.toml` (repo y gestión); instalar es registrar.
- El job único barre todos los registrados; sin liderazgo, no hay doble barrido.
- Proyecto registrado sin barrido en N vueltas sale en `check` (vía `revisar_fondo`).
- Dos jobs de fondo cargados a la vez es rojo.
- Cadencias intactas: 120 s del barrido, tope global = `gate_concurrencia` (2).
"""
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import proyectos  # noqa: E402
import umbrales  # noqa: E402


class RegistroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(os.path.join(self.casa, ".git"))

    def tearDown(self):
        self.tmp.cleanup()

    def test_registrar_lista_quitar(self):
        repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(repo, ".git"))
        self.assertEqual(proyectos.registrar(repo, "/tmp/ges", casa=self.casa), repo)
        self.assertEqual(proyectos.lista(casa=self.casa),
                         [{"repo": repo,
                           "gestion": os.path.realpath("/tmp/ges")}])
        # Idempotente: registrar dos veces no duplica.
        proyectos.registrar(repo, "/tmp/ges", casa=self.casa)
        self.assertEqual(len(proyectos.lista(casa=self.casa)), 1)
        self.assertTrue(proyectos.quitar(repo, casa=self.casa))
        self.assertEqual(proyectos.lista(casa=self.casa), [])
        self.assertFalse(proyectos.quitar(repo, casa=self.casa))


class JobUnicoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        self.casa = os.path.join(self.tmp.name, "casa")

    def tearDown(self):
        self.tmp.cleanup()

    def test_plist_fondo_cadencia_y_entrada(self):
        import plistlib
        texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3",
                                            barrido_py="/skill/scripts/barrido.py",
                                            casa="/home/otra")
        datos = plistlib.loads(texto.encode("utf-8"))
        self.assertEqual(datos["Label"], "cl.jitdata.relay.fondo")
        self.assertEqual(datos["StartInterval"], umbrales.barrido_intervalo_s)
        self.assertEqual(datos["StartInterval"], 120)
        self.assertEqual(datos["ProgramArguments"][-1], "--fondo")
        self.assertEqual(datos["ProgramArguments"][-2], "/skill/scripts/barrido.py")

    def test_instalar_para_registra_y_saca_legacies(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        os.makedirs(agentes)
        viejo = os.path.join(agentes, "cl.jitdata.proj.sweep.plist")
        with open(viejo, "w") as f:
            f.write("legacy")
        llamadas = []
        destino = proyectos.instalar_para(self.repo, agentes=agentes,
                                          ejecuta=llamadas.append, casa=self.casa)
        self.assertEqual(destino,
                         os.path.join(agentes, "cl.jitdata.relay.fondo.plist"))
        self.assertFalse(os.path.exists(viejo))
        self.assertIn(["launchctl", "unload", "-w", viejo], llamadas)
        self.assertEqual(llamadas[-2:],
                         [["launchctl", "unload", "-w", destino],
                          ["launchctl", "load", "-w", destino]])
        self.assertIn(self.repo, proyectos.leer(casa=self.casa))

    def test_cadencias_y_tope_intactos(self):
        import gate_cola
        self.assertEqual(umbrales.barrido_intervalo_s, 120)
        self.assertEqual(umbrales.gate_concurrencia, 2)
        # El tope global arranca con el valor actual: nadie lo redefine.
        self.assertEqual(gate_cola._concurrencia(), 2)


class FondoBarreTodosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = os.path.join(self.tmp.name, "lider")
        os.makedirs(self.dir)
        self._viejos = {k: os.environ.get(k) for k in
                        ("AGENT_RELAY_DIR", "AGENT_RELAY_BARRIDO_DIR")}
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")
        os.environ["AGENT_RELAY_BARRIDO_DIR"] = self.dir
        self.repos = []
        for nombre in ("a", "b"):
            repo = os.path.realpath(os.path.join(self.tmp.name, nombre))
            os.makedirs(os.path.join(repo, ".git"))
            proyectos.registrar(repo, os.path.join(self.tmp.name, "ges-" + nombre))
            self.repos.append(repo)

    def tearDown(self):
        for k, v in self._viejos.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        self.tmp.cleanup()

    def test_fondo_barre_cada_registrado_y_marca(self):
        barridos = []
        with mock.patch.object(barrido, "barrer",
                               side_effect=lambda r: barridos.append(r) or []):
            salidas = barrido.barrer_fondo()
        self.assertEqual(sorted(barridos), sorted(self.repos))
        self.assertEqual(len(salidas), 2)
        turno = proyectos.turno_actual()
        self.assertGreaterEqual(turno, 1)
        self.assertEqual(proyectos.sin_barrido(turno=turno), [])

    def test_fondo_salta_repo_inexistente(self):
        proyectos.registrar("/no/existe/fuera", "/tmp/ges")
        with mock.patch.object(barrido, "barrer", return_value=[]):
            salidas = barrido.barrer_fondo()
        self.assertTrue(any("se salta" in s for s in salidas))

    def test_fondo_sigue_con_el_resto_si_un_proyecto_falla(self):
        with mock.patch.object(barrido, "barrer",
                               side_effect=[SystemExit("sin buzon"), ["woke x"]]):
            salidas = barrido.barrer_fondo()
        self.assertTrue(any("error" in s for s in salidas))
        self.assertTrue(any("woke x" in s for s in salidas))

    def test_fondo_anota_hizo_por_proyecto_m204(self):
        import json
        for repo in self.repos:
            ges = repo + "-ges"
            os.makedirs(os.path.join(ges, "inbox", ".sesiones"), exist_ok=True)
            with open(os.path.join(repo, ".scrum.toml"), "w",
                      encoding="utf-8") as f:
                f.write(f'gestion = "{ges}"\n')
        with mock.patch.object(barrido, "barrer", return_value=[]):
            barrido.barrer_fondo()
        for repo in self.repos:
            destino = os.path.join(repo + "-ges", ".sesiones",
                                   "costo-fondo.jsonl")
            with open(destino, encoding="utf-8") as f:
                filas = [json.loads(l) for l in f if l.strip()]
            self.assertTrue(any(g.get("tarea") == "sweep"
                                and str(g.get("resultado", "")).startswith("hizo")
                                for g in filas), destino)

    def test_sin_lider_no_barre_dos_veces(self):
        with (mock.patch.object(barrido_lider, "soy_lider_fondo", return_value=False),
              mock.patch.object(barrido, "barrer") as barre):
            self.assertEqual(barrido.barrer_fondo(),
                             ["no es líder del fondo, se omite esta vuelta"])
        barre.assert_not_called()

    def test_lider_fondo_uno_solo(self):
        self.assertTrue(barrido_lider.soy_lider_fondo(yo=111, ahora=1000.0,
                                                     es_vivo=lambda p: True))
        self.assertFalse(barrido_lider.soy_lider_fondo(yo=222, ahora=1001.0,
                                                      es_vivo=lambda p: True))


class SweepMarcaFondoTest(unittest.TestCase):
    """`--sweep` cuenta como barrido para el candado (sea job único o a mano)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox", ".lanzar"))
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "gestion"\n')
        with open(os.path.join(self.repo, "gestion", "inbox", ".lanzar", "log"), "w") as f:
            f.write("{}")
        self._viejo = os.environ.get("AGENT_RELAY_DIR")
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")

    def tearDown(self):
        if self._viejo is None:
            os.environ.pop("AGENT_RELAY_DIR", None)
        else:
            os.environ["AGENT_RELAY_DIR"] = self._viejo
        self.tmp.cleanup()

    def test_sweep_completo_marca_el_proyecto(self):
        import wake
        import inbox
        with (mock.patch.object(inbox, "main", return_value=0),
              mock.patch.object(wake, "sweep", return_value=[]),
              mock.patch.object(wake, "reap", return_value=[]),
              mock.patch.object(wake.archivar, "archive", return_value=[])):
            with open(os.devnull, "w") as nulo, mock.patch("sys.stdout", nulo):
                self.assertEqual(wake.sweep_completo(self.repo), [])
        self.assertEqual(proyectos.sin_barrido([self.repo], turno=proyectos.turno_actual()), [])


class CandadosCheckTest(unittest.TestCase):
    def test_sin_barrido_en_n_vueltas_es_flag(self):
        lineas, flags = proyectos.revisar_fondo(
            registrados=["/r/uno"], turno=10, n=3,
            etiquetas=["cl.jitdata.relay.fondo"], casa="/no/existe")
        self.assertEqual(lineas, [])
        self.assertEqual(len(flags), 1)
        self.assertIn("/r/uno", flags[0])
        self.assertIn("3", flags[0])

    def test_al_dia_no_es_flag(self):
        with tempfile.TemporaryDirectory() as casa:
            proyectos.registrar("/r/uno", "/g", casa=casa)
            turno = proyectos.avanzar_turno(casa=casa)
            proyectos.marcar("/r/uno", turno=turno, casa=casa)
            lineas, flags = proyectos.revisar_fondo(
                turno=turno, etiquetas=["cl.jitdata.relay.fondo"], casa=casa)
        self.assertEqual(flags, [])
        self.assertEqual(lineas, ["fondo: un job, todos los registrados barridos"])

    def test_dos_jobs_cargados_es_rojo(self):
        self.assertTrue(proyectos.duplicado(
            ["cl.jitdata.relay.fondo", "cl.jitdata.costos.sweep"]))
        self.assertTrue(proyectos.duplicado(
            ["cl.jitdata.agent-relay.sweep", "cl.jitdata.portafolio.sweep"]))
        self.assertFalse(proyectos.duplicado(["cl.jitdata.relay.fondo"]))
        self.assertFalse(proyectos.duplicado([]))

    def test_revisar_fondo_avisa_duplicado(self):
        with tempfile.TemporaryDirectory() as casa:
            _l, flags = proyectos.revisar_fondo(
                registrados=[], turno=0, casa=casa,
                etiquetas=["cl.jitdata.relay.fondo", "cl.jitdata.costos.sweep"])
        self.assertEqual(len(flags), 1)
        self.assertIn("duplicado", flags[0])


if __name__ == "__main__":
    unittest.main()
