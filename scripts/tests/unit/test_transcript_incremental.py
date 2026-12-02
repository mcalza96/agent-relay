"""TRANSCRIPT-INCREMENTAL: el panel no relee transcripts enteros en cada refresco.

Dueño 2026-12-02 («la cpu sigue sufriendo»): con el transcript del PO en cientos
de MB, cada refresco hacía ~450 mil `json.loads` (12 s de CPU). Ahora:
1. El pliegue sobrevive a que `harness.cargar` re-ejecute el adapter.
2. El pliegue del transcript lee solo las líneas nuevas y da el mismo resultado
   que leer todo; si el archivo se reescribe (más corto), pliega desde cero.
"""
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path


WAKE = Path(__file__).resolve().parents[3] / "adapters" / "claude" / "wake.py"


def _cargar_wake():
    spec = importlib.util.spec_from_file_location("wake_incremental_test", WAKE)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class TranscriptIncrementalTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = os.path.join(self.tmp.name, "s.jsonl")
        self.wake = _cargar_wake()

    def escribir(self, entradas, modo="a"):
        with open(self.path, modo, encoding="utf-8") as f:
            for e in entradas:
                f.write(json.dumps(e) + "\n")

    def test_el_pliegue_sobrevive_a_recargar_el_adapter(self):
        usuario = {"type": "user", "message": {"role": "user", "content": "hola"}}
        self.escribir([usuario], "w")
        self.assertEqual(self.wake._ultimo_usuario(self.path), usuario)
        otro = _cargar_wake()  # como `harness.cargar` en cada refresco del panel
        llamadas = []
        otro._paso_usuario = lambda est, e: (llamadas.append(e), est)[1]
        self.assertEqual(otro._ultimo_usuario(self.path), usuario)
        self.assertEqual(llamadas, [])  # nada nuevo: no relee

    def test_pliegue_lee_solo_lo_nuevo_y_coincide(self):
        usuario = {"type": "user", "message": {"role": "user", "content": "hola"}}
        herramienta = {"type": "assistant", "message": {"content": [{"type": "tool_use"}]}}
        cierre = {"type": "assistant", "message": {"content": [{"type": "text"}]}}
        self.escribir([usuario, herramienta], "w")
        self.assertTrue(self.wake._jsonl_abierto(self.path))
        llamadas = []
        original = self.wake._paso_abierto
        self.wake._paso_abierto = lambda est, e: (llamadas.append(e), original(est, e))[1]
        self.escribir([cierre])
        self.assertFalse(self.wake._jsonl_abierto(self.path))
        self.assertEqual(llamadas, [cierre])  # solo la línea nueva
        self.assertEqual(self.wake._ultimo_usuario(self.path), usuario)

    def test_linea_a_medias_espera_y_reescritura_reinicia(self):
        usuario = {"type": "user", "message": {"role": "user", "content": "a"}}
        self.escribir([usuario], "w")
        with open(self.path, "a", encoding="utf-8") as f:
            f.write('{"type": "assistant", "message": {"content": [{"type": "tool_')
        self.assertTrue(self.wake._jsonl_abierto(self.path))
        with open(self.path, "a", encoding="utf-8") as f:
            f.write('use"}]}}\n')
        self.assertTrue(self.wake._jsonl_abierto(self.path))
        otro = {"type": "user", "message": {"role": "user", "content": "b"}}
        self.escribir([otro], "w")  # reescrito y más corto
        self.assertEqual(self.wake._ultimo_usuario(self.path), otro)


if __name__ == "__main__":
    unittest.main()
