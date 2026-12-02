#!/usr/bin/env python3
"""BARRIDO-MAQUINA-LENTO: candados de las dos relecturas completas de la pasada.

El perfil `cProfile` de una pasada sobre una copia de la gestión mostró dos
puntos calientes: `ultimo_turno` releía el transcript entero por cada PM y
`_conteo_wakes` recorría `.wakes.log` entero por cada id no leído. Aquí se
candadea que ambos se leen una sola vez por pasada, con el mismo resultado.

Sin efectos reales: transcript y `.wakes.log` viven en un temporal. `--medir`
corre el mismo fixture antes y después del arreglo e imprime segundos de CPU.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.dirname(HERE)

# `tests/unit/__init__.py` pone `scripts/` en sys.path una sola vez: este
# archivo no inserta rutas (REGLAS-TESTS, regla de cabeceras).
import messaging.watch as reloj  # noqa: E402


def _claude():
    """El adapter real, cargado por ruta (mismo contrato que otros tests)."""
    import importlib.util
    ruta = os.path.abspath(os.path.join(
        SCRIPTS, "../adapters/claude/harness.py"))
    nombre = "puerto_claude_barrido_lento"
    spec = importlib.util.spec_from_file_location(nombre, ruta)
    modulo = importlib.util.module_from_spec(spec)
    sys.modules[nombre] = modulo
    spec.loader.exec_module(modulo)
    return modulo


class UnoIter:
    """Iterable que cuenta cuántas veces se recorre `lineas` (candado)."""

    def __init__(self, filas):
        self.filas = filas
        self.vueltas = 0

    def __iter__(self):
        self.vueltas += 1
        return iter(self.filas)


class LentoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def test_conteo_de_wakes_es_una_sola_pasada_y_igual_resultado(self):
        filas = [
            ("2026-12-02 15:44 -0300 PM-a woke ses for M-1 M-2 M-1", "PM-a", True,
             ["M-1", "M-2", "M-1"]),
            ("2026-12-02 15:45 -0300 PM-b woke ses for M-1", "PM-b", True, ["M-1"]),
            ("2026-12-02 15:46 -0300 PM-a woke ses for M-3", "PM-a", True, ["M-3"]),
            ("2026-12-02 15:47 -0300 PM-a sigue", "PM-a", False, []),
        ]
        lineas = UnoIter(filas)
        ids = ["M-1", "M-2", "M-3", "M-4"]
        conteo = reloj._conteo_wakes(self.tmp.name, "PM-a", ids, lineas=lineas)
        self.assertEqual(conteo, {"M-1": 1, "M-2": 1, "M-3": 1, "M-4": 0})
        self.assertEqual(lineas.vueltas, 1)  # antes: una vuelta por id

    def test_ultimo_turno_relee_solo_lo_nuevo_y_conserva_el_resultado(self):
        modulo = _claude()
        w = modulo._wake()  # resuelve el módulo antes de contar `json.loads`
        ruta = os.path.join(self.tmp.name, "transcript.jsonl")
        inicial = [
            {"type": "user", "timestamp": "2026-01-01T00:00:00Z",
             "message": {"content": "primero"}},
            {"type": "assistant", "timestamp": "2026-01-01T00:01:00Z",
             "message": {"content": [{"type": "tool_use", "name": "Bash",
                                      "input": {"command": "sleep 1"}}]}},
        ]
        with open(ruta, "w", encoding="utf-8") as f:
            for e in inicial:
                f.write(json.dumps(e) + "\n")
        clave = (ruta, "turno")
        w._PLIEGUES.pop(clave, None)
        self.addCleanup(w._PLIEGUES.pop, clave, None)

        h = modulo.Claude(self.tmp.name)
        h._registrados = lambda: {"ses": {"id": "ses"}}
        h._transcript = lambda _sid: ruta
        original = w.json.loads
        vistos = []

        def contar(texto):
            vistos.append(texto)
            return original(texto)

        with mock.patch.object(w.json, "loads", contar):
            turno = h.ultimo_turno("ses")
            self.assertEqual(len(vistos), len(inicial))
            self.assertEqual(turno["prompt"], "primero")
            self.assertEqual(turno["shell"], ["sleep 1"])
            self.assertEqual(turno["cuando"], "2026-01-01T00:01:00Z")

            nuevos = [
                {"type": "user", "timestamp": "2026-01-01T00:02:00Z",
                 "message": {"content": "segundo"}},
                {"type": "assistant", "timestamp": "2026-01-01T00:03:00Z",
                 "message": {"content": [{"type": "text", "text": "listo"}]}},
            ]
            with open(ruta, "a", encoding="utf-8") as f:
                for e in nuevos:
                    f.write(json.dumps(e) + "\n")
            vistos.clear()
            turno = h.ultimo_turno("ses")
        self.assertEqual(len(vistos), len(nuevos))  # antes: los 4 otra vez
        self.assertEqual(turno["prompt"], "segundo")
        self.assertEqual(turno["shell"], [])
        self.assertEqual(turno["cuando"], "2026-01-01T00:03:00Z")


def medir(pasadas: int = 3, buzon: int = 30, wakes: int = 2000,
          lineas_transcript: int = 1500) -> int:
    """Mismo fixture y método antes/después: imprime segundos de CPU.

    Cada pasada hace lo que el perfil marcó como caliente: el conteo de wakes
    y el turno de cada PM. La foto se construye antes de arrancar el reloj.
    """
    tmp = tempfile.TemporaryDirectory()
    try:
        root = tmp.name
        modulo = _claude()
        w = modulo._wake()
        filas = []
        for i in range(wakes):
            filas.append((f"2026-12-02 15:44 -0300 PM-{i % buzon} woke s "
                          f"for M-{i % 5}", f"PM-{i % buzon}", True,
                          [f"M-{i % 5}"]))
        rutas = []
        for i in range(buzon):
            ruta = os.path.join(root, f"t-{i}.jsonl")
            with open(ruta, "w", encoding="utf-8") as f:
                for n in range(lineas_transcript):
                    f.write(json.dumps({"type": "user", "timestamp":
                                        "2026-01-01T00:00:00Z",
                                        "message": {"content": f"p{n}"}}) + "\n")
            rutas.append(ruta)
        ids = ["M-0", "M-1", "M-2"]
        w._PLIEGUES.clear()
        t0 = time.process_time()
        for _ in range(pasadas):
            for i in range(buzon):
                reloj._conteo_wakes(root, f"PM-{i}", ids, lineas=filas)
                h = modulo.Claude(root)
                h._registrados = lambda: {"s": {"id": "s"}}
                h._transcript = (lambda ruta: (lambda _sid: ruta))(rutas[i])
                h.ultimo_turno("s")
        cpu = time.process_time() - t0
        print(f"CPU {pasadas} pasadas de {buzon} buzones: {cpu:.3f} s")
        return 0
    finally:
        tmp.cleanup()


if __name__ == "__main__":
    if "--medir" in sys.argv:
        raise SystemExit(medir())
    unittest.main()
