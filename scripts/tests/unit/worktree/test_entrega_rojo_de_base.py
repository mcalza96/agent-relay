#!/usr/bin/env python3
"""ENTREGA-ROJO-DE-BASE: un rojo que también falla en main limpio no traba la entrega.

Criterio 1: gate rojo con todos los rojos fallando igual en la base -> la
entrega pasa y el recibo anota los heredados (nombres + base).
Criterio 2: un rojo nuevo (verde en base, rojo en el sha) -> sigue rechazando
sin recibo.
Criterio 3: ambos fallan en la base sin el fix con aserción, no con error de
import ni de red (dobles del gate y del comando rojo; ni git real ni procesos).

Semilla del ticket Rust equivalente (regla migración, M-2792):
`entrega_rojo_de_base` — mismo par de casos contra el puerto Rust de `entregar`.
"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

BASE = "b" * 40
HEAD = "a" * 40
TEST_VIEJO = "integration.gate.test_frontera.FronteraTest.test_deuda"
TEST_NUEVO = "unit.nuevo.test_x.Caso.test_y"
DETALLE_VIEJO = f"gate rechazado (1); se conserva el worktree; tests fallidos: {TEST_VIEJO}"
DETALLE_NUEVO = f"gate rechazado (1); se conserva el worktree; tests fallidos: {TEST_NUEVO}"


class Base(unittest.TestCase):
    def setUp(self):
        from worktree import delivery as entrega
        self.entrega = entrega
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        self.root = str(raiz / "gestion" / "inbox")
        self.entry = {
            "id": "T-1--PM-test--001",
            "project": str(raiz / "app"),
            "base": BASE,
            "gestion": str(raiz / "gestion"),
            "directory": str(raiz / "wt-dev"),
            "branch": "dev-T-1",
            "session": "ses-T-1",
            "ticket": "T-1",
            "pm": "PM-test",
        }
        self.completados = []
        self.anotado = {}
        self.atribuidas = []
        self.veredictos = {}
        parches = [
            patch.object(entrega, "_validar_entrega",
                         return_value=(self.entry, HEAD)),
            patch.object(entrega, "_recibo_previo", return_value=None),
            patch.object(entrega, "_tempranas"),
            patch.object(entrega, "_evidencia"),
            patch.object(entrega, "completar", side_effect=self._completar),
            patch.object(entrega, "proyectar_recibo", side_effect=self._anotar),
            patch.object(entrega, "git", side_effect=lambda *a: "e" * 40),
            patch.object(entrega._gate, "_verdes", return_value=True),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        entrega._evidencia.evidencia_verde.return_value = {"ok": True}

    def _completar(self, root, request_id, sha, puerta=None):
        self.completados.append((root, request_id, sha))
        return {"id": request_id, "status": "delivered", "commit": sha}

    def _anotar(self, root, request_id, **datos):
        self.anotado.update(datos)
        recibo = {"id": request_id, "status": "delivered", "commit": HEAD}
        recibo.update(datos)
        return recibo

    def _gate_rojo(self, detalle):
        def gate(project, sha, **kw):
            raise ValueError(detalle)
        return patch.object(self.entrega._gate, "gate", side_effect=gate)

    def _rojos(self, exc):
        return [self.entrega._gate._nombre(t) for t in
                (getattr(exc, "fallos", None) or self.entrega._gate.tests_del_detalle(str(exc)))]

    def _atribuir(self):
        def heredados(project, base, exc):
            assert base == BASE, f"la atribución corre sobre la base del pedido, no {base!r}"
            self.atribuidas.append((project, base, tests := self._rojos(exc)))
            return tests if all(self.veredictos[t][0] == "main-rojo" for t in tests) else None
        return patch.object(self.entrega._gate, "rojos_heredados", side_effect=heredados)

    def _deliver(self):
        return self.entrega.deliver(
            self.root, self.entry["id"], HEAD, self.entry["directory"])


class RojoHeredadoTest(Base):
    """Criterio 1: todo rojo falla igual en la base -> entrega pasa con anotación."""

    def test_rojo_de_base_entrega_y_anota_nombres_y_base(self):
        self.veredictos = {TEST_VIEJO: ("main-rojo", TEST_VIEJO)}
        with self._gate_rojo(DETALLE_VIEJO), self._atribuir():
            try:
                recibo = self._deliver()
            except ValueError as exc:
                self.fail(f"deadlock sin resolver: la entrega rechaza un rojo "
                          f"que también falla en la base: {exc}")
        self.assertEqual(self.completados, [(self.root, self.entry["id"], HEAD)])
        self.assertEqual(recibo.get("status"), "delivered")
        self.assertEqual(recibo.get("rojo_base"),
                         {"tests": [TEST_VIEJO], "base": BASE})


class RojoNuevoTest(Base):
    """Criterio 2: rojo nuevo (verde en base) -> rechaza sin recibo."""

    def test_rojo_nuevo_rechaza_sin_recibo(self):
        self.veredictos = {TEST_NUEVO: ("pr-rojo", "")}
        with self._gate_rojo(DETALLE_NUEVO), self._atribuir():
            with self.assertRaisesRegex(ValueError, "entrega rechazada: gate en rojo"):
                self._deliver()
        self.assertEqual(self.completados, [])
        self.assertEqual(self.anotado, {})
        self.assertEqual(self.atribuidas,
                         [(self.entry["project"], BASE, [TEST_NUEVO])])


class RelanzamientoAtribuyeContraMainTest(Base):
    """Un relanzamiento nace con base = cabeza del intento previo: el rojo de base se mide en main."""

    def test_base_del_pedido_es_otro_intento_y_se_atribuye_en_el_merge_base_con_main(self):
        main = "c" * 40
        llamadas = []

        def git(project, *args):
            llamadas.append(args)
            if args[0] == "merge-base":
                return main
            raise AssertionError(args)

        def heredados(project, base, exc):
            self.atribuidas.append((project, base, tests := self._rojos(exc)))
            return tests if base == main else None

        self.veredictos = {TEST_VIEJO: ("main-rojo", "")}
        with self._gate_rojo(DETALLE_VIEJO), \
                patch.object(self.entrega._gate, "git", side_effect=git), \
                patch.object(self.entrega._gate, "rojos_heredados", side_effect=heredados):
            recibo = self._deliver()
        self.assertIn(("merge-base", self.entrega._gate.MAIN, HEAD), llamadas)
        self.assertEqual(self.atribuidas, [(self.entry["project"], main, [TEST_VIEJO])])
        self.assertEqual(recibo.get("rojo_base"), {"tests": [TEST_VIEJO], "base": main})


if __name__ == "__main__":
    unittest.main()
