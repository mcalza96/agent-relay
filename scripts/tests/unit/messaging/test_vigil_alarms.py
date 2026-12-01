"""VIGIA-MECANICO: alarmas del PO con buzones reales y reloj simulado.

Sin sleep, sin subprocess y sin red: el tiempo entra por `ahora`/`today`, los
pids se doblan en `pid_vivo.pid_vivo` y el despertar se calla en `proyectos`.
"""
import datetime
import json
import os
import tempfile
import unittest
from unittest import mock

import board.archive as archivar  # noqa: E402
import messaging.state_notices as estado_avisos  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.pid as pid_vivo  # noqa: E402
import core.projects as proyectos  # noqa: E402
import cli.relay as relay  # noqa: E402
from messaging import vigil_alarms  # noqa: E402

PO = "PO"
BASE = 2_000_000.0
SHA = "a" * 40
TEST_ROTO = "test_x.XTest.test_roto"


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.repo = os.path.join(temporal.name, "repo")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(self.repo)
        suelto = mock.patch.object(proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)

    def po(self):
        return inbox.messages(self.root, PO)

    def hoy(self, ts):
        return datetime.datetime.fromtimestamp(ts, datetime.timezone.utc)

    def gate(self, **cambios):
        fila = {"id": "G-1", "seq": 1, "estado": "corriendo", "tipo": "entrega",
                "clase": "mejora", "ticket": "T-1", "quien": "PM-x",
                "root": self.root, "project": self.repo, "sha": SHA,
                "encolado_ts": BASE, "dueno": 99999999, "drenador": 99999999}
        fila.update(cambios)
        with open(os.path.join(self.gestion, ".sesiones", "gate-cola.jsonl"),
                  "w", encoding="utf-8") as archivo:
            archivo.write(json.dumps(fila) + "\n")
        return fila

    def check(self, ts):
        with (mock.patch.object(gate_cola, "reclamar_huerfanos", return_value=[]),
              mock.patch.object(proyectos, "lista", return_value=[])):
            return gate_cola.seccion_check(self.root, self.gestion, self.hoy(ts))


class RelojParadoAlPO(Base):
    def _pasada(self, ts):
        marca = os.path.join(self.root, estado_avisos.MARCA_CHECK)
        with open(marca, "w"):
            pass
        os.utime(marca, (BASE, BASE))
        with (mock.patch.object(inbox, "main", return_value=0),
              mock.patch.object(archivar, "archive", return_value=[])):
            estado_avisos.reloj(self.root, repo=self.repo, ahora=ts)

    def test_marca_vieja_escribe_un_bloqueo_y_repetir_no_escribe_otro(self):
        self._pasada(BASE + 1000)
        mensajes = self.po()
        self.assertEqual(len(mensajes), 1)
        self.assertIn("[bloqueo]", mensajes[0].text)
        self.assertIn("reloj del check parado", mensajes[0].text)
        self._pasada(BASE + 1000)
        self.assertEqual(len(self.po()), 1)

    def test_marca_reciente_no_escribe_nada(self):
        self._pasada(BASE + 10)
        self.assertEqual(self.po(), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, ".hechos.jsonl")))


class ColaSinAvance(Base):
    def test_corriendo_con_pids_muertos_y_viejo_avisa_una_sola_vez(self):
        self.gate()
        _lineas, flags = self.check(BASE + 1000)
        self.assertEqual(len(flags), 1)
        self.assertTrue(flags[0].startswith("PO: gate G-1"))
        mensajes = self.po()
        self.assertEqual(len(mensajes), 1)
        self.assertIn("[aviso]", mensajes[0].text)
        self.assertIn("corriendo", mensajes[0].text)
        self.check(BASE + 1000)
        self.assertEqual(len(self.po()), 1)

    def test_corriendo_con_pid_vivo_no_avisa(self):
        self.gate(dueno=os.getpid(), drenador=None)
        lineas, flags = self.check(BASE + 1000)
        self.assertEqual(flags, [])
        self.assertFalse(any("sin avance" in l for l in lineas))
        self.assertEqual(self.po(), [])

    def test_corriendo_reciente_no_avisa(self):
        self.gate()
        _lineas, flags = self.check(BASE + 10)
        self.assertEqual(flags, [])
        self.assertEqual(self.po(), [])


class MainRojoSinArreglo(Base):
    def rojo(self, ts):
        with open(os.path.join(self.gestion, ".sesiones", "base-roja.json"),
                  "w", encoding="utf-8") as archivo:
            json.dump({"sha": SHA, "desde": ts, "tests": [TEST_ROTO]}, archivo)

    def test_rojo_viejo_avisa_una_vez_y_la_segunda_pasada_calla(self):
        self.rojo(BASE)
        self.assertEqual(vigil_alarms.main_red_alarm(
            self.root, proyecto=self.gestion, ahora=BASE + 1000), [TEST_ROTO])
        self.assertEqual(len(self.po()), 1)
        self.assertIn("[bloqueo]", self.po()[0].text)
        self.assertIn(TEST_ROTO, self.po()[0].text)
        self.assertEqual(vigil_alarms.main_red_alarm(
            self.root, proyecto=self.gestion, ahora=BASE + 1000), [])
        self.assertEqual(len(self.po()), 1)

    def test_pedido_que_cita_el_test_callada(self):
        self.rojo(BASE)
        filas = [(None, {"status": "delivered", "ticket": TEST_ROTO}, None)]
        with mock.patch.object(vigil_alarms._records, "recibos", return_value=filas):
            self.assertEqual(vigil_alarms.main_red_alarm(
                self.root, proyecto=self.gestion, ahora=BASE + 1000), [])
        self.assertEqual(self.po(), [])

    def test_rojo_reciente_no_avisa(self):
        self.rojo(BASE + 100)
        self.assertEqual(vigil_alarms.main_red_alarm(
            self.root, proyecto=self.gestion, ahora=BASE), [])
        self.assertEqual(self.po(), [])


class RegistroHashViejo(Base):
    def setUp(self):
        super().setUp()
        base = os.path.join(self.repo, ".agent-relay")
        os.makedirs(base)
        for nombre in vigil_alarms.GENERADOS:
            with open(os.path.join(base, nombre), "w", encoding="utf-8") as archivo:
                archivo.write(f"{nombre}\n")
        self.vigente = vigil_alarms.hash_vigente(self.repo)
        self.assertIsNotNone(self.vigente)

    def registrar(self, rol, hash_):
        with open(os.path.join(self.gestion, ".sesiones", "registro.jsonl"),
                  "w", encoding="utf-8") as archivo:
            archivo.write(json.dumps({"rol": rol, "buzon": PO, "hash": hash_}) + "\n")

    def test_rol_con_hash_viejo_avisa_una_vez_y_la_segunda_calla(self):
        self.registrar("po", "viejo")
        self.assertEqual(vigil_alarms.hash_alarm(
            self.root, proyecto=self.repo, ahora=BASE), ["po:viejo"])
        self.assertEqual(len(self.po()), 1)
        self.assertIn("[bloqueo]", self.po()[0].text)
        self.assertIn("hash viejo", self.po()[0].text)
        self.assertEqual(vigil_alarms.hash_alarm(
            self.root, proyecto=self.repo, ahora=BASE), [])
        self.assertEqual(len(self.po()), 1)

    def test_hash_vigente_no_avisa(self):
        self.registrar("po", self.vigente)
        self.assertEqual(vigil_alarms.hash_alarm(
            self.root, proyecto=self.repo, ahora=BASE), [])
        self.assertEqual(self.po(), [])

    def test_hash_vigente_es_el_de_relay_y_callada_con_ese_hash(self):
        vigente = relay.hash_archivos(self.repo)
        self.assertEqual(vigil_alarms.hash_vigente(self.repo), vigente)
        self.registrar("po", vigente)
        self.assertEqual(vigil_alarms.hash_alarm(
            self.root, proyecto=self.repo, ahora=BASE), [])
        self.assertEqual(self.po(), [])

    def test_un_solo_aviso_por_rol_y_hash(self):
        with open(os.path.join(self.gestion, ".sesiones", "registro.jsonl"),
                  "w", encoding="utf-8") as archivo:
            for _ in range(2):
                archivo.write(json.dumps({"rol": "pm", "buzon": "PM-x",
                                          "hash": "viejo"}) + "\n")
        self.assertEqual(vigil_alarms.hash_alarm(
            self.root, proyecto=self.repo, ahora=BASE), ["pm:viejo"])
        self.assertEqual(len(self.po()), 1)


class TodoEnOrden(Base):
    def test_sin_novedad_no_escribe_nada(self):
        self.gate(dueno=os.getpid(), drenador=None)
        _lineas, flags = self.check(BASE + 1000)
        self.assertEqual(flags, [])
        self.assertEqual(vigil_alarms.alarmas(self.root, self.gestion, BASE + 1000), [])
        self.assertEqual(self.po(), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, ".hechos.jsonl")))
        self.assertFalse(os.path.exists(os.path.join(self.root, PO + ".md")))


if __name__ == "__main__":
    unittest.main()
