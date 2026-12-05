#!/usr/bin/env python3
"""RELEVO-DRENADOR: con la skill nueva, el drenador viejo entrega la cola al tiro.

El 2026-11-26 el drenador 30304 corrió 1 de 2 turnos con G-793..G-796
encolados tras tres fast-forward seguidos: con código viejo dejaba de reclamar y
retenía el candado hasta vaciar sus gates (10 a 20 min a medio cupo).

Candados (rojos sin el fix):
1. Con la skill cambiada y pedidos encolados, `drenar` suelta el candado y lanza
   un solo drenador nuevo; no reclama más.
2. El viejo igual cosecha y escribe el veredicto de sus hijos en curso.
3. `reclamar_huerfanos` (lo que corre el drenador nuevo al arrancar) no toca un
   pedido `corriendo` cuyo drenador sigue vivo, aunque su hijo aún no fije `dueno`.
4. Con el mismo HEAD no hay relevo (el drenador nuevo no re-releva).
5. DRENADOR-SIN-IDENTIDAD: el `env` que `lanzar` pasa a `popen` no trae
   `AGENT_RELAY_BUZON` ni el id de sesión del harness que encola (G-798).
Unitarios: sin procesos (dobles del hijo y del lanzador).
"""
import fcntl
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

import core.consumer as consumidor  # noqa: E402
import gate.queue as drenaje_fondo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _libre(candado):
    try:
        with open(candado, "a+") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return True
    except OSError:
        return False


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class RelevoTest(ColaBase):
    def test_skill_nueva_suelta_el_candado_lanza_uno_y_cosecha(self):
        for i in range(3):
            self.encolo(str(i) * 40, "entrega")
        cabeza, corriendo, lanzado = ["a" * 40], threading.Barrier(2), threading.Event()
        libre_al_lanzar = []

        def hijo(g, pedido):
            corriendo.wait(5)  # los dos en curso a la vez
            cabeza[0] = "b" * 40
            lanzado.wait(5)  # el relevo ocurre con los dos gates aún en curso
            return "ok", ""

        def asegurar(nombre, raiz, argv, **kw):
            libre_al_lanzar.append(_libre(gate_cola._ruta_drenador(self.gest)))
            lanzado.set()

        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", "a" * 40), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: cabeza[0]), \
             mock.patch.object(gate_cola.installation, "cambio_ajeno", return_value=False), \
             mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=2), \
             mock.patch.object(gate_cola, "_concurrencia", return_value=2), \
             mock.patch.object(consumidor, "asegurar", side_effect=asegurar) as asegura, \
             mock.patch.object(gate_cola, "_correr_hijo", side_effect=hijo):
            hechos = gate_cola.drenar([self.gest])
        asegura.assert_called_once()
        self.assertEqual(libre_al_lanzar, [True])
        self.assertEqual(sorted(e for _, e in hechos), ["ok", "ok"])
        self.assertEqual(sorted(p["estado"] for p in gate_cola._leer(self.gest)),
                         ["encolado", "ok", "ok"])

    def test_mismo_head_no_releva(self):
        candados = mock.Mock()
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", "a" * 40), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: "a" * 40), \
             mock.patch.object(consumidor, "asegurar") as asegura:
            self.assertFalse(drenaje_fondo.relevar(candados, [self.gest]))
        candados.close.assert_not_called()
        asegura.assert_not_called()


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class HuerfanoConDrenadorVivoTest(ColaBase):
    def test_reclamar_marca_al_drenador(self):
        self.encolo("1" * 40, "entrega")
        self.assertEqual(gate_cola._reclamar(self.gest)["drenador"], os.getpid())

    def test_drenador_vivo_sin_dueno_no_es_huerfano(self):
        self.encolo("1" * 40, "entrega")
        gate_cola._reclamar(self.gest)  # hijo aún esperando turno: sin `dueno`
        self.assertEqual(gate_cola.reclamar_huerfanos(self.gest), [])
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)], ["corriendo"])

    def test_dueno_vivo_no_es_huerfano(self):
        self.encolo("1" * 40, "entrega")
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0].update(estado="corriendo", dueno=os.getpid(), drenador=99999999)
            gate_cola._escribir(self.gest, pedidos)
        self.assertEqual(gate_cola.reclamar_huerfanos(self.gest), [])
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)], ["corriendo"])


class DrenadorSinIdentidadTest(unittest.TestCase):
    """DRENADOR-SIN-IDENTIDAD: el drenador lanzado por evento no firma por quien encola."""

    def test_lanzar_no_hereda_buzon_ni_sesion(self):
        import core.config as gestion
        import harness
        llamadas = []
        entorno = dict(os.environ)
        entorno.update(AGENT_RELAY_BUZON="claude", SESION_FALSA="s-123", OTRA="queda")
        with tempfile.TemporaryDirectory() as ses, \
             mock.patch.dict(os.environ, entorno, clear=True), \
             mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(harness, "sesion_actual", return_value=("falso", "s-123")), \
             mock.patch.object(consumidor, "asegurar",
                               side_effect=lambda *a, **kw: llamadas.append(kw["env"])):
            drenaje_fondo.despertar(ses)
        (env,), = [llamadas]
        self.assertNotIn("AGENT_RELAY_BUZON", env)
        self.assertNotIn("SESION_FALSA", env)
        self.assertEqual(env.get("OTRA"), "queda")


if __name__ == "__main__":
    unittest.main()
