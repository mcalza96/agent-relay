"""Candados GATE-COLA F1: la cola visible corre por prioridad con un worker.

Cubre: prioridad merge > registro > entrega con bug primero y
FIFO por nivel; dedup en (sha, etapa); `gate_concurrencia` con mock 1 sin paralelo;
interrumpido que se re-encola una sola vez; `check` que muestra la cola y
avisa al PO una sola vez tras `gate_tope_s`; `drenar` con un solo dueño;
borde (`suite_semaforo` borrado, no convive) y `_stems_globales` como único
escaneo de CANDADO_GLOBAL; turno único rework3 (manuales por la cola, hija
sin segundo turno, huérfano recuperado con concurrencia 1).
"""
import datetime
import os
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import inbox  # noqa: E402
import umbrales  # noqa: E402
from dw import gate as dw_gate  # noqa: E402


def _proyecto(base: Path):
    """(project, gestion): worktree falso con .scrum.toml que apunta a gestion."""
    project = str(base / "app")
    os.makedirs(project)
    gest = str(base / "gestion")
    os.makedirs(gest)
    Path(project, ".scrum.toml").write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gest)
    return project, gest


class ColaBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project, self.gest = _proyecto(Path(self.temp.name))
        self._turnos = mock.patch.dict(
            os.environ, {gate_cola.TURNOS_DIR_ENV: str(Path(self.temp.name) / "turnos")})
        self._turnos.start()
        self.addCleanup(self._turnos.stop)
        # La suite corre en un hijo; el doble se cuelga del seam del lanzador.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def tearDown(self):
        self.temp.cleanup()

    def encolo(self, sha, tipo, **kw):
        kw.setdefault("etapa", "entrega" if tipo == "entrega" else tipo)
        return gate_cola.encolar(self.project, sha=sha, tipo=tipo, **kw)


class PrioridadTest(ColaBase):
    def test_merge_registro_entrega_en_ese_orden(self):
        ids = {}
        for tipo in ("entrega", "registro", "merge"):
            ids[tipo] = self.encolo("a" * 39 + str(len(ids)), tipo)["id"]
        orden = [gate_cola._reclamar(self.gest)["id"] for _ in range(3)]
        self.assertEqual(orden, [ids["merge"], ids["registro"],
                                 ids["entrega"]])

    def test_bug_primero_y_fifo_en_el_mismo_nivel(self):
        normal = self.encolo("b" * 40, "entrega", clase="mejora")
        bug = self.encolo("c" * 40, "entrega", clase="bug")
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], bug["id"])
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], normal["id"])
        self.assertIsNone(gate_cola._reclamar(self.gest))

    def test_dedup_en_sha_etapa_devuelve_el_existente(self):
        primero = self.encolo("d" * 40, "entrega")
        otra_vez = self.encolo("d" * 40, "entrega")
        self.assertEqual(primero["id"], otra_vez["id"])
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        otra_etapa = gate_cola.encolar(self.project, sha="d" * 40,
                                       tipo="entrega", etapa="reintento")
        self.assertNotEqual(primero["id"], otra_etapa["id"])

    def test_tipo_desconocido_es_error(self):
        with self.assertRaises(ValueError):
            self.encolo("e" * 40, "inexistente")


class AvanzarTest(ColaBase):
    def test_uno_a_la_vez_con_concurrencia_1(self):
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1):
            self.assertEqual(gate_cola._concurrencia(), 1)
            for sha in ("f" * 40, "1" * 40):
                self.encolo(sha, "entrega")
            pico = [0]
            activos = [0]
            candado = threading.Lock()

            def _falso(pedido):
                with candado:
                    activos[0] += 1
                    pico[0] = max(pico[0], activos[0])
                time.sleep(0.02)
                with candado:
                    activos[0] -= 1
                return "ok", ""

            with mock.patch.object(gate_cola, "_ejecutar", side_effect=_falso):
                hechos = gate_cola.avanzar(self.gest)
            self.assertEqual([e for _, e in hechos], ["ok", "ok"])
            self.assertEqual(pico[0], 1)

    def test_avisa_al_pm_con_id_veredicto_y_sha(self):
        pedido = self.encolo("2" * 40, "entrega", quien="PM-x",
                             ticket="T-9", root="/r", pr=3)
        vistos = []
        with mock.patch.object(gate_cola, "_ejecutar",
                               return_value=("rojo", "no paso")), \
             mock.patch.object(gate_cola, "_avisar",
                               side_effect=lambda r, p, e, s: vistos.append((r, p, e, s))):
            hechos = gate_cola.avanzar(self.gest)
        self.assertEqual(hechos, [(pedido["id"], "rojo")])
        self.assertEqual(len(vistos), 1)
        root, avisado, estado, sha = vistos[0]
        self.assertEqual((root, estado, sha), ("/r", "rojo", "2" * 40))
        self.assertEqual(avisado["id"], pedido["id"])
        final = gate_cola._leer(self.gest)[0]
        self.assertEqual(final["estado"], "rojo")
        self.assertEqual(final["detalle"], "no paso")

    def test_aviso_real_lleva_id_veredicto_y_sha(self):
        pedido = self.encolo("3" * 40, "entrega", quien="PM-x",
                             ticket="T-9", root="/r", pr=3)
        with mock.patch.object(inbox, "send",
                               return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("rojo", "no paso")):
            gate_cola.avanzar(self.gest)
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/r", "PM-x"))
        self.assertIn(f"[encargo] {pedido['id']} entrega PR #3 T-9 (PM-x): rojo", texto)
        self.assertIn("333333333333", texto)

    def test_entrega_ok_despierta_al_pm(self):
        # PM-DESPIERTA (costos 2026-11-26, M-4195): el dev sale al entregar, así
        # que nadie más le avisa al PM; sin este aviso la línea quedaba 20-40 min sin dev.
        pedido = self.encolo("6" * 40, "entrega", quien="PM-x", ticket="T-9", root="/r")
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", "")):
            gate_cola.avanzar(self.gest)
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/r", "PM-x"))
        self.assertIn(f"[encargo] {pedido['id']} entrega T-9 (PM-x): ok", texto)
        self.assertIn("integra y lanza el siguiente", texto)

    def test_ok_no_avisa_y_error_si(self):
        # AVISO-ACCIONABLE: el ok ya lo lleva el portador del flujo; rojo y
        # error siguen exigiendo un aviso.
        self.encolo("8" * 40, "registro", quien="PM-x", ticket="T-9", root="/r", pr=3)
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", "")):
            gate_cola.avanzar(self.gest)
        enviar.assert_not_called()
        # La excepcion de candados no la lleva el «PR listo»: ese ok se conserva.
        excepcion = self.encolo("a" * 40, "registro", quien="PM-x", ticket="T-9",
                                root="/r", pr=3, excepcion="candados: test debilitado")
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", "")):
            gate_cola.avanzar(self.gest)
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertIn(f"[encargo] {excepcion['id']} registro PR #3 T-9 (PM-x): ok", texto)
        pedido = self.encolo("9" * 40, "registro", quien="PM-x",
                             ticket="T-9", root="/r", pr=3)
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("error", "fallo")):
            gate_cola.avanzar(self.gest)
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/r", "PM-x"))
        self.assertIn(f"[encargo] {pedido['id']} registro PR #3 T-9 (PM-x): error", texto)
        merge = self.encolo("7" * 40, "merge", quien="PM-x", root="/r", pr=3)
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", "")):
            gate_cola.avanzar(self.gest)
        self.assertEqual([c.args[1] for c in enviar.call_args_list], ["PM-x", "PO"])
        self.assertIn(f"[aviso] {merge['id']} merge PR #3 (PM-x): ok",
                      enviar.call_args_list[0].args[3])


class HuerfanosTest(ColaBase):
    def _corriendo(self, dueno, **extra):
        pedido = self.encolo("4" * 40, "entrega")
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0].update(estado="corriendo", dueno=dueno, **extra)
            gate_cola._escribir(self.gest, pedidos)
            return dict(pedidos[0])

    def test_muerto_se_reencola_una_sola_vez(self):
        viejo = self._corriendo(99999999)
        with mock.patch("pid_vivo.pid_vivo", return_value=False):
            hechos = gate_cola.reclamar_huerfanos(self.gest)
        estados = dict((p["id"], p["estado"])
                       for p in gate_cola._leer(self.gest))
        self.assertEqual(estados[viejo["id"]], "interrumpido")
        nuevos = [p for p in gate_cola._leer(self.gest)
                  if p.get("reencolado_de") == viejo["id"]]
        self.assertEqual(len(nuevos), 1)
        self.assertEqual(nuevos[0]["reintentos"], 1)
        self.assertIn((nuevos[0]["id"], "encolado"), hechos)

    def test_reencolado_no_se_vuelve_a_reencolar(self):
        viejo = self._corriendo(99999999, reencolado=True, reintentos=1)
        with mock.patch("pid_vivo.pid_vivo", return_value=False):
            gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        self.assertEqual(gate_cola._leer(self.gest)[0]["estado"], "interrumpido")

    def test_dueno_vivo_no_se_toca(self):
        pedido = self._corriendo(os.getpid())
        with mock.patch("pid_vivo.pid_vivo", return_value=True):
            self.assertEqual(gate_cola.reclamar_huerfanos(self.gest), [])
        self.assertEqual(gate_cola._leer(self.gest)[0]["estado"], "corriendo")


class DrenarTest(ColaBase):
    def test_drenador_ocupado_no_reclama_ni_lanza(self):
        """Antes: con dueno vivo `asegurar` no lanzaba otro worker."""
        self.encolo("7" * 40, "entrega")
        with gate_cola._drenador(self.gest) as dueno:
            self.assertEqual(dueno, os.getpid())
            with mock.patch.object(gate_cola, "_ejecutar",
                                   side_effect=AssertionError("sin carrera")):
                self.assertEqual(gate_cola.drenar([self.gest]), [])
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)

    def test_drenador_libre_drena_en_el_proceso(self):
        """Antes: sin dueno arrancaba un worker con argv `worker <gestion>`."""
        self.encolo("1" * 40, "entrega")
        with mock.patch.object(gate_cola, "_ejecutar",
                               return_value=("ok", "")) as ejecuta:
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(hechos, [("G-1", "ok")])
        ejecuta.assert_called_once()


class CheckColaTest(ColaBase):
    def _check(self, **kw):
        hoy = datetime.datetime.now().astimezone()
        with mock.patch.object(inbox.umbrales, "leer",
                               return_value={"gate_tope_s": kw.pop("tope", 900)}), \
             mock.patch.object(inbox, "send", return_value="M-1") as enviar:
            lineas, flags = gate_cola.seccion_check("/root", self.gest, hoy)
        return lineas, flags, enviar

    def test_vacia_una_linea_lo_dice(self):
        lineas, flags, enviar = self._check()
        self.assertEqual(lineas, ["cola-gates: vacia"])
        self.assertEqual(flags, [])
        enviar.assert_not_called()

    def test_muestra_lugar_y_avisa_al_po_una_sola_vez(self):
        pedido = self.encolo("5" * 40, "entrega", quien="PM-x")
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0]["encolado_ts"] = time.time() - 100
            gate_cola._escribir(self.gest, pedidos)
        lineas, flags, enviar = self._check(tope=10)
        self.assertTrue(any("lugar 1 de 1" in l for l in lineas))
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/root", "PO"))
        self.assertIn(f"[aviso] gate {pedido['id']}", texto)
        self.assertEqual(len(flags), 1)
        self.assertTrue(flags[0].startswith(f"PO: gate {pedido['id']}"), flags)
        # Segunda corrida: ya avisado, no duplica.
        _l2, _f2, enviar2 = self._check(tope=10)
        enviar2.assert_not_called()

    def test_bajo_el_tope_no_avisa(self):
        self.encolo("6" * 40, "entrega", quien="PM-x")
        _lineas, flags, enviar = self._check(tope=3600)
        self.assertEqual(flags, [])
        enviar.assert_not_called()


class TurnoSuiteTest(ColaBase):
    """SUITE-UNA-VEZ (dueño M-121/M-122): la suite completa la corre solo el
    gate, una vez por arbol. No hay modo manual: el worker serializa con
    `con_turno` (un solo tope, `_cupos` lee `_concurrencia`, un solo lugar).
    Con filtro no se pide turno; la hija del gate (marca) no pide otro.
    El rechazo de la suite manual sin marca vive en test_suite_una_vez.py.
    """

    def test_completa_es_solo_discover_sin_filtro(self):
        self.assertTrue(gate_cola.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests"]))
        self.assertFalse(gate_cola.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests", "-p", "test_x.py"]))
        self.assertFalse(gate_cola.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests", "-k", "rapido"]))
        self.assertFalse(gate_cola.es_suite_completa(
            ["unittest", "test_x.Test.y"]))

    def test_dos_suites_del_worker_con_concurrencia_1_no_corren_a_la_vez(self):
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1):
            self.assertEqual(gate_cola._cupos(), 1)
            tomada = threading.Event()
            suelta = threading.Event()
            dentro = []

            def primera():
                with gate_cola.con_turno():
                    tomada.set()
                    self.assertTrue(suelta.wait(10))
                    dentro.append("primera")

            hilo = threading.Thread(target=primera, daemon=True)
            hilo.start()
            self.assertTrue(tomada.wait(10))
            try:
                self.assertIsNone(gate_cola.intentar_turno())
            finally:
                suelta.set()
            hilo.join(timeout=10)
            self.assertEqual(dentro, ["primera"])
            segundo = gate_cola.intentar_turno()
            self.assertIsNotNone(segundo)
            gate_cola.liberar_turno(segundo)

    def test_con_filtro_no_espera_aunque_no_haya_turno(self):
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1):
            cupo = gate_cola.intentar_turno()
            self.assertIsNotNone(cupo)
            try:
                for extra in (["-p", "test_x.py"], ["-k", "rapido"]):
                    modo, espera = gate_cola.reclamar_turno(
                        ["unittest", "discover", "-s", "t"] + extra)
                    self.assertIsNone(modo)
                    self.assertEqual(espera, 0.0)
            finally:
                gate_cola.liberar_turno(cupo)

    def test_hija_del_gate_no_espera_a_su_propio_worker(self):
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1):
            cupo = gate_cola.intentar_turno()
            self.assertIsNotNone(cupo)
            try:
                modo, espera = gate_cola.reclamar_turno(
                    ["unittest", "discover", "-s", "scripts/tests"],
                    entorno={gate_cola.TURNO_HIJO_ENV: "1"})
                self.assertEqual((modo, espera), ("heredado", 0.0))
            finally:
                gate_cola.liberar_turno(cupo)


class TurnoHuerfanoTest(ColaBase):
    def test_con_concurrencia_1_el_turno_huerfano_se_recupera(self):
        # Reemplazo del 120 (M-46): muerto el semáforo, el turno único
        # también recupera el cupo de dueño muerto en vez de trabarse.
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1), \
                mock.patch("pid_vivo.pid_vivo", return_value=False):
            self.assertEqual(gate_cola._cupos(), 1)
            ruta = gate_cola._ruta_turno(0)
            os.mkdir(ruta)
            Path(ruta, "pid").write_text("99999999")
            indice = gate_cola.intentar_turno()
            self.assertEqual(indice, 0)
            self.assertEqual(gate_cola._dueno_turno(0), os.getpid())
            gate_cola.liberar_turno(indice)


class BordeTest(ColaBase):
    def test_semaforo_borrado_no_convive(self):
        # Frontera GATE-COLA: el semaforo se borro, no convive. El `import`
        # directo no sirve de candado: la skill instalada (clon en main)
        # sigue trayendo su copia vieja en sys.path; lo que vale es el repo.
        aqui = Path(__file__).resolve().parents[1]
        self.assertFalse((aqui / "suite_semaforo.py").exists())
        self.assertEqual(list(aqui.glob("__pycache__/suite_semaforo*")), [])
        for raiz, salvo in ((aqui, {"gate_cola.py"}),
                            (aqui / "dw", set()),
                            (aqui / "tests", {"test_gate_cola.py"})):
            usados = [q.name for q in sorted(raiz.glob("*.py"))
                      if q.name not in salvo
                      and "suite_semaforo" in q.read_text(encoding="utf-8")]
            self.assertEqual(usados, [], raiz)

    def test_stems_globales_es_el_unico_escaneo_del_commit(self):
        arbol = {"scripts/a.py": "CANDADO_GLOBAL = True\n",
                 "scripts/tests/test_a.py": "import unittest\n",
                 "scripts/tests/test_g.py": "CANDADO_GLOBAL = True\n"}
        vistos = []

        def _git(project, *args):
            vistos.append(args)
            if args[0] == "ls-tree":
                return "\n".join(arbol) + "\n"
            if args[0] == "show":
                return arbol[args[1].split(":", 1)[1]]
            raise AssertionError(f"git inesperado: {args!r}")

        with mock.patch.object(dw_gate, "git", side_effect=_git):
            stems = dw_gate._stems_globales("p", "HEAD", solo_tests_bajo="scripts/tests")
        self.assertEqual(stems, {"test_g"})
        self.assertEqual([v for v in vistos if v[0] == "ls-tree"], [vistos[0]])
        mostrados = [v[1].split(":", 1)[1] for v in vistos if v[0] == "show"]
        self.assertNotIn("scripts/a.py", mostrados)


if __name__ == "__main__":
    unittest.main()
