#!/usr/bin/env python3
"""REGLAS-ENTREGA-COMPLETAS: candados del paso de reglas de `entregar`.

Fija en un solo lugar los tres puntos del arreglo: las cinco reglas que más
rechazan entregas están en `gate_siempre`, el presupuesto del conjunto sale de
`umbrales` y el criterio nuevo (un test que haya rechazado una entrega sin ser
del ticket) está declarado en el registro `[[regla]]`. El último caso comprueba,
con dobles, que una regla en rojo rechaza `deliver` antes de encolar el gate.
"""
from __future__ import annotations

import ast
import tempfile
import tomllib
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core import receipt_contract as contrato; from worktree import delivery as dw_entrega  # noqa: E402
from worktree import prefirma as _prefirma  # noqa: E402

RAIZ = Path(__file__).resolve().parents[4]
CONFIG = RAIZ / ".agent-relay" / "proyecto.toml"
CANDADO = RAIZ / "scripts" / "tests" / "test_gate_siempre_completo.py"

CINCO = (
    "scripts/tests/test_reglas_tests.py",
    "scripts/tests/integration/cli/test_relay_entrada_unica.py",
    "scripts/tests/test_motor_recibo_unico.py",
    "scripts/tests/integration/gate/test_gate_contrato.py",
    "scripts/tests/unit/gate/test_refactor_no_crece.py",
)
NUEVO = "scripts/tests/unit/worktree/test_reglas_entrega_completas.py"
SUFIJO = "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva"
HEAD = "b" * 40


def _config():
    with open(CONFIG, "rb") as f:
        return tomllib.load(f)


def _fuera_de_lista():
    """El literal de `FUERA_DE_LISTA` del candado, sin importar el módulo."""
    arbol = ast.parse(CANDADO.read_text(encoding="utf-8"))
    for nodo in arbol.body:
        if isinstance(nodo, ast.Assign):
            objetivos = nodo.targets
        elif isinstance(nodo, ast.AnnAssign):
            objetivos = [nodo.target]
        else:
            continue
        if not any(isinstance(t, ast.Name) and t.id == "FUERA_DE_LISTA"
                   for t in objetivos):
            continue
        valor = nodo.value
        if isinstance(valor, ast.Call) and valor.args:
            valor = valor.args[0]
        return set(ast.literal_eval(valor))
    raise AssertionError("FUERA_DE_LISTA no está en el candado")


class ReglasEntregaCompletasTest(unittest.TestCase):
    def test_cinco_reglas_estan_en_gate_siempre(self):
        configuradas = set(_config().get("gate_siempre") or ())
        self.assertEqual(set(CINCO) - configuradas, set())

    def test_el_candado_nuevo_corren_en_las_reglas(self):
        self.assertIn(NUEVO, set(_config().get("gate_siempre") or ()))

    def test_reglas_tests_no_esta_fuera_de_la_lista(self):
        self.assertNotIn(CINCO[0], _fuera_de_lista())

    def test_gate_siempre_y_fuera_de_lista_no_se_solapan(self):
        self.assertEqual(set(_config().get("gate_siempre") or ()) & _fuera_de_lista(),
                         set())

    def test_presupuesto_es_el_del_umbral_y_cabe_bajo_el_tope(self):
        self.assertEqual(umbrales.gate_siempre_presupuesto_s, 60)
        self.assertLess(umbrales.gate_siempre_presupuesto_s,
                        umbrales.POR_DEFECTO["reglas_entrega_s"])

    def test_candado_toma_el_presupuesto_del_umbral_sin_literal(self):
        texto = CANDADO.read_text(encoding="utf-8")
        self.assertIn("umbrales.gate_siempre_presupuesto_s", texto)
        self.assertNotIn("tope de 30 s", texto)

    def test_criterio_de_rechazo_declarado_en_el_registro(self):
        propias = [r for r in contrato.reglas(str(RAIZ)).values()
                   if r["ticket"] == "REGLAS-ENTREGA-COMPLETAS"]
        self.assertEqual(len(propias), 1, propias)
        texto = propias[0]["porque"] + " " + propias[0]["arreglo"]
        self.assertIn("rechazado una entrega sin ser del ticket", texto)
        self.assertIn("gate_siempre", texto)
        self.assertIn("FUERA_DE_LISTA", texto)


class CabecerasEnEntregaTest(unittest.TestCase):
    """Criterio 1: `test_cabeceras_sin_path_ni_modules` en rojo no encola."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        self.project = raiz / "app"
        self.worktree = raiz / "wt-dev"
        self.root = raiz / "gestion" / "inbox"
        (self.project / ".agent-relay").mkdir(parents=True)
        self.worktree.mkdir(parents=True)
        self.root.mkdir(parents=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text(
            'gate_reglas = "falso reglas"\n', encoding="utf-8")
        self.entry = {
            "id": "T-1--PM-test--001",
            "project": str(self.project),
            "base": "a" * 40,
            "gestion": str(self.root.parent),
            "directory": str(self.worktree),
            "branch": "dev-T-1",
            "session": "ses-T-1",
            "ticket": "T-1",
            "pm": "PM-test",
        }
        self.encoladas = []

    def _parches(self, salida):
        """Dobles del gate: prefirma verde, reglas en rojo, encolar espiado."""
        for parche in (
            patch.object(dw_entrega, "_validar_entrega",
                         return_value=(self.entry, HEAD)),
            patch.object(dw_entrega, "_recibo_previo", return_value=None),
            patch.object(_prefirma, "chequear",
                         return_value={"ok": True, "detalles": [],
                                       "devoluciones": [], "avisos": []}),
            patch.object(dw_entrega._gate, "git", side_effect=ValueError("sin git real")),
            patch.object(dw_entrega._gate, "rojos_heredados", return_value=None),
        ):
            parche.start()
            self.addCleanup(parche.stop)
        llamadas = []

        def falso_run(argv, **kw):
            llamadas.append((argv, kw))
            return SimpleNamespace(returncode=1, stdout=salida, stderr="")

        proc = patch("subprocess.run", side_effect=falso_run)
        proc.start()
        self.addCleanup(proc.stop)
        encolar = patch.object(
            gate_cola, "encolar",
            side_effect=lambda *a, **kw: self.encoladas.append((a, kw)))
        encolar.start()
        self.addCleanup(encolar.stop)
        return llamadas

    def test_cabeceras_en_rojo_rechaza_sin_encolar(self):
        self.assertIn(CINCO[0], set(_config().get("gate_siempre") or ()))
        salida = ("FAIL: test_cabeceras_sin_path_ni_modules "
                  "(tests.test_reglas_tests.ReglasTestsTest)\n"
                  "AssertionError: ['unit/x/test.py:3: sys.path.insert'] != []\n")
        llamadas = self._parches(salida)
        with self.assertRaises(ValueError) as error:
            dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        texto = str(error.exception)
        self.assertIn("test_cabeceras_sin_path_ni_modules", texto)
        self.assertTrue(texto.endswith(SUFIJO), texto)
        self.assertEqual(self.encoladas, [])
        self.assertEqual(len(llamadas), 1)
        self.assertEqual(llamadas[0][1]["timeout"],
                         umbrales.POR_DEFECTO["reglas_entrega_s"])


if __name__ == "__main__":
    unittest.main()
