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


import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core import rust_puente  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from worktree_fixture import lento, reloj_simulado  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402


def _proyecto(base: Path):
    """(project, gestion): worktree falso con .scrum.toml que apunta a gestion."""
    project = str(base / "app")
    os.makedirs(project)
    gest = str(base / "gestion")
    os.makedirs(gest)
    config_local(project).write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gest)
    return project, gest


class ColaBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project, self.gest = _proyecto(Path(self.temp.name))
        # La suite corre en un hijo; el doble se cuelga del seam del lanzador.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "despertar", lambda *a, **k: None, create=True)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def tearDown(self):
        self.temp.cleanup()

    def encolo(self, sha, tipo, **kw):
        kw.setdefault("etapa", "entrega" if tipo == "entrega" else tipo)
        return gate_cola.encolar(self.project, sha=sha, tipo=tipo, **kw)


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class AvanzarTest(ColaBase):
    def test_uno_a_la_vez_con_concurrencia_1(self):
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1):
            self.assertEqual(gate_cola._concurrencia(), 1)
            for sha in ("f" * 40, "1" * 40):
                self.encolo(sha, "entrega")
            pico = [0]
            activos = [0]
            candado = threading.Lock()
            reloj = reloj_simulado()

            def _falso(pedido):
                with candado:
                    activos[0] += 1
                    pico[0] = max(pico[0], activos[0])
                reloj.dormir(0.02)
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
                               side_effect=lambda r, p, e, s, **kw: vistos.append((r, p, e, s))):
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

    def test_error_avisa_y_merge_ok_avisa(self):
        # Rojo y error exigen un aviso; el merge ok avisa solo al dueño del pedido.
        pedido = self.encolo("9" * 40, "entrega", quien="PM-x",
                             ticket="T-9", root="/r", pr=3)
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("error", "fallo")):
            gate_cola.avanzar(self.gest)
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/r", "PM-x"))
        self.assertIn(f"[encargo] {pedido['id']} entrega PR #3 T-9 (PM-x): error", texto)
        merge = self.encolo("7" * 40, "merge", quien="PM-x", root="/r", pr=3)
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", "")):
            gate_cola.avanzar(self.gest)
        self.assertEqual([c.args[1] for c in enviar.call_args_list], ["PM-x"])
        self.assertIn(f"[aviso] {merge['id']} merge PR #3 (PM-x): ok",
                      enviar.call_args_list[0].args[3])


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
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
        with mock.patch("core.pid.pid_vivo", return_value=False):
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
        with mock.patch("core.pid.pid_vivo", return_value=False):
            gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        self.assertEqual(gate_cola._leer(self.gest)[0]["estado"], "interrumpido")

    def test_dueno_vivo_no_se_toca(self):
        pedido = self._corriendo(os.getpid())
        with mock.patch("core.pid.pid_vivo", return_value=True):
            self.assertEqual(gate_cola.reclamar_huerfanos(self.gest), [])
        self.assertEqual(gate_cola._leer(self.gest)[0]["estado"], "corriendo")

    def test_harvest_with_verdict_terminates_and_notifies(self):
        old = self._corriendo(99999999, root="/r", inicio_ts=time.time() - 60)
        rust_puente.llamar("gate_cola", {"op": "cola.record_verdict",
                                        "gestion": self.gest, "id": old["id"],
                                        "estado": "rojo", "detalle": "1 fallo",
                                        "ts": time.time()})
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_avisar") as notify:
            done = gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(done, [(old["id"], "rojo")])
        self.assertEqual(gate_cola._leer(self.gest)[0]["estado"], "rojo")
        notify.assert_called_once()
        self.assertEqual(notify.call_args.args[0], "/r")

    def test_harvest_without_retry_notifies_with_motive(self):
        old = self._corriendo(99999999, root="/r", reencolado=True,
                              reintentos=1)
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_avisar") as notify:
            done = gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(done, [(old["id"], "interrumpido")])
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        notify.assert_called_once()
        self.assertIn("muerto", notify.call_args.args[4])

    def test_reused_merge_wakes_the_drainer(self):
        one = self.encolo("d" * 40, "merge", pr=7, head="d" * 40)
        with mock.patch.object(gate_cola, "despertar") as wake:
            two = self.encolo("d" * 40, "merge", pr=7, head="d" * 40)
        self.assertEqual(one["id"], two["id"])
        wake.assert_called_once_with(self.gest)


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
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


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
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

    def test_muestra_lugar_sin_aviso_polling(self):
        # RUST-32: timeout escalation is an obligation drained by the binary;
        # the queue section only reports state.
        pedido = self.encolo("5" * 40, "entrega", quien="PM-x")
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0]["encolado_ts"] = time.time() - 100
            gate_cola._escribir(self.gest, pedidos)
        lineas, flags, enviar = self._check(tope=10)
        self.assertTrue(any(pedido["id"] in l for l in lineas))
        enviar.assert_not_called()
        self.assertEqual(flags, [])

    def test_bajo_el_tope_no_avisa(self):
        self.encolo("6" * 40, "entrega", quien="PM-x")
        _lineas, flags, enviar = self._check(tope=3600)
        self.assertEqual(flags, [])
        enviar.assert_not_called()


class BordeTest(ColaBase):
    def test_semaforo_borrado_no_convive(self):
        # Frontera GATE-COLA: el semaforo se borro, no convive. El `import`
        # directo no sirve de candado: la skill instalada (clon en main)
        # sigue trayendo su copia vieja en sys.path; lo que vale es el repo.
        aqui = Path(__file__).resolve().parents[3]
        self.assertFalse((aqui / "suite_semaforo.py").exists())
        self.assertEqual(list(aqui.glob("__pycache__/suite_semaforo*")), [])
        for raiz, salvo in ((aqui, {"queue.py"}),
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
