#!/usr/bin/env python3
"""GATE-COLA-HUERFANA: the fondo pass harvests a running gate whose owner and drainer died.

Locks (red without the fix): with the drainer lock held by a stuck
predecessor, `drenar` (the fondo gate phase) returns without reaching the
harvest inside `trabajar`, so the orphan stays `corriendo` with no new
enqueue. The fix harvests up front in `drenar`, before the lock.
Regression (green before and after): the lock-free fondo pass harvests both
shapes (verdict -> `_terminar` + notice; no verdict -> interrupted + one retry).
"""
import time
import unittest
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
from core import rust_puente  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

MUERTO = 99999999


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class CosechaFondoTest(ColaBase):
    def _huerfano(self, veredicto=None):
        pedido = self.encolo("4" * 40, "entrega", root=self.gest,
                             quien="PM-x", ticket="T-9")
        inicio = time.time() - 60
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0].update(estado="corriendo", dueno=MUERTO,
                              drenador=MUERTO, inicio_ts=inicio)
            gate_cola._escribir(self.gest, pedidos)
        if veredicto is not None:
            rust_puente.llamar("gate_cola", {"op": "cola.record_verdict",
                                            "gestion": self.gest,
                                            "id": pedido["id"],
                                            "estado": veredicto[0],
                                            "detalle": veredicto[1],
                                            "ts": inicio + 5})
        return pedido

    def _estados(self):
        return {p["id"]: p["estado"] for p in gate_cola._leer(self.gest)}

    def test_fondo_cosecha_veredicto_sin_encolado_nuevo(self):
        viejo = self._huerfano(("ok", ""))
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_correr_hijo",
                               return_value=("ok", "")), \
             mock.patch.object(gate_cola, "_avisar") as avisa:
            gate_cola.drenar([self.gest])
        self.assertEqual(self._estados(), {viejo["id"]: "ok"})
        self.assertEqual([c.args[0] for c in avisa.call_args_list],
                         [self.gest])

    def test_fondo_reencola_sin_veredicto_sin_encolado_nuevo(self):
        viejo = self._huerfano()
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_correr_hijo",
                               return_value=("ok", "")), \
             mock.patch.object(gate_cola, "_avisar"):
            gate_cola.drenar([self.gest])
        filas = gate_cola._leer(self.gest)
        self.assertEqual(self._estados()[viejo["id"]], "interrumpido")
        nuevos = [p for p in filas if p.get("reencolado_de") == viejo["id"]]
        self.assertEqual(len(nuevos), 1)
        self.assertEqual(nuevos[0]["estado"], "ok")

    def test_fondo_cosecha_veredicto_con_drenador_ocupado(self):
        viejo = self._huerfano(("rojo", "1 fallo"))
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_avisar") as avisa, \
             gate_cola._drenador(self.gest):
            self.assertEqual(gate_cola.drenar([self.gest]), [])
            self.assertEqual(self._estados(), {viejo["id"]: "rojo"})
        self.assertEqual([c.args[0] for c in avisa.call_args_list],
                         [self.gest])

    def test_fondo_reencola_sin_veredicto_con_drenador_ocupado(self):
        viejo = self._huerfano()
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_avisar"), \
             gate_cola._drenador(self.gest):
            self.assertEqual(gate_cola.drenar([self.gest]), [])
        filas = gate_cola._leer(self.gest)
        self.assertEqual(self._estados()[viejo["id"]], "interrumpido")
        nuevos = [p for p in filas if p.get("reencolado_de") == viejo["id"]]
        self.assertEqual(len(nuevos), 1)
        self.assertEqual(nuevos[0]["estado"], "encolado")


if __name__ == "__main__":
    unittest.main()
