"""Candados GATE-TRANSITORIO-REENCOLA: un fallo pasajero del gate se reencola.

1. El hijo sale sin escribir veredicto: el pedido queda `encolado` con `reintentos`+1.
2. Agotado el tope (`umbrales.gate_reintentos_max`) queda terminal y avisa una vez.
3. Un `corriendo` con pids muertos, sin encolar nada, queda reencolado tras `check`.
Sin procesos reales: Popen y el despertar del drenador son dobles.
"""
import datetime
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import gate_transitorio  # noqa: E402
import inbox  # noqa: E402
import umbrales  # noqa: E402
import test_gate_cola  # noqa: E402


class _HijoSinVeredicto:
    pid, returncode = 4242, 0

    def __init__(self, *a, **k): pass

    def wait(self): return 0


class TransitorioTest(test_gate_cola.ColaBase):
    def setUp(self):
        super().setUp()
        self._hijo.stop()  # el hijo real: lanza Popen y cosecha el veredicto
        patch = mock.patch.object(gate_cola.subprocess, "Popen", _HijoSinVeredicto)
        patch.start()
        self.addCleanup(patch.stop)

    def _filas(self):
        return gate_cola._leer(self.gest)

    def test_hijo_sin_veredicto_se_reencola_con_reintentos(self):
        self.encolo("1" * 40, "entrega", quien="PM-x", root="/r")
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar:
            gate_cola.avanzar(self.gest)
        filas = self._filas()
        self.assertEqual(filas[0]["estado"], "interrumpido")
        nuevo = [p for p in filas if p.get("reencolado_de") == filas[0]["id"]]
        self.assertEqual(len(nuevo), 1)
        self.assertEqual(nuevo[0]["reintentos"], 1)
        self.assertNotIn("error", [p["estado"] for p in filas[:1]])

    def test_agotado_el_tope_queda_terminal_y_avisa_una_vez(self):
        self.encolo("2" * 40, "entrega", quien="PM-x", root="/r")
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar:
            gate_cola.avanzar(self.gest)
            gate_cola.avanzar(self.gest)
        filas = self._filas()
        self.assertEqual(len(filas), umbrales.gate_reintentos_max + 1)
        self.assertEqual(filas[-1]["estado"], "interrumpido")
        self.assertEqual(filas[-1]["reintentos"], umbrales.gate_reintentos_max)
        self.assertEqual(enviar.call_count, 1)
        self.assertIn(filas[-1]["id"], enviar.call_args[0][3])

    def test_clasificar_solo_sin_veredicto(self):
        self.assertEqual(gate_transitorio.clasificar("error", "hijo 1: sin veredicto"), "interrumpido")
        self.assertEqual(gate_transitorio.clasificar("error", "fallo"), "error")
        self.assertEqual(gate_transitorio.clasificar("rojo", "sin veredicto"), "rojo")


class CheckRecogeTest(test_gate_cola.ColaBase):
    def test_corriendo_con_pids_muertos_se_reencola_en_check(self):
        self.encolo("3" * 40, "entrega")
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0].update(estado="corriendo", dueno=99999999, drenador=99999998)
            gate_cola._escribir(self.gest, pedidos)
        hoy = datetime.datetime.now().astimezone()
        with mock.patch("pid_vivo.pid_vivo", return_value=False), \
             mock.patch("drenaje_fondo.despertar") as despertar, \
             mock.patch.object(inbox.umbrales, "leer", return_value={"gate_tope_s": 900}), \
             mock.patch.object(inbox, "send", return_value="M-1"):
            gate_cola.seccion_check("/root", self.gest, hoy)
        estados = [p["estado"] for p in gate_cola._leer(self.gest)]
        self.assertEqual(estados, ["interrumpido", "encolado"])
        despertar.assert_called_once_with(self.gest)


if __name__ == "__main__":
    unittest.main()
