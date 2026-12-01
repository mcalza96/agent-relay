"""DESPERTAR-PENDIENTE: un despertar que se rinde por sesión ocupada lo retoma el próximo evento.

Todo con dobles: ni proceso real ni `sleep`; `proyectos.suelto` y `despertar.despertar`
se reemplazan.
"""
import contextlib
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.consumer as consumidor  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.raiz = self.temp.name
        self.marca = os.path.join(self.raiz, ".consumidores", "despertar-pendiente", "PM-x")
        self.lanzados = []

    def suelto(self, modulo, *args, **kw):
        self.lanzados.append((modulo, *args))

    def siempre_ocupada(self):
        reloj = iter(range(0, 10000, 100))
        return dict(crear=None, dormir=lambda s: None, reloj=lambda: next(reloj))


class CandadosTest(Base):
    def test_1_sesion_siempre_ocupada_deja_la_marca(self):
        with mock.patch.object(despertar, "despertar", return_value=(0, "busy: s1")):
            rc, linea = despertar.esperar_y_despertar(self.raiz, "PM-x", **self.siempre_ocupada())
        self.assertTrue(linea.startswith("busy:"))
        self.assertTrue(os.path.exists(self.marca))

    def test_1b_marca_idempotente(self):
        for _ in range(2):
            with mock.patch.object(despertar, "despertar", return_value=(0, "busy: s1")):
                despertar.esperar_y_despertar(self.raiz, "PM-x", **self.siempre_ocupada())
        self.assertEqual([n for n in os.listdir(os.path.dirname(self.marca)) if not n.endswith(".en-curso")], ["PM-x"])

    def test_2_check_retoma_la_marca_y_no_repite_con_uno_en_curso(self):
        despertar._marcar(self.raiz, "PM-x")
        with mock.patch("core.projects.suelto", self.suelto):
            inbox.check(self.raiz, 24)
        self.assertEqual(self.lanzados, [("despertar", self.raiz, "PM-x")])
        self.assertFalse(os.path.exists(self.marca))
        # con un despertar en curso (flock tomado) no se repite y la marca queda
        despertar._marcar(self.raiz, "PM-x")
        self.lanzados.clear()
        with despertar._en_curso(self.raiz, "PM-x") as dueno, mock.patch("core.projects.suelto", self.suelto):
            self.assertIsNotNone(dueno)
            inbox.check(self.raiz, 24)
        self.assertEqual(self.lanzados, [])
        self.assertTrue(os.path.exists(self.marca))

    def test_3_despertar_exitoso_borra_la_marca(self):
        despertar._marcar(self.raiz, "PM-x")
        with mock.patch.object(despertar, "despertar", return_value=(0, "woke M-1")):
            despertar.esperar_y_despertar(self.raiz, "PM-x", **self.siempre_ocupada())
        self.assertFalse(os.path.exists(self.marca))


class ExtraTest(Base):
    def test_asegurar_de_otro_consumidor_retoma_pero_el_despertar_no_recurre(self):
        despertar._marcar(self.raiz, "PM-x")
        with mock.patch("gestion.en_suite", return_value=False), \
                mock.patch("core.projects.suelto", self.suelto):
            consumidor.asegurar("lanzar", self.raiz, ["true"], popen=lambda *a, **k: None)
        self.assertEqual(self.lanzados, [("despertar", self.raiz, "PM-x")])

    def test_retomar_que_falla_nunca_rompe_al_consumidor(self):
        lanzados = []
        # CORTE-CAPAS-CORE: el gancho se inscribe en `core.consumer`; se dobla
        # allí para que el Ctrl-Z siga cubriendo el best-effort del evento.
        with mock.patch("gestion.en_suite", return_value=False), \
                mock.patch.object(consumidor, "_ASEGURAR",
                                  [mock.Mock(side_effect=RuntimeError)]) as _ganchos:
            retomar = _ganchos[0]
            self.assertIsNone(consumidor.asegurar(
                "lanzar", self.raiz, ["true"], popen=lambda *a, **k: lanzados.append(a)))
        retomar.assert_called_once()
        self.assertEqual(len(lanzados), 1)

    def test_busy_cuenta_como_despertar_que_no_entrega(self):
        self.assertTrue(inbox._despertar_falla("2026-11-27 14:08 -0300 PM-x busy: s1"))


if __name__ == "__main__":
    unittest.main()
