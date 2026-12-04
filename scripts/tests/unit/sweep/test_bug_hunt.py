"""CAZA-BUGS-MUSE: one-shot patrol session, daily cap and one [bloqueo] per finding.

No sleep, no real CLI and no login: the launcher, the veredicto and the router are
doubled where needed; time is a simulated epoch in `ahora`.
"""
import datetime
import json
import os
import tempfile
import unittest
from unittest import mock

_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
_SCRIPTS = os.path.dirname(_TESTS)
_previo = os.environ.get("PYTHONPATH", "").split(os.pathsep)
os.environ["PYTHONPATH"] = os.pathsep.join(
    dict.fromkeys([_TESTS, _SCRIPTS, *(p for p in _previo if p)]))
# Sin `sys.path[:0]`: `unit/__init__.py` ya pone `scripts` en el path y el
# candado PATH de `test_reglas_tests` prohíbe mutarlo en la cabecera (G-2447).

import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import sweep.sweep as barrido  # noqa: E402 -- RUST-32: check mark lives here
import core.projects as proyectos  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from core import records  # noqa: E402
from sweep import bug_hunt  # noqa: E402

BASE = 2_000_000.0
PO = "PO"


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.root, ".lanzar"))
        suelto = mock.patch.object(proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)
        marca = os.path.join(self.root, barrido.BARRIDO_MARCA)
        with open(marca, "w"):
            pass
        os.utime(marca, (BASE, BASE))

    def gate(self, id_, estado, ts):
        ruta = os.path.join(self.gestion, ".sesiones", records.COLA_GATES)
        fila = {"id": id_, "estado": estado, "encolado_ts": ts,
                "ticket": "T-1", "root": self.root}
        with open(ruta, "a", encoding="utf-8") as archivo:
            archivo.write(json.dumps(fila) + "\n")

    def recibo(self, id_, datos):
        ruta = os.path.join(self.root, ".lanzar", id_ + ".delivery")
        with open(ruta, "w", encoding="utf-8") as archivo:
            json.dump({"id": id_, **datos}, archivo)

    def lanzador(self, hallazgos=(), valido=True):
        """Double: records the prompt, never starts a CLI session."""
        llamadas = []

        def lanzar(root, id_pedido, evidencias, **opciones):
            llamadas.append((id_pedido, evidencias, opciones))
            ruta = opciones["expected"]
            os.makedirs(os.path.dirname(ruta), exist_ok=True)
            with open(ruta, "w", encoding="utf-8") as archivo:
                json.dump(hallazgos if valido else {"mal": "formado"}, archivo)
            return "ses_" + id_pedido

        return lanzar, llamadas

    def hallazgo(self, clave="M-2253", evidencia="fila roja G-NUEVA"):
        return {"clave": clave, "sintoma": "gate en rojo sin arreglo",
                "evidencia_literal": evidencia, "causa_probable": "scripts/gate/queue.py:12",
                "nuevo_o_repetido": "nuevo"}


class DeltaDesdeLaMarca(Base):
    def test_new_red_row_and_green_receipt_make_one_session(self):
        self.gate("G-VIEJA", "rojo", BASE - 10)
        self.gate("G-NUEVA", "rojo", BASE + 5)
        self.recibo("R-1", {"status": "delivered", "gate": "verde", "fecha": BASE + 6})
        lanzar, llamadas = self.lanzador()
        resultado = bug_hunt.pasar(self.root, self.gestion, ahora=BASE + 20,
                                   lanzar_fn=lanzar, enviar_fn=lambda *a, **k: "mid")
        self.assertEqual(resultado["motivo"], "ok")
        self.assertEqual(len(llamadas), 1)
        prompt = llamadas[0][1]
        self.assertIn("G-NUEVA", prompt)
        self.assertIn("delivered y verde sin pr", prompt)
        self.assertNotIn("G-VIEJA", prompt)
        self.assertIn("caza", llamadas[0][2]["expected"])

    def test_quiet_open_pr_enters_the_delta_once(self):
        self.recibo("R-PR", {"status": "delivered", "pr": 77, "fecha": BASE - 100})
        ev, offsets, _recorte = bug_hunt.delta(self.root, self.gestion, desde=BASE)
        self.assertTrue(any("PR #77" in en_texto for en_texto in ev))
        otra, _offsets, _recorte = bug_hunt.delta(self.root, self.gestion,
                                                  desde=BASE, offsets=offsets)
        self.assertFalse(any("PR #77" in en_texto for en_texto in otra))

    def test_empty_delta_writes_no_session_and_no_day_file(self):
        self.gate("G-VIEJA", "rojo", BASE - 10)
        lanzar, llamadas = self.lanzador()
        resultado = bug_hunt.pasar(self.root, self.gestion, ahora=BASE + 20,
                                   lanzar_fn=lanzar, enviar_fn=lambda *a, **k: "mid")
        self.assertEqual(resultado, {"sesion": None, "mensajes": 0, "motivo": "delta-vacio"})
        self.assertEqual(llamadas, [])
        self.assertFalse(os.path.exists(bug_hunt.ruta_dia(self.gestion, BASE + 20)))


class HallazgosABuzon(Base):
    def _pasada(self, hallazgos, ahora=BASE + 20):
        self.gate("G-NUEVA", "rojo", BASE + 5)
        lanzar, llamadas = self.lanzador(hallazgos)
        with mock.patch.object(ruteo, "enviar", wraps=ruteo.enviar) as enviar, \
             mock.patch("core.roles.po", return_value=PO):
            resultado = bug_hunt.pasar(self.root, self.gestion, ahora=ahora,
                                       lanzar_fn=lanzar, enviar_fn=enviar)
        return resultado, llamadas, enviar

    def test_two_findings_make_exactly_two_bloqueos(self):
        hallazgos = [self.hallazgo("A"), self.hallazgo("B", "otra evidencia")]
        resultado, _llamadas, enviar = self._pasada(hallazgos)
        self.assertEqual(resultado["mensajes"], 2)
        self.assertEqual(enviar.call_count, 2)
        for llamada in enviar.call_args_list:
            self.assertEqual(llamada.args[0], self.root)
            self.assertEqual(llamada.args[1], "bloqueo")
            self.assertTrue(llamada.args[3].startswith("[bloqueo]"))
            self.assertTrue(llamada.kwargs["hecho"].startswith("caza:"))
            self.assertEqual(len(llamada.kwargs["head"]), 64)
        mensajes = inbox.messages(self.root, PO)
        self.assertEqual(len(mensajes), 2)
        self.assertTrue(all("[bloqueo]" in m.text for m in mensajes))

    def test_second_pass_and_repeated_finding_write_nothing(self):
        resultado, _llamadas, enviar = self._pasada([self.hallazgo("A")])
        self.assertEqual(resultado["mensajes"], 1)
        segunda, llamadas, _enviar = self._pasada([self.hallazgo("A")])
        self.assertEqual(segunda, {"sesion": None, "mensajes": 0, "motivo": "cupo"})
        self.assertEqual(llamadas, [])
        self.assertEqual(len(inbox.messages(self.root, PO)), 1)

    def test_active_notice_or_open_ticket_suppresses_the_finding(self):
        self.gate("G-NUEVA", "rojo", BASE + 5)
        estado = bug_hunt.estado_dia(self.gestion, BASE + 20)
        estado["sesiones"] = []
        bug_hunt.guardar_dia(self.gestion, estado, BASE + 20)
        tickets = os.path.join(self.gestion, "epic-ejecutable", "tickets")
        os.makedirs(tickets)
        with open(os.path.join(tickets, "M-2253.md"), "w"):
            pass
        lanzar, _llamadas = self.lanzador([self.hallazgo("M-2253")])
        enviar = mock.Mock(return_value="mid")
        resultado = bug_hunt.pasar(self.root, self.gestion, ahora=BASE + 21,
                                   lanzar_fn=lanzar, enviar_fn=enviar)
        self.assertEqual(resultado["mensajes"], 0)
        enviar.assert_not_called()


class CupoYRecorte(Base):
    def test_daily_cap_blocks_a_new_session(self):
        self.gate("G-NUEVA", "rojo", BASE + 5)
        estado = bug_hunt.estado_dia(self.gestion, BASE + 20)
        estado["sesiones"] = ["ses_ya", "ses_otra"]
        bug_hunt.guardar_dia(self.gestion, estado, BASE + 20)
        lanzar, llamadas = self.lanzador()
        resultado = bug_hunt.pasar(self.root, self.gestion, ahora=BASE + 20,
                                   lanzar_fn=lanzar, enviar_fn=mock.Mock())
        self.assertEqual(resultado["motivo"], "cupo")
        self.assertEqual(llamadas, [])

    def test_oversized_delta_is_trimmed_and_declared(self):
        for i in range(6):
            self.gate(f"G-{i}", "rojo", BASE + i)
        recorte_esperado = []
        with mock.patch.object(bug_hunt.umbrales, "leer",
                               return_value={"delta_max_filas": 2, "caza_max_dia": 1}):
            ev, _offsets, recorte = bug_hunt.delta(
                self.root, self.gestion, desde=BASE, ahora=BASE + 20)
        self.assertEqual(len(ev), 2)
        self.assertIn("más recientes", recorte)


class MalformedVerdicto(Base):
    def test_malformed_json_emits_no_message(self):
        self.gate("G-NUEVA", "rojo", BASE + 5)
        lanzar, _llamadas = self.lanzador(valido=False)
        enviar = mock.Mock()
        resultado = bug_hunt.pasar(self.root, self.gestion, ahora=BASE + 20,
                                   lanzar_fn=lanzar, enviar_fn=enviar)
        self.assertEqual(resultado["mensajes"], 0)
        self.assertEqual(resultado["motivo"], "veredicto-invalido")
        enviar.assert_not_called()


class PerfilNoSoportado(Base):
    """Criterion 5: the generic port fails closed with a double adapter."""
    def test_unsupported_profile_fails_closed_without_queueing(self):
        class Doble(puerto.Harness):
            CAPACIDADES = frozenset({puerto.LANZAR})

            def lanzar(self, pedido):
                return super().lanzar(pedido)

        with self.assertRaises(puerto.NoSoportado):
            Doble(self.root).lanzar({"perfil": puerto.SOLO_LECTURA, "titulo": "x"})
        self.assertEqual(os.listdir(os.path.join(self.root, ".lanzar")), [])


if __name__ == "__main__":
    unittest.main()
