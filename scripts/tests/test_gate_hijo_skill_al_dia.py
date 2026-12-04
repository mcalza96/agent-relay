#!/usr/bin/env python3
"""GATE-HIJO-SKILL-AL-DIA: el hijo corre la skill vigente al reclamar.

Siete candados de integración, sin git: dobles de
`_head_skill_instalada`, `install.cambio_ajeno`, `skill_al_dia.instantanea`
(espía), `gate_cola.Popen` (hijo falso con `wait()` = 0, acotado al módulo
para no romper el puente) y `_veredicto_hijo`. El cupo de carril lo sirve
el relay real. Base `ColaBase` de `test_gate_cola`. Rojos sobre
46dbd593238f1238ee7ac1bf1bd9ff39d9e223f2, verdes con el fix.
"""
import ast
import contextlib
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import core.consumer as consumidor  # noqa: E402
import gate.drain as drenaje_fondo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import harness  # noqa: E402
from dist import install  # noqa: E402
from core import installation  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
import sweep.skill_sync as skill_al_dia  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from unit.gate.test_gate_cola import ColaBase  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

A, B = "a" * 40, "b" * 40
_CORRER_HIJO = gate_cola._correr_hijo  # ColaBase lo dobla: guardo el real


class _Hijo:
    """Popen falso: `wait()` devuelve 0 y puede mutar la skill instalada."""

    def __init__(self, al_esperar=None):
        self.pid = 4242
        self.al_esperar = al_esperar

    def wait(self):
        if self.al_esperar:
            self.al_esperar()
        return 0


@integracion
@lento('drenar corre la cola real: el cupo de carril lo sirve el relay de verdad')
class HijoSkillTest(ColaBase):
    def _instalada(self, cabeza):
        return mock.patch.object(gate_cola, "_head_skill_instalada",
                                 side_effect=lambda: cabeza[0])

    def _espia(self, vistos):
        def instantanea(sha):
            vistos.append(sha)
            return None, "", contextlib.nullcontext()
        return mock.patch.object(skill_al_dia, "instantanea", side_effect=instantanea)

    def _popen(self, al_esperar=None):
        # Alcance al módulo: el fake global de `subprocess.Popen` rompía el
        # puente (`rust_puente` usa `with Popen(...)`, G-2755). `gate_cola`
        # trae su propio `Popen` (`from subprocess import Popen`).
        return mock.patch.object(gate_cola, "Popen",
                                 side_effect=lambda *a, **kw: _Hijo(al_esperar))

    def _real(self):
        return mock.patch.object(gate_cola, "_correr_hijo", _CORRER_HIJO)

    def test_cambio_ajeno_el_hijo_corre_la_skill_instalada(self):
        vistos = []
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([B]), \
             mock.patch.object(installation, "cambio_ajeno", return_value=True), \
             self._espia(vistos), self._popen(), self._real(), \
             mock.patch.object(gate_cola, "_veredicto_hijo", return_value=("ok", "")):
            gate_cola._correr_hijo(self.gest, {"id": "G-1"})
        self.assertEqual(vistos, [B])

    def test_drenar_reclama_el_segundo_con_la_skill_nueva(self):
        """Repro G-1222: el cambio ajeno no releva y el segundo hijo corre B."""
        for i in range(2):
            gate_cola.encolar(self.project, sha=str(i) * 40, tipo="entrega")
        cabeza, vistos = [A], []
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada(cabeza), \
             mock.patch.object(installation, "cambio_ajeno", return_value=True), \
             mock.patch.object(umbrales, "leer", return_value={"vigia_intervalo_s": 0.05}), \
             mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=1), \
             mock.patch.object(gate_cola, "_concurrencia", return_value=1), \
             mock.patch.object(consumidor, "asegurar") as asegura, \
             mock.patch.object(harness, "sesion_actual", return_value=None), \
             self._espia(vistos), self._popen(lambda: cabeza.__setitem__(0, B)), \
             self._real(), \
             mock.patch.object(gate_cola, "_veredicto_hijo", return_value=("ok", "")):
            hechos = gate_cola.drenar([self.gest])
        self.assertEqual(vistos, [A, B])
        self.assertEqual([e for _, e in hechos], ["ok", "ok"])
        asegura.assert_not_called()

    def test_cambio_en_lo_cargado_el_hijo_sigue_con_el_del_import(self):
        vistos = []
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([B]), \
             mock.patch.object(installation, "cambio_ajeno", return_value=False):
            self.assertEqual(drenaje_fondo.head_hijo(), A)
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([B]), \
             mock.patch.object(installation, "cambio_ajeno", return_value=False), \
             self._espia(vistos), self._popen(), self._real(), \
             mock.patch.object(gate_cola, "_veredicto_hijo", return_value=("ok", "")):
            gate_cola._correr_hijo(self.gest, {"id": "G-2"})
        self.assertEqual(vistos, [A])

    def test_head_ilegible(self):
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([None]):
            self.assertEqual(drenaje_fondo.head_hijo(), A)
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None), \
             self._instalada([B]):
            self.assertEqual(drenaje_fondo.head_hijo(), B)
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None), \
             self._instalada([None]), self._popen(), self._real(), \
             mock.patch.object(gate_cola, "_veredicto_hijo", return_value=None):
            estado, detalle = gate_cola._correr_hijo(self.gest, {"id": "G-3"})
        self.assertEqual(estado, "error")
        self.assertIn("sin HEAD de skill instalada", detalle)

    def test_mismo_head_no_llama_a_git(self):
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([A]), \
             mock.patch.object(install, "cambio_ajeno") as ajeno:
            self.assertEqual(drenaje_fondo.head_hijo(), A)
        ajeno.assert_not_called()

    def test_relevar_y_head_hijo_comparten_criterio(self):
        candados = mock.Mock()
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([B]), \
             mock.patch.object(installation, "cambio_ajeno", return_value=True), \
             mock.patch.object(consumidor, "asegurar") as asegura, \
             mock.patch.object(harness, "sesion_actual", return_value=None):
            self.assertFalse(drenaje_fondo.relevar(candados, [self.gest]))
            self.assertEqual(drenaje_fondo.head_hijo(), B)
        asegura.assert_not_called()
        candados = mock.Mock()
        with mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", A), \
             self._instalada([B]), \
             mock.patch.object(installation, "cambio_ajeno", return_value=False), \
             mock.patch.object(consumidor, "asegurar") as asegura, \
             mock.patch.object(harness, "sesion_actual", return_value=None):
            self.assertTrue(drenaje_fondo.relevar(candados, [self.gest]))
            self.assertEqual(drenaje_fondo.head_hijo(), A)
        candados.close.assert_called_once()
        asegura.assert_called_once()

    def test_correr_hijo_no_fija_el_head_del_import(self):
        arbol = ast.parse((Path(__file__).resolve().parents[1] / "gate/queue.py").read_text(
            encoding="utf-8"))
        for nodo in ast.walk(arbol):
            if not isinstance(nodo, ast.Call):
                continue
            fn = nodo.func
            if isinstance(fn, ast.Name) and fn.id == "instantanea" or \
                    isinstance(fn, ast.Attribute) and fn.attr == "instantanea":
                self.assertFalse(any(isinstance(a, ast.Name) and
                                     a.id == "_HEAD_SKILL_IMPORT" for a in nodo.args),
                                 f"instantanea con _HEAD_SKILL_IMPORT en la línea {nodo.lineno}")


if __name__ == "__main__":
    unittest.main()
