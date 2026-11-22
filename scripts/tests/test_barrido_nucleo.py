import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import barrido


class BarridoNucleoTest(unittest.TestCase):
    def setUp(self):
        self.registros = {
            "PM-a": {"id": "a", "harness": "alpha"},
            "PM-b": {"id": "b", "harness": "beta"},
            "PM-c": {"id": "c", "harness": "alpha"},
        }
        self.estado = {"a": "inactiva", "b": "inactiva", "c": "ocupada"}
        self.enviados = []
        self.ciclos = []

        class Fake:
            def __init__(inner, nombre):
                inner.nombre = nombre

            def estado(inner, sid):
                return {"estado": self.estado[sid]}

            def enviar(inner, sid, texto):
                self.enviados.append((sid, texto))

        def cargar(_adapters, nombre):
            return types.SimpleNamespace(crear=lambda _root: Fake(nombre))

        self.patchers = [
            mock.patch.object(barrido.wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(barrido.wake_nucleo, "mailbox_root", return_value="/mail"),
            mock.patch.object(barrido.pm_sessions, "registry", return_value=self.registros),
            mock.patch.object(barrido.inbox, "messages", side_effect=lambda _r, pm:
                              [types.SimpleNamespace(unread=(pm != "PM-c"))]),
            mock.patch.object(barrido.harness, "cargar", side_effect=cargar),
            mock.patch.object(barrido.wake_nucleo, "log"),
            mock.patch.object(barrido.vigilar, "ciclo", side_effect=lambda h, root, **kw:
                              self.ciclos.append(h.nombre)),
        ]
        for p in self.patchers:
            p.start()
            self.addCleanup(p.stop)

    def test_despierta_buzones_libres_con_sin_leer_una_vez(self):
        barrido.barrer("/repo")
        self.assertEqual([sid for sid, _ in self.enviados], ["a", "b"])

    def test_no_envia_a_ocupada_ni_sin_sin_leer(self):
        barrido.barrer("/repo")
        self.assertNotIn("c", [sid for sid, _ in self.enviados])

    def test_vigila_una_vez_por_harness(self):
        barrido.barrer("/repo")
        self.assertCountEqual(self.ciclos, ["alpha", "beta"])


if __name__ == "__main__":
    unittest.main()
