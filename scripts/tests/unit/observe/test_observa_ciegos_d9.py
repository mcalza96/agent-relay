"""OBSERVA-CIEGOS-D9: de los 5 indicadores siempre ciegos, 2 se alimentan y 3 se borran.

Candado rojo sin el fix: con una gestión falsa que tiene un `[decisión-dueño]`
de hace 3 h y dos `.blocked`, los dos indicadores no salen ciegos y traen esos
valores; los 3 nombres eliminados no aparecen en `observa`. El de decisiones
usa el mismo lector de `inbox.check` (`_decisiones_pendientes`), no un segundo.
"""
import contextlib
import datetime
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")

import messaging.mailbox as inbox  # noqa: E402
import observe.observe as observa  # noqa: E402

FMT = "%Y-%m-%d %H:%M %z"


class CiegosD9Test(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.g = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.g, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        # Corte anterior a todo: la decisión de hace 3 h cuenta igual que en check.
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": "2000-01-01 00:00 +0000"}, f)

    def tearDown(self):
        self.tmp.cleanup()

    def decision(self, horas):
        when = (datetime.datetime.now().astimezone()
                - datetime.timedelta(hours=horas)).strftime(FMT)
        inbox.send(self.root, "PO", "PM-a", "[decisión-dueño] subir el cupo", when)
        # OBLIGATIONS-ONE-STORE: pendiente = fila abierta en eventos.db (la
        # abre `relay inbox send`; el doble de prueba no escribe la base).
        filas = [(pm, m.id) for pm in inbox.mailboxes(self.root)
                 for m in inbox.messages(self.root, pm)]
        os.makedirs(os.path.join(self.root, ".relay"), exist_ok=True)
        with contextlib.closing(sqlite3.connect(
                os.path.join(self.root, ".relay", "eventos.db"))) as base, base:
            base.execute("CREATE TABLE IF NOT EXISTS encargos"
                         "(para TEXT, id TEXT, cerrada_ts TEXT)")
            base.executemany("INSERT INTO encargos(para, id) VALUES (?, ?)", filas)

    def blocked(self, nombre, horas):
        ts = (datetime.datetime.now().astimezone()
              - datetime.timedelta(hours=horas)).isoformat()
        with open(os.path.join(self.root, ".lanzar", nombre + ".json.blocked"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": nombre, "status": "blocked", "ts": ts}, f)

    def test_espera_decision_dueno_no_ciega_y_mide_3h(self):
        self.decision(3)
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), encoding="utf-8") as f:
            estado_antes = f.read()
        snap = observa.indicadores(self.g)["espera_decision_dueno"]
        self.assertFalse(snap["ciego"])
        self.assertAlmostEqual(snap["valor"], 3.0, delta=0.1)
        self.assertEqual(snap["n"], 1)  # la copia del dueño no cuenta dos veces
        self.assertAlmostEqual(observa._pendientes_espera(self.g)[0], 3.0, delta=0.1)
        # `observa` solo mide: no escribe el corte de `check`.
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), encoding="utf-8") as f:
            self.assertEqual(f.read(), estado_antes)

    def test_espera_usa_el_lector_unico_de_check(self):
        self.decision(3)
        with mock.patch.object(inbox, "_decisiones_pendientes",
                               return_value=[]) as lee:
            self.assertEqual(observa._pendientes_espera(self.g), [])
            self.assertTrue(lee.called)

    def test_p50_y_max_de_varios_pendientes(self):
        with mock.patch.object(observa, "_pendientes_espera", return_value=[1.0, 3.0, 5.0]):
            valor, n, texto = observa._c_espera_decision_dueno({"gestion": self.g})
        self.assertEqual((valor, n), (3.0, 3))
        self.assertEqual(texto, "p50=3.0h max=5.0h de 3 pendientes")

    def test_lanzamientos_bloqueados_no_ciego_y_antiguedad(self):
        self.blocked("a", 2)
        self.blocked("b", 7)
        snap = observa.indicadores(self.g)["lanzamientos_bloqueados"]
        self.assertFalse(snap["ciego"])
        self.assertEqual(snap["valor"], 2)
        self.assertAlmostEqual(max(observa._blocked_edades(self.g)), 7.0, delta=0.1)
        valor, n, texto = observa._c_lanzamientos_bloqueados({"gestion": self.g})
        self.assertEqual((valor, n), (2, 2))
        self.assertIn("bloqueados=2 mas-viejo=7.0h", texto)

    def test_nombres_eliminados_no_aparecen(self):
        salida = observa.observa(self.g)
        for nombre in ("horas-ociosas-pm", "escaladas-repetidas-check",
                       "intervenciones-manuales"):
            self.assertNotIn(nombre, salida)
        snap = observa.indicadores(self.g)
        for clave in ("horas_ociosas_pm", "escaladas_repetidas_check",
                      "intervenciones_manuales"):
            self.assertNotIn(clave, snap)


if __name__ == "__main__":
    unittest.main()
