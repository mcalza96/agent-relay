#!/usr/bin/env python3
"""Candados de FONDO-UNICO: un job por máquina para todos los proyectos.

Fase 1: registro en `~/.agent-relay/proyectos.toml`, el job único barre todos,
sin liderazgo no hay doble barrido, sin barrido en N vueltas sale en `check`,
dos jobs cargados es rojo, cadencias intactas (120 s, tope `gate_concurrencia`).

Fase 2: el fondo drena el gate de cada gestión registrada en el mismo proceso
(sin workers), con un solo tope global aunque haya varias gestiones.
"""
import inspect
import json
import os
import sys
import tempfile
import threading
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import sweep.sweep as barrido  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import core.projects as proyectos  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from worktree_fixture import reloj_simulado, lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402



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
                                            relay_py="/skill/scripts/relay.py",
                                            casa="/home/otra")
        datos = plistlib.loads(texto.encode("utf-8"))
        self.assertEqual(datos["Label"], "cl.jitdata.relay.fondo")
        self.assertNotIn("StartInterval", datos)  # FONDO-A-EVENTOS: reconcilia al cargar
        self.assertEqual(datos["ProgramArguments"][-1], "--fondo")
        self.assertEqual(datos["ProgramArguments"][-3], "/skill/scripts/relay.py")
        self.assertEqual(datos["ProgramArguments"][-2], "barrido")

    def test_instalar_para_registra_y_recarga_sin_migracion_legacy(self):
        # P3 (OK del dueño): `instala_fondo` ya no descarga ni borra `*.sweep`.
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
        self.assertTrue(os.path.exists(viejo))
        self.assertEqual(llamadas,
                         [["launchctl", "unload", "-w", destino],
                          ["launchctl", "load", "-w", destino]])
        self.assertNotIn("sweep", inspect.getsource(proyectos.instala_fondo))
        self.assertIn(self.repo, proyectos.leer(casa=self.casa))

    def test_cadencias_y_tope_intactos(self):
        import gate.queue as gate_cola
        self.assertEqual(umbrales.barrido_intervalo_s, 120)
        self.assertEqual(umbrales.gate_concurrencia, 2)
        # El tope global arranca con el valor actual: nadie lo redefine.
        self.assertEqual(gate_cola._concurrencia(), 2)


class FondoBarreTodosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self._viejos = {k: os.environ.get(k) for k in ("AGENT_RELAY_DIR",)}
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")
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
            with open(str(config_local(repo)), "w",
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

class SweepMarcaFondoTest(unittest.TestCase):
    """`--sweep` cuenta como barrido para el candado (sea job único o a mano)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox", ".lanzar"))
        with open(str(config_local(self.repo)), "w") as f:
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
        import messaging.mailbox as inbox
        root = os.path.join(self.repo, "gestion", "inbox")
        with (mock.patch.object(inbox, "diagnostico", return_value=([], [])),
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


@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class DrenajeGateFondoTest(unittest.TestCase):
    """Fase 2: el fondo drena el gate de cada gestión, sin workers, tope global."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self._viejos = {k: os.environ.get(k) for k in
                        ("AGENT_RELAY_DIR",)}
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")
        self.repos, self.gestiones = [], []
        for nombre in ("a", "b"):
            repo = os.path.realpath(os.path.join(self.tmp.name, "repo-" + nombre))
            ges = os.path.realpath(os.path.join(self.tmp.name, "ges-" + nombre))
            os.makedirs(os.path.join(repo, ".git"))
            os.makedirs(os.path.join(ges, "inbox", ".sesiones"))
            with open(str(config_local(repo)), "w",
                      encoding="utf-8") as f:
                f.write(f'gestion = "{ges}"\n')
            proyectos.registrar(repo, ges)
            self.repos.append(repo)
            self.gestiones.append(ges)
        # La suite corre en un hijo; en el unitario se dobla el lanzador y se
        # desactiva el drenaje desacoplado que dispara `encolar` (`despertar`
        # es el nombre que usa `encolar`; `_despertar` es el alias vecino).
        # RUST-41 R6: el cupo lo sirve `relay gate`; aquí se dobla el seam con
        # el primero encolado, sin procesos (la regla vive en Rust `carril.rs`).
        def _primero(pedidos, conc, carril, clave=None):
            ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                               key=clave or (lambda p: p.get("seq", 0)))
            return ordenados[0] if ordenados else None
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)
        self._despierta2 = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta2.start()
        self.addCleanup(self._despierta2.stop)
        self._cupo = mock.patch.object(frontera, "cupo_carril", return_value=1)
        self._cupo.start()
        self.addCleanup(self._cupo.stop)
        self._carril = mock.patch.object(frontera, "reclamo_carril", side_effect=_primero)
        self._carril.start()
        self.addCleanup(self._carril.stop)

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
        reloj = reloj_simulado()
        barrera = threading.Barrier(2)  # pico real sin dormir: los dos workers coinciden

        def falso(pedido):
            with cerrojo:
                activos[0] += 1
                pico[0] = max(pico[0], activos[0])
            try:
                barrera.wait(timeout=5)
                reloj.dormir(0.02)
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




class DeudaTSweepTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de los 6 archivos de sweep está saldada."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_sweep(self):
        # Higiene del repo, no comportamiento (familia de
        # `test_cabeceras_sin_path_ni_modules`). Sin sys.path/sys.modules en la
        # cabecera: stdlib y rutas del árbol, resueltas aquí en el cuerpo.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / "scripts" / "frontera.txt"
        nombres = {
            "test_fondo_unico.py",
            "test_gestion_commiteada.py",
            "test_linea_cierre_limpio.py",
            "test_mcp_huerfanos.py",
            "test_rama_en_worktree.py",
            "test_stale_worktrees.py",
        }
        lineas_t = [linea for linea in tabla.read_text(encoding="utf-8").splitlines()
                    if linea.startswith("T") and any(n in linea for n in nombres)]
        espec = importlib.util.spec_from_file_location(
            "_frontera_sweep", str(raiz / "scripts/gate/boundary.py"))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        violaciones = set()
        for nombre in sorted(nombres):
            for ruta in (raiz / "scripts" / "tests").rglob(nombre):
                rel = ruta.relative_to(raiz).as_posix()
                violaciones |= {v for v in frontera._violaciones_test(rel, ruta)
                                if v[0] in ("T1", "T2", "T3")}
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            "candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 "
            "en los 6 archivos de sweep" % (len(lineas_t), len(violaciones)))


if __name__ == "__main__":
    unittest.main()
