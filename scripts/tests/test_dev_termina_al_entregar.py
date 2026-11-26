"""Candados DEV-TERMINA-AL-ENTREGAR: el dev avisa y termina; no espera el gate.

- El prompt canónico de `lanzar` no pide citar la fila de `gates.jsonl`: tras
  entregar, avisa al PM con ticket, reporte y `gate_pedido`, y termina.
- La salida `gate-encolado` de `entregar` trae `siguiente` con esa instrucción.
"""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import lanzar  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402

SHA = "a" * 40
PEDIDO = "T-1--PM-test--001"


class DevTerminaAlEntregarTest(unittest.TestCase):
    def test_prompt_canonico_no_pide_la_fila_del_gate_y_termina(self):
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            gestion = raiz / "gestion"
            (gestion / "epic-Q" / "tickets").mkdir(parents=True)
            ruta = lanzar._prompt_canonico(str(raiz), str(gestion), "QQ-1", ["scripts/a.py"])
            texto = Path(ruta).read_text(encoding="utf-8")
        self.assertNotIn("gates.jsonl", texto)
        self.assertIn("gate_pedido", texto)
        self.assertIn("termina", texto)
        self.assertIn("no esperes el gate", texto)
        self.assertIn("dev_worktree.py entregar", texto)
        self.assertIn("D-26b", texto)

    def test_gate_encolado_dice_siguiente(self):
        entry = {"id": PEDIDO, "project": "/tmp/app", "ticket": "T-1", "pm": "PM-test"}
        with patch.object(dw_entrega, "_validar_entrega", return_value=(entry, SHA)), \
             patch.object(dw_entrega, "_recibo_previo", return_value=None), \
             patch.object(dw_entrega, "_avisar_base_vieja"), \
             patch.object(dw_entrega, "git", return_value="arbol"), \
             patch.object(dw_entrega, "_gate") as gate, \
             patch.object(gate_cola, "encolar", return_value={"id": "G-1"}):
            gate._verdes.return_value = False
            resultado = dw_entrega.deliver("/tmp/inbox", PEDIDO, SHA, "/tmp/wt")
        self.assertEqual(resultado["status"], "gate-encolado")
        self.assertEqual(resultado["gate_pedido"], "G-1")
        self.assertEqual(resultado["sha"], SHA)
        self.assertEqual(resultado["siguiente"],
                         "avisa a tu PM y termina; el veredicto del gate le llega al PM")


if __name__ == "__main__":
    unittest.main()
