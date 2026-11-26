#!/usr/bin/env python3
"""Candados de FONDO-UNICO: un job por máquina para todos los proyectos.

Fase 1: registro en `~/.agent-relay/proyectos.toml`, el job único barre todos,
sin liderazgo no hay doble barrido, sin barrido en N vueltas sale en `check`,
dos jobs cargados es rojo, cadencias intactas (120 s, tope `gate_concurrencia`).

Fase 2: el fondo drena el gate de cada gestión registrada en el mismo proceso
(sin workers), con un solo tope global aunque haya varias gestiones.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
sys.path.insert(0, HERE)
import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import despertar  # noqa: E402
import gate_cola  # noqa: E402
import proyectos  # noqa: E402
import umbrales  # noqa: E402
from integracion import integracion  # noqa: E402

INBOX_JS = os.path.realpath(os.path.join(HERE, "../../adapters/opencode/inbox.js"))
TIENE_NODE = shutil.which("node") is not None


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
        # Fase 2: una línea por proyecto más la del gate drenado en la vuelta.
        self.assertEqual(len([s for s in salidas if not s.startswith("gate:")]), 2)
        self.assertTrue(any(s.startswith("gate:") for s in salidas))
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

    def test_pasada_del_nucleo_marca_el_proyecto(self):
        # Antes `wake.sweep_completo`; ahora el check+archivo viven en barrido.
        import inbox
        root = os.path.join(self.repo, "gestion", "inbox")
        with (mock.patch.object(inbox, "main", return_value=0),
              mock.patch.object(barrido.archivar, "archive", return_value=[])):
            with open(os.devnull, "w") as nulo, mock.patch("sys.stdout", nulo):
                self.assertEqual(barrido.check_y_archivar(self.repo, root), [])
        self.assertEqual(proyectos.sin_barrido([self.repo], turno=proyectos.turno_actual()), [])

    def test_marcar_barrido_cuenta_para_el_candado(self):
        # El bloque movido al nucleo marca igual que lo hacia el adapter.
        barrido.marcar_barrido(self.repo)
        self.assertEqual(proyectos.sin_barrido([self.repo], turno=proyectos.turno_actual()), [])

    def test_marcar_barrido_es_best_effort(self):
        # Un error al escribir el estado nunca tumba el barrido.
        with mock.patch.object(barrido.proyectos, "marcar", side_effect=OSError("roto")):
            self.assertIsNone(barrido.marcar_barrido(self.repo))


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


class DrenajeGateFondoTest(unittest.TestCase):
    """Fase 2: el fondo drena el gate de cada gestión, sin workers, tope global."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir_lider = os.path.join(self.tmp.name, "lider")
        os.makedirs(self.dir_lider)
        self._viejos = {k: os.environ.get(k) for k in
                        ("AGENT_RELAY_DIR", "AGENT_RELAY_BARRIDO_DIR",
                         gate_cola.TURNOS_DIR_ENV)}
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")
        os.environ["AGENT_RELAY_BARRIDO_DIR"] = self.dir_lider
        os.environ[gate_cola.TURNOS_DIR_ENV] = os.path.join(self.tmp.name, "turnos")
        self.repos, self.gestiones = [], []
        for nombre in ("a", "b"):
            repo = os.path.realpath(os.path.join(self.tmp.name, "repo-" + nombre))
            ges = os.path.realpath(os.path.join(self.tmp.name, "ges-" + nombre))
            os.makedirs(os.path.join(repo, ".git"))
            os.makedirs(os.path.join(ges, "inbox", ".sesiones"))
            with open(os.path.join(repo, ".scrum.toml"), "w",
                      encoding="utf-8") as f:
                f.write(f'gestion = "{ges}"\n')
            proyectos.registrar(repo, ges)
            self.repos.append(repo)
            self.gestiones.append(ges)
        # La suite corre en un hijo; en el unitario se dobla el lanzador y se
        # desactiva el drenaje desacoplado que dispara `encolar`.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def tearDown(self):
        for k, v in self._viejos.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        self.tmp.cleanup()

    def _encolar(self, i, n):
        return gate_cola.encolar(
            self.repos[i], sha=("g%dn%d" % (i, n)).ljust(40, "x"),
            tipo="entrega", etapa="entrega")

    def test_fondo_drena_cada_gestion_registrada(self):
        with (mock.patch.object(barrido, "barrer", return_value=[]),
              mock.patch.object(gate_cola, "drenar",
                                wraps=gate_cola.drenar) as drena):
            salidas = barrido.barrer_fondo()
        self.assertEqual(sorted(drena.call_args[0][0]), sorted(self.gestiones))
        self.assertTrue(any("gate:" in s for s in salidas))

    def test_barrido_ya_no_lanza_worker_por_gestion(self):
        import inspect
        self.assertNotIn("asegurar", inspect.getsource(barrido.barrer))
        self.assertNotIn("asegurar", inspect.getsource(barrido.barrer_fondo))

    def test_tope_global_entre_gestiones(self):
        for i in range(len(self.gestiones)):
            for n in range(2):
                self._encolar(i, n)
        pico = [0]
        activos = [0]
        cerrojo = threading.Lock()

        def falso(pedido):
            with cerrojo:
                activos[0] += 1
                pico[0] = max(pico[0], activos[0])
            try:
                time.sleep(0.02)
                return "ok", ""
            finally:
                with cerrojo:
                    activos[0] -= 1

        with (mock.patch.object(barrido, "barrer", return_value=[]),
              mock.patch.object(gate_cola, "_ejecutar", side_effect=falso)):
            barrido.barrer_fondo()
        self.assertGreater(pico[0], 0)
        self.assertLessEqual(pico[0], umbrales.gate_concurrencia)
        for ges in self.gestiones:
            self.assertEqual([p["estado"] for p in gate_cola._leer(ges)],
                             ["ok", "ok"])


class PluginSoloMarcaTest(unittest.TestCase):
    """Fase 3: el plugin escribe una marca; ni un Python por escritura de buzón."""

    def _js(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            return f.read()

    def test_wake_solo_escribe_la_marca(self):
        src = self._js()
        cuerpo = src[src.find("function wake("):src.find("function run(")]
        self.assertIn("debeDespertar(root(), m[1])", cuerpo)
        self.assertIn("marcarCorreo(root(), m[1])", cuerpo)
        for prohibido in ("spawn(", "relayCmdPara(", "execFileSync("):
            self.assertNotIn(prohibido, cuerpo)

    def test_marcar_correo_no_lanza_nada(self):
        src = self._js()
        cuerpo = src[src.find("export function marcarCorreo("):
                     src.find("export function createInbox(")]
        self.assertIn("writeFileSync", cuerpo)
        for prohibido in ("spawn(", "execFileSync(", "python3", "relayCmdPara("):
            self.assertNotIn(prohibido, cuerpo)

    def test_despertar_por_intervalo_sigue_intacto(self):
        src = self._js()
        # PLUGIN-NO-LANZA: el intervalo ya no lanza el núcleo (lo hace el fondo);
        # sigue el reap hasta REAP-EN-FONDO y el despertar por mensaje.
        self.assertNotIn('run("python3", LANZAR', src)
        self.assertIn('relayCmdPara(PROJECT, RELAY, "despertar", "--reap"', src)
        self.assertIn("setInterval(() => {", src)


@integracion
@unittest.skipUnless(TIENE_NODE, "sin node: no se prueba el doble de spawn")
class PluginMarcaSpawnTest(unittest.TestCase):
    """Doble de `spawn`: una escritura de buzón cuenta 0 Python nuevos."""

    def setUp(self):
        from pathlib import Path
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.ges = os.path.join(self.tmp.name, "ges")
        self.root = os.path.join(self.ges, "inbox")
        os.makedirs(self.root)
        self._viejo = os.environ.get("GESTION")
        os.environ["GESTION"] = self.ges
        self.addCleanup(self._restaurar)
        self._url = lambda p: Path(p).as_uri()

    def _restaurar(self):
        if self._viejo is None:
            os.environ.pop("GESTION", None)
        else:
            os.environ["GESTION"] = self._viejo

    def _modulo_doblado(self, nombre):
        with open(INBOX_JS, encoding="utf-8") as f:
            src = f.read()
        doble = (
            'import { execFileSync } from "node:child_process";\n'
            'const spawn = (...a) => { (globalThis.__spawns ||= []).push(a); '
            'return { unref() {} }; };'
        )
        self.assertIn('import { execFileSync, spawn } from "node:child_process";', src)
        src = src.replace('import { execFileSync, spawn } from "node:child_process";', doble)
        src = src.replace('from "../lib/gestion.js"',
                          "from %r" % self._url(os.path.realpath(
                              os.path.join(HERE, "../../adapters/lib/gestion.js"))))
        src = src.replace('from "../lib/relay.js"',
                          "from %r" % self._url(os.path.realpath(
                              os.path.join(HERE, "../../adapters/lib/relay.js"))))
        # `wake` vive en el closure de createInbox: se expone en el objeto que
        # devuelve, en la copia temporal (producción no cambia).
        self.assertIn('return {\n  id: "scrum-kanban-agents.inbox",', src)
        src = src.replace('return {\n  id: "scrum-kanban-agents.inbox",',
                          'return {\n  wake,\n  id: "scrum-kanban-agents.inbox",')
        # Reloj inyectado SOLO en la copia: el debounce de 2 s de producción
        # se vuelve parámetro. La regla (debeDespertar/marcarCorreo) no cambia.
        self.assertIn("  }, 2000));", src)
        src = src.replace("  }, 2000));",
                          "  }, globalThis.__WAKE_DEBOUNCE_MS ?? 2000));")
        # Evento: la copia avisa cuando el callback terminó, sin dormir 2,2 s.
        self.assertIn("timers.delete(m[1]);", src)
        src = src.replace("timers.delete(m[1]);",
                          "timers.delete(m[1]); globalThis.__wakeListo = true;")
        ruta = os.path.join(self.tmp.name, nombre)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(src)
        return ruta

    def _correr(self, modulo, buzon):
        script = (
            "globalThis.__WAKE_DEBOUNCE_MS = 0;\n"
            "const m = await import(%r);\n"
            "m.default.wake(%r);\n"
            "const fin = Date.now() + 500;\n"
            "while (!globalThis.__wakeListo && Date.now() < fin) "
            "await new Promise(r => setTimeout(r, 1));\n"
            "if (!globalThis.__wakeListo) { console.error('wake no corrio en el tope de 500 ms'); process.exit(2); }\n"
            "console.log(JSON.stringify({ spawns: (globalThis.__spawns || []).length }));\n"
        ) % (modulo, buzon + ".md")
        done = subprocess.run(["node", "--input-type=module", "-e", script],
                              capture_output=True, text=True, timeout=30)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_escritura_con_sesion_y_no_leidos_no_crea_procesos(self):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-a": {"harness": "opencode", "id": "ses-a"}}, f)
        with open(os.path.join(self.root, "PM-a.md"), "a", encoding="utf-8") as f:
            f.write("| M-1 | PO | ahora | [aviso] hola | unread |\n")
        self.assertEqual(self._correr(self._modulo_doblado("doble.mjs"), "PM-a"),
                         {"spawns": 0})
        marca = os.path.join(self.root, ".correo-PM-a")
        self.assertTrue(os.path.isfile(marca), "wake no escribió la marca")
        with open(marca, encoding="utf-8") as f:
            self.assertEqual(json.load(f)["buzon"], "PM-a")

    def test_escritura_sin_sesion_no_marca_ni_lanza(self):
        with open(os.path.join(self.root, "PM-nadie.md"), "a",
                  encoding="utf-8") as f:
            f.write("| M-1 | PO | ahora | [aviso] hola | unread |\n")
        self.assertEqual(self._correr(self._modulo_doblado("doble_sin.mjs"),
                                      "PM-nadie"), {"spawns": 0})
        self.assertFalse(os.path.exists(os.path.join(self.root, ".correo-PM-nadie")))


class MarcaCorreoFondoTest(unittest.TestCase):
    """Fase 3: el fondo atiende la marca en su vuelta barata, en proceso."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def _marca(self, buzon):
        ruta = os.path.join(self.root, barrido.MARCA_CORREO + buzon)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(json.dumps({"buzon": buzon, "ts": 1}) + "\n")
        return ruta

    def test_sin_marca_no_despierta_ni_escribe(self):
        with mock.patch.object(despertar, "despertar") as dp:
            self.assertEqual(barrido.atender_marcas_correo(self.root), [])
        dp.assert_not_called()
        self.assertEqual(os.listdir(self.root), [])

    def test_marca_con_trabajo_se_atiende_y_se_consume(self):
        ruta = self._marca("PM-a")
        with (mock.patch.object(despertar, "debe_despertar", return_value=True),
              mock.patch.object(despertar, "despertar", return_value=(0, "woke")) as dp):
            self.assertEqual(barrido.atender_marcas_correo(self.root), ["PM-a"])
        dp.assert_called_once_with(self.root, "PM-a")
        self.assertFalse(os.path.exists(ruta))

    def test_marca_sin_trabajo_no_lanza_proceso(self):
        ruta = self._marca("PM-nadie")
        with (mock.patch.object(despertar, "debe_despertar", return_value=False),
              mock.patch.object(despertar, "despertar") as dp):
            self.assertEqual(barrido.atender_marcas_correo(self.root), [])
        dp.assert_not_called()
        self.assertFalse(os.path.exists(ruta))

    def test_varias_marcas_se_atienden_todas(self):
        for buzon in ("PM-b", "PM-a"):
            self._marca(buzon)
        with (mock.patch.object(despertar, "debe_despertar", return_value=True),
              mock.patch.object(despertar, "despertar", return_value=(0, "woke"))):
            self.assertEqual(barrido.atender_marcas_correo(self.root),
                             ["PM-a", "PM-b"])
        self.assertEqual(os.listdir(self.root), [])


if __name__ == "__main__":
    unittest.main()
