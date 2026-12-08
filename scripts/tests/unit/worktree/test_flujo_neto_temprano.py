"""FLUJO-NETO-TEMPRANO: D-228 en `entregar` y rojo de base informado sin bloquear.

Un test por criterio del ticket, con dobles para `_validar_entrega`,
`_tempranas`, `_exigir_neto_python`, `rojos_heredados`, el recibo y
`gate_cola.encolar`: nada de red ni gate real.

Criterio 1: `deliver` corre el chequeo neto-Python de D-228 (la misma medida
que `registrar-pr`) ANTES de encolar cualquier gate: con neto >= 0 rechaza
sin G-xxx nuevo ni corrida de gate; con neto < 0 encola como hoy.
Criterio 2: un rojo de reglas tempranas que tambien falla en la base se
acepta con «preexistente» en el recibo; un rojo nuevo o no concluyente se
rechaza sin recibo.
"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gate.queue as gate_cola  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402

HEAD = "b" * 40
BASE = "a" * 40
TEST_VIEJO = "integration.gate.test_frontera.FronteraTest.test_deuda"


class Base(unittest.TestCase):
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
        self.entry = {
            "id": "T-1--PM-test--001",
            "project": str(self.project),
            "base": BASE,
            "gestion": str(self.root.parent),
            "directory": str(self.worktree),
            "branch": "dev-T-1",
            "session": "ses-T-1",
            "ticket": "T-1",
            "pm": "PM-test",
        }
        self.encoladas = []
        self.parches = [
            patch.object(dw_entrega, "_validar_entrega", return_value=(self.entry, HEAD)),
            patch.object(dw_entrega, "_recibo_previo", return_value=None),
            patch.object(dw_entrega, "git", return_value="arbol"),
            patch.object(dw_entrega._evidencia, "evidencia_verde", return_value=None),
            patch.object(dw_entrega._gate, "_verdes", return_value=False),
            patch.object(dw_entrega._gate, "gate",
                         side_effect=AssertionError("neto/rojo-base: el gate no corre")),
            patch.object(gate_cola, "encolar",
                         side_effect=lambda *a, **kw: self._encolar(*a, **kw)),
        ]
        for p in self.parches:
            p.start()
            self.addCleanup(p.stop)

    def _encolar(self, *args, **kwargs):
        self.encoladas.append((args, kwargs))
        return {"id": "G-1"}

    def _deliver(self):
        return dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))


class NetoTempranoTest(Base):
    """Criterio 1: D-228 en `entregar`, antes de encolar (segunda barrera: `registrar-pr`)."""

    def test_d228_rechaza_sin_encolar_y_acepta_con_neto_negativo(self):
        with patch.object(dw_entrega, "_tempranas"), \
                patch.object(dw_entrega, "_exigir_neto_python",
                             side_effect=ValueError(
                                 "registrar-pr no registra: Python de código neto +1 líneas; "
                                 "D-228: un ticket de epic-rust borra el Python que reemplaza (neto < 0). "
                                 "Borra en esta PR el Python que queda de más; no se corre el gate")):
            with self.assertRaises(ValueError) as salida:
                self._deliver()
        texto = str(salida.exception)
        self.assertIn("entrega rechazada", texto)
        self.assertIn("D-228", texto)
        self.assertIn("no se encola gate", texto)
        self.assertNotIn("registrar-pr no registra", texto)
        self.assertEqual(self.encoladas, [])
        self.encoladas.clear()
        with patch.object(dw_entrega, "_tempranas"), \
                patch.object(dw_entrega, "_exigir_neto_python", return_value=None) as neto:
            datos = self._deliver()
        self.assertEqual(neto.call_args.args[1:], (str(self.project), BASE, HEAD))
        self.assertEqual(datos["status"], "gate-encolado")
        self.assertEqual(datos["gate_pedido"], "G-1")
        self.assertEqual(len(self.encoladas), 1)


class RojoBaseTempranoTest(Base):
    """Criterio 2: rojo heredado de la base se acepta con «preexistente»; si no, se rechaza."""

    def _tempranas_en_rojo(self, fallos):
        error = ValueError("entrega rechazada: reglas en rojo: FAIL: test_deuda (x). Sufijo")
        error.fallos = list(fallos)
        return patch.object(dw_entrega, "_tempranas",
                            **{"exigir.side_effect": error})

    def _base_roja(self, heredados):
        return (patch.object(dw_entrega._gate, "git", side_effect=ValueError("sin git real")),
                patch.object(dw_entrega._gate, "rojos_heredados", return_value=heredados))

    def test_rojo_heredado_acepta_con_preexistente_y_nuevo_rechaza(self):
        with self._tempranas_en_rojo([TEST_VIEJO]), \
                self._base_roja([TEST_VIEJO])[0], self._base_roja([TEST_VIEJO])[1], \
                patch.object(dw_entrega, "_exigir_neto_python", return_value=None), \
                patch.object(dw_entrega, "completar",
                             side_effect=lambda r, i, s: {"id": i, "status": "delivered", "commit": s}), \
                patch.object(dw_entrega, "proyectar_recibo",
                             side_effect=lambda r, i, **d: dict(d, id=i, status="delivered")) as proyectar:
            recibo = self._deliver()
        self.assertEqual(recibo.get("status"), "delivered")
        self.assertEqual(recibo.get("rojo_base"), {"tests": [TEST_VIEJO], "base": BASE})
        self.assertIn("preexistente", recibo)
        self.assertIn("preexistente", str(proyectar.call_args))
        self.assertEqual(self.encoladas, [])
        with self._tempranas_en_rojo([TEST_VIEJO]), \
                self._base_roja(None)[0], self._base_roja(None)[1], \
                patch.object(dw_entrega, "proyectar_recibo",
                             side_effect=AssertionError("rojo nuevo: sin recibo")), \
                patch.object(dw_entrega, "completar",
                             side_effect=AssertionError("rojo nuevo: sin completar")):
            with self.assertRaisesRegex(ValueError, "reglas en rojo"):
                self._deliver()
        self.assertEqual(self.encoladas, [])


class NoBaseTest(Base):
    """R3: entries without base keep the pre-ticket path (no crash, no D-228 check)."""

    def test_missing_base_delivers_without_net_check(self):
        self.entry.pop("base")
        with patch.object(dw_entrega, "_validar_entrega", return_value=(self.entry, HEAD)), \
                patch.object(dw_entrega, "_tempranas"), \
                patch.object(dw_entrega, "_exigir_neto_python",
                             side_effect=AssertionError("no base: the D-228 check does not run")):
            datos = self._deliver()
        self.assertEqual(datos["status"], "gate-encolado")
        self.assertEqual(datos["gate_pedido"], "G-1")
        self.assertEqual(len(self.encoladas), 1)


if __name__ == "__main__":
    unittest.main()
