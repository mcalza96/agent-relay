#!/usr/bin/env python3
"""GATE-COSECHA: un gate que terminó no se repite.

Hoy (2026-11-26) G-593, G-596, G-612 y G-613 terminaron ok (dejaron
su veredicto en el pedido) y la cola igual los marcó «worker muerto a mitad de
corrida» y los re-encoló. Causa: al cambiar la skill tras un merge, `drenar`
cortaba su ciclo y soltaba los gates en curso sin cosechar su veredicto; la
pasada siguiente los daba por huérfanos.

Candados (rojos sin el fix):
1. `reclamar_huerfanos` cosecha el veredicto de esta corrida en vez de re-encolar.
2. Un veredicto anterior al inicio de la corrida no cuenta: re-encola como antes.
3. Con la skill cambiada a mitad de dos gates, `drenar` cosecha los dos y no reclama más.
Unitarios: sin procesos (los dobles reemplazan al hijo y a `pid_vivo`).
"""
import os
import sys
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


class CosechaTest(ColaBase):
    def _corriendo(self, inicio_ts):
        pedido = self.encolo("4" * 40, "entrega")
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0].update(estado="corriendo", dueno=99999999, inicio_ts=inicio_ts,
                              veredicto={"estado": "ok", "detalle": "", "ts": time.time()})
            gate_cola._escribir(self.gest, pedidos)
        return pedido["id"]

    def _reclamar(self):
        with mock.patch("core.pid.pid_vivo", return_value=False), \
             mock.patch.object(gate_cola, "_avisar"):
            return gate_cola.reclamar_huerfanos(self.gest)

    def test_veredicto_de_esta_corrida_se_cosecha(self):
        gid = self._corriendo(os.path.getmtime(self.gest) - 60)
        self.assertEqual(self._reclamar(), [(gid, "ok")])
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)], ["ok"])

    def test_veredicto_viejo_no_cuenta(self):
        gid = self._corriendo(time.time() + 3600)  # la corrida empezó después del veredicto
        hechos = self._reclamar()
        self.assertIn((gid, "interrumpido"), hechos)
        self.assertEqual(sorted(p["estado"] for p in gate_cola._leer(self.gest)),
                         ["encolado", "interrumpido"])


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class VeredictoTardioTest(ColaBase):
    """VEREDICTO-PERDIDO: el veredicto puede llegar a la fila después de que el
    drenador leyera (G-1652/G-1650). El doble del hijo escribe el veredicto y
    devuelve «sin veredicto»: el estado terminal debe decidirse desde la fila."""

    def _doble_hijo(self, con_veredicto):
        def hijo(g, pedido):
            with gate_cola._bloqueo(g):
                filas = gate_cola._leer(g)
                for fila in filas:
                    if fila["id"] == pedido["id"]:
                        fila["inicio_ts"] = time.time()
                        if con_veredicto:
                            fila["veredicto"] = {"estado": "ok", "detalle": "", "ts": time.time()}
                gate_cola._escribir(g, filas)
            return ("error", f"hijo 4242: {gate_cola.SIN_VEREDICTO}")
        return hijo

    def test_veredicto_en_la_fila_gana_al_informe_sin_veredicto(self):
        gid = self.encolo("6" * 40, "entrega", quien="PM-x", root="/r")["id"]
        with mock.patch.object(gate_cola, "_correr_hijo", side_effect=self._doble_hijo(True)), \
             mock.patch("inbox.send", return_value="M-1") as enviar:
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(hechos, [(gid, "ok")], hechos)
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)], ["ok"])
        (root, quien, _origen, texto), _ = enviar.call_args
        self.assertEqual((root, quien), ("/r", "PM-x"))
        self.assertIn(f"[encargo] {gid} entrega (PM-x): ok", texto)
        self.assertNotIn("sin veredicto", texto)

    def test_sin_veredicto_sigue_siendo_interrumpido_sin_veredicto_en_la_fila(self):
        gid = self.encolo("7" * 40, "entrega")["id"]
        with mock.patch.object(gate_cola, "_correr_hijo", side_effect=self._doble_hijo(False)):
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(hechos[0], (gid, "interrumpido"), hechos)


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class SkillCambiaTest(ColaBase):
    def test_skill_nueva_cosecha_los_dos_en_curso(self):
        for i in range(3):
            self.encolo(str(i) * 40, "entrega")
        cabeza, corriendo, suelta = ["a" * 40], threading.Barrier(2), threading.Event()

        def hijo(g, pedido):
            corriendo.wait(5)  # los dos en curso a la vez
            cabeza[0] = "b" * 40
            suelta.wait(0.3)  # el drenador ve la skill nueva antes de que terminen
            return "ok", ""

        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", "a" * 40), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: cabeza[0]), \
             mock.patch.object(gate_cola.installation, "cambio_ajeno", return_value=False), \
             mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=2), \
             mock.patch.object(gate_cola, "_concurrencia", return_value=2), \
             mock.patch.object(gate_cola, "_correr_hijo", side_effect=hijo):
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(sorted(e for _, e in hechos), ["ok", "ok"])
        self.assertEqual(sorted(p["estado"] for p in gate_cola._leer(self.gest)),
                         ["encolado", "ok", "ok"])


if __name__ == "__main__":
    unittest.main()
