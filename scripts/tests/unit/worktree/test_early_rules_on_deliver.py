"""REGLAS-EN-ENTREGAR: `deliver` corre prefirma y `gate_reglas` antes de encolar.

Con dobles para `gate_cola.encolar`, el subprocess y `prefirma.chequear`;
nada de red ni del gate real. Cada rojo falla en la base por asercion:
la base encola sin mirar prefirma ni `gate_reglas`.
"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import gate.queue as gate_cola  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from worktree import prefirma as _prefirma  # noqa: E402

SUFIJO = "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva"
HEAD = "b" * 40


class EarlyRulesOnDeliverTest(unittest.TestCase):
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
            "base": "a" * 40,
            "gestion": str(self.root.parent),
            "directory": str(self.worktree),
            "branch": "dev-T-1",
            "session": "ses-T-1",
            "ticket": "T-1",
            "pm": "PM-test",
        }
        self.encoladas = []
        self.completadas = []

    def _parches_base(self):
        # Se aplican a mano para no esconder llamadas entre si.
        p1 = patch.object(dw_entrega, "_validar_entrega",
                          return_value=(self.entry, HEAD))
        p2 = patch.object(dw_entrega, "_recibo_previo", return_value=None)
        p3 = patch.object(dw_entrega, "git", return_value="arbol")
        p4 = patch.object(dw_entrega._evidencia, "evidencia_verde", return_value=None)
        p5 = patch.object(dw_entrega._gate, "_verdes", return_value=False)
        p6 = patch.object(dw_entrega, "completar",
                          side_effect=lambda _r, _i, _s: self.completadas.append((_i, _s)))
        for p in (p1, p2, p3, p4, p5, p6):
            m = p.start()
            self.addCleanup(p.stop)
        e = patch.object(gate_cola, "encolar",
                         side_effect=lambda *a, **kw: self._encolar(*a, **kw))
        e.start()
        self.addCleanup(e.stop)

    def _encolar(self, *args, **kwargs):
        self.encoladas.append((args, kwargs))
        return {"id": "G-1"}

    def _proyecto_con(self, texto):
        (self.project / ".agent-relay" / "proyecto.toml").write_text(texto, encoding="utf-8")

    def _recibo(self):
        return self.root / ".lanzar" / (self.entry["id"] + ".delivery")

    def test_prefirma_roja_rechaza_sin_encolar_ni_recibo(self):
        self._proyecto_con('gate_reglas = "falso reglas"\n')
        self._parches_base()
        falso_prefirma = patch.object(_prefirma, "chequear",
                                      return_value={"ok": False, "detalles": [],
                                                    "devoluciones": ["accesos privados nuevos"],
                                                    "avisos": []})
        mock_prefirma = falso_prefirma.start()
        self.addCleanup(falso_prefirma.stop)
        falso_proc = patch("subprocess.run",
                           side_effect=AssertionError("prefirma roja no corre reglas"))
        mock_proc = falso_proc.start()
        self.addCleanup(falso_proc.stop)
        with self.assertRaises(ValueError) as salida:
            dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        texto = str(salida.exception)
        self.assertIn("prefirma", texto)
        self.assertIn("accesos privados nuevos", texto)
        self.assertTrue(texto.endswith(SUFIJO), texto)
        self.assertEqual(self.encoladas, [])
        self.assertEqual(self.completadas, [])
        self.assertFalse(self._recibo().exists())
        self.assertEqual(mock_prefirma.call_count, 1)
        self.assertEqual(mock_proc.call_count, 0)

    def test_reglas_rojas_rechazan_con_la_salida_sin_encolar(self):
        self._proyecto_con('gate_reglas = "falso reglas"\n')
        self._parches_base()
        prefirma_verde = patch.object(_prefirma, "chequear",
                                      return_value={"ok": True, "detalles": [],
                                                    "devoluciones": [],
                                                    "avisos": []})
        mock_prefirma = prefirma_verde.start()
        self.addCleanup(prefirma_verde.stop)
        llamadas = []

        def falso_run(argv, **kw):
            llamadas.append((argv, kw))
            return SimpleNamespace(returncode=1, stdout="Fallo test_x\n", stderr="")

        proc = patch("subprocess.run", side_effect=falso_run)
        proc.start()
        self.addCleanup(proc.stop)
        with self.assertRaises(ValueError) as salida:
            dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        texto = str(salida.exception)
        self.assertIn("Fallo test_x", texto)
        self.assertTrue(texto.endswith(SUFIJO), texto)
        self.assertEqual(self.encoladas, [])
        self.assertEqual(self.completadas, [])
        self.assertFalse(self._recibo().exists())
        self.assertEqual(mock_prefirma.call_count, 1)
        self.assertEqual(len(llamadas), 1)

    def test_todo_verde_encola_como_hoy(self):
        self._proyecto_con('gate_reglas = "falso reglas"\n')
        self._parches_base()
        prefirma_verde = patch.object(_prefirma, "chequear",
                                      return_value={"ok": True, "detalles": [],
                                                    "devoluciones": [],
                                                    "avisos": []})
        mock_prefirma = prefirma_verde.start()
        self.addCleanup(prefirma_verde.stop)
        llamadas = []

        def falso_run(argv, **kw):
            llamadas.append((argv, kw))
            return SimpleNamespace(returncode=0, stdout="ok\n", stderr="")

        proc = patch("subprocess.run", side_effect=falso_run)
        proc.start()
        self.addCleanup(proc.stop)
        datos = dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        self.assertEqual(datos["status"], "gate-encolado")
        self.assertEqual(datos["gate_pedido"], "G-1")
        self.assertEqual(len(self.encoladas), 1)
        self.assertEqual(mock_prefirma.call_count, 1)
        self.assertEqual(len(llamadas), 1)

    def test_sin_gate_reglas_no_corre_comando_y_encola(self):
        self._proyecto_con('junit = "reports/junit.xml"\n')
        self._parches_base()
        prefirma_verde = patch.object(_prefirma, "chequear",
                                      return_value={"ok": True, "detalles": [],
                                                    "devoluciones": [],
                                                    "avisos": []})
        mock_prefirma = prefirma_verde.start()
        self.addCleanup(prefirma_verde.stop)
        proc = patch("subprocess.run",
                     side_effect=AssertionError("sin gate_reglas no hay comando"))
        mock_proc = proc.start()
        self.addCleanup(proc.stop)
        datos = dw_entrega.deliver(str(self.root), self.entry["id"], HEAD, str(self.worktree))
        self.assertEqual(datos["status"], "gate-encolado")
        self.assertEqual(len(self.encoladas), 1)
        self.assertEqual(mock_prefirma.call_count, 1)
        self.assertEqual(mock_proc.call_count, 0)


if __name__ == "__main__":
    unittest.main()
