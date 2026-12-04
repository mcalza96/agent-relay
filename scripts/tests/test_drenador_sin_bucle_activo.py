#!/usr/bin/env python3
"""DRENADOR-SIN-BUCLE-ACTIVO: el drenador espera un evento, no relee la cola cada 50 ms.

`wait` inyectado, colas en un tmp y ejecutor doblado: sin procesos ni `sleep`.
Dos guardas verdes de origen: drena todo y no cambia el bloque de reintento y aviso.
"""
import concurrent.futures
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate.drain as drenaje_fondo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[1]
MIN = drenaje_fondo.PLAZO_MIN_S


class Espera:
    """`wait` doble: anota los plazos y no duerme; `terminar` lo hace despertar con hijo."""

    def __init__(self):
        self.plazos, self.terminar = [], False

    def __call__(self, futuros, plazo, retorno):
        self.plazos.append(plazo)
        if self.terminar:
            return concurrent.futures.wait(futuros, 5, retorno)
        return set(), set(futuros)


class PrimitivaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.ruta = os.path.join(self.tmp.name, "cola.jsonl")
        Path(self.ruta).write_text("a\n")
        self.estado = {"firmas": drenaje_fondo.firmas([self.ruta])}
        self.espera = Espera()

    def esperar(self):
        return drenaje_fondo.esperar(["f"], [self.ruta], self.estado, wait=self.espera)

    def test_fin_de_hijo_despierta_al_tiro(self):
        fut = concurrent.futures.Future()
        fut.set_result(1)
        evento, listos = drenaje_fondo.esperar(
            [fut], [self.ruta], self.estado, wait=concurrent.futures.wait)
        self.assertEqual((evento, listos), ("hijo", {fut}))
        self.assertEqual(self.estado["plazo"], MIN)

    def test_espera_crece_hasta_el_tope_y_vuelve_al_minimo_con_evento(self):
        tope = umbrales.drenador_espera_max_s
        eventos = [self.esperar()[0] for _ in range(8)]
        Path(self.ruta).write_text("a\nb\n")
        eventos += [self.esperar()[0], self.esperar()[0]]
        self.assertEqual(eventos, ["plazo"] * 8 + ["cola", "plazo"])
        crecimiento = [MIN]
        while len(crecimiento) < 8:
            crecimiento.append(min(crecimiento[-1] * 2, tope))
        self.assertEqual(self.espera.plazos, crecimiento + [tope, MIN])
        self.assertEqual(crecimiento[:3], [0.05, 0.1, 0.2])
        self.assertEqual(crecimiento[-2:], [tope, tope])

    def test_firma_de_cola_no_abre_el_archivo(self):
        real = open

        def solo_otros(ruta, *a, **kw):
            if str(ruta) == self.ruta:
                raise AssertionError("abrió la cola")
            return real(ruta, *a, **kw)
        with mock.patch("builtins.open", solo_otros):
            self.assertEqual(self.esperar()[0], "plazo")

    def test_cola_reemplazada_por_rename_cuenta_como_cambio(self):
        nueva = self.ruta + ".nuevo"
        Path(nueva).write_text("a\n")  # mismo tamaño; otro inodo
        os.replace(nueva, self.ruta)
        self.assertEqual(self.esperar()[0], "cola")

    def test_tope_sale_de_umbrales(self):
        self.assertEqual(umbrales.drenador_espera_max_s, 1.0)
        for nombre in ("gate/queue.py", "gate/drain.py"):
            texto = (SCRIPTS / nombre).read_text()
            self.assertNotIn("drenador_espera_max_s =", texto)
            self.assertNotIn("1.0", texto)


@integracion
@lento('drenar corre la cola real: el cupo de carril lo sirve el relay de verdad')
class DrenarTest(ColaBase):
    def setUp(self):
        super().setUp()
        self.espera, self.eventos = Espera(), []
        self.libre = threading.Event()
        self.antes = lambda i, futuros: None
        real = drenaje_fondo.esperar

        def esperar(futuros, rutas, estado, **kw):
            self.antes(len(self.eventos), futuros)
            r = real(futuros, rutas, estado, wait=self.espera)
            self.eventos.append(r[0])
            return r
        for obj, nombre, valor in ((drenaje_fondo, "esperar", esperar),
                                   (gate_cola, "_concurrencia", lambda: 2)):
            p = mock.patch.object(obj, nombre, valor)
            p.start()
            self.addCleanup(p.stop)

    def hijo(self, g, pedido):
        self.assertTrue(self.libre.wait(10))
        return "ok", ""

    def soltar(self):
        self.libre.set()
        self.espera.terminar = True

    def test_cola_sin_cambios_no_se_relee(self):
        self.encolo("1" * 40, "entrega")
        lecturas = {}

        def antes(i, futuros):
            lecturas[i] = leer.call_count
            if i == 40:
                self.soltar()
        self.antes = antes
        with mock.patch.object(gate_cola, "_correr_hijo", self.hijo), \
             mock.patch.object(gate_cola, "_leer", wraps=gate_cola._leer) as leer:
            gate_cola.drenar([self.gest])
        self.assertEqual(lecturas[3], lecturas[40])  # 37 vueltas de plazo sin leer
        self.assertLessEqual(lecturas[40], 6)  # arranque y el cambio de firma de su propio reclamo

    def test_pedido_nuevo_con_turno_libre_se_toma_dentro_del_tope(self):
        self.encolo("1" * 40, "entrega")

        def antes(i, futuros):
            if i == 2:
                self.encolo("2" * 40, "entrega")
            if i == 3:
                self.assertEqual(len(futuros), 2)  # el nuevo ya está reclamado
                self.soltar()
        self.antes = antes
        with mock.patch.object(gate_cola, "_correr_hijo", self.hijo):
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(self.eventos[:3], ["cola", "plazo", "cola"])  # el 1º: su propio reclamo
        self.assertLessEqual(sum(self.espera.plazos[:3]), umbrales.drenador_espera_max_s)
        self.assertEqual(len(hechos), 2)

    def test_relevo_se_sigue_revisando(self):
        self.encolo("1" * 40, "entrega")
        self.antes = lambda i, futuros: self.soltar() if i == 30 else None
        llamadas = []

        def relevar(candados, gestiones, popen=None):
            llamadas.append(len(self.eventos))
            return False
        with mock.patch.object(gate_cola, "_correr_hijo", self.hijo), \
             mock.patch.object(drenaje_fondo, "relevar", relevar):
            gate_cola.drenar([self.gest])
        # vuelta 0, tras el `cola` de su propio reclamo y al llegar al tope; no en cada vuelta
        self.assertGreaterEqual(len(llamadas), 3)
        self.assertEqual([i for i in llamadas if i < 5], llamadas[:2])  # antes del tope solo vuelta 0 y `cola`
        self.assertGreaterEqual(llamadas[2], 5)

    def test_relevo_con_skill_nueva_suelta_el_candado(self):
        self.encolo("1" * 40, "entrega")
        self.encolo("2" * 40, "entrega")
        cabeza = ["a" * 40]

        def antes(i, futuros):
            if i == 0:
                cabeza[0] = "b" * 40
            if i == 20:
                self.soltar()
        self.antes = antes
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", "a" * 40), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: cabeza[0]), \
             mock.patch.object(gate_cola.installation, "cambio_ajeno", return_value=False), \
             mock.patch.object(drenaje_fondo, "despertar") as despierta, \
             mock.patch.object(gate_cola, "_correr_hijo", self.hijo):
            gate_cola.drenar([self.gest])
        despierta.assert_called_once()
        self.assertGreaterEqual(len(self.eventos), 5)

    def test_drena_todo_y_termina(self):
        for i in range(3):
            self.encolo(str(i) * 40, "entrega")
        self.soltar()
        with mock.patch.object(gate_cola, "_correr_hijo", self.hijo):
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual([e for _, e in hechos], ["ok"] * 3)

    def test_reintento_transitorio_y_aviso_no_cambian(self):
        self.encolo("1" * 40, "entrega", root=self.project)
        self.soltar()
        estados = iter(["interrumpido", "ok"])
        with mock.patch.object(gate_cola, "_correr_hijo", lambda g, p: (next(estados), "")), \
             mock.patch.object(gate_cola, "_avisar") as avisa:
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual([e for _, e in hechos], ["interrumpido", "ok"])
        self.assertEqual(avisa.call_count, 1)
        self.assertEqual([p.get("reintentos", 0) for p in gate_cola._leer(self.gest)], [0, 1])


if __name__ == "__main__":
    unittest.main()
