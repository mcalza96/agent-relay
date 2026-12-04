#!/usr/bin/env python3
"""GATE-STDERR-HIJO: candado del flake «2 logs vs 1».

El drenador reintenta el pedido cuyo hijo murió sin veredicto dentro del mismo
`avanzar` (conducta bloqueada: el reintento se queda). Cada corrida abría su
propio `.log` con nombre por segundo: si las dos corridas caían en el mismo
segundo se compartía el archivo (1 log, pasa); si cruzaban el segundo quedaban
2 logs y el `len(logs) == 1` fallaba (G-2655: `...722.log` y `...723.log`).

El arreglo nombra el `.log` por la raíz de la cadena lógica
(`reencolado_de` o id): el reintento anexa al mismo archivo por construcción y
el cruce de segundo deja de existir. Este test lo corre 20 veces (proceso real,
como el original) y exige 1 log con la causa en cada una; sin el arreglo falla
en cuanto una iteración cruza el segundo, con el arreglo no puede fallar.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[1]
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))
if str(SCRIPTS / "tests") not in sys.path:
    sys.path.insert(0, str(SCRIPTS / "tests"))

import gate.queue as gate_cola  # noqa: E402
from core import paths as _core_paths  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CAUSA = "causa-del-hijo: modulo roto\n"
VECES = 20


def _hijo_inyectado(ruta):
    """La entrada única ejecuta `relay.py`, no `gate_cola.py`."""
    real = _core_paths.ruta_vieja

    def ruta_vieja(nombre):
        return Path(ruta) if nombre == "relay" else real(nombre)

    return mock.patch.object(_core_paths, "ruta_vieja", ruta_vieja)


@integracion
@lento("hijo real que escribe stderr y drenador con reintento: 20 corridas, 1 log")
class StderrHijoFlakyTest(unittest.TestCase):
    def _una_corrida(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        gest = str(base / "gestion")
        os.makedirs(os.path.join(gest, "inbox"))
        project = str(base / "app")
        os.makedirs(project)
        config_local(project).write_text(
            f'gestion = "{gest}"\n', encoding="utf-8")
        hijo = base / "hijo_stderr.py"
        hijo.write_text('''\
import json, os, sys, time
ruta = os.path.join(sys.argv[3], ".sesiones", "gate-cola.jsonl")
with open(ruta) as f:
    filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
for fila in filas:
    if fila["id"] == sys.argv[4]:
        fila["inicio_ts"] = time.time()
with open(ruta, "w") as f:
    f.write("".join(json.dumps(fila) + "\\n" for fila in filas))
sys.stderr.write("causa-del-hijo: modulo roto\\n")
''', encoding="utf-8")
        with mock.patch.object(gate_cola, "_despertar", lambda g: None), \
             mock.patch.object(gate_cola, "__file__", str(hijo)), \
             _hijo_inyectado(hijo), \
             mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", None), \
             mock.patch.object(gate_cola, "_head_skill_instalada", lambda: None):
            gate_cola.encolar(project, sha="a" * 40, tipo="entrega",
                              etapa="entrega", root=gest)
            gate_cola.avanzar(gest)
        ses = Path(gate_cola._sesiones(gest))
        return sorted((ses / "gate-logs").glob("*.log"))

    def test_veinte_corridas_dejan_un_solo_log_con_la_causa(self):
        for i in range(VECES):
            with self.subTest(i=i):
                logs = self._una_corrida()
                self.assertEqual(len(logs), 1, [l.name for l in logs])
                contenido = logs[0].read_text(encoding="utf-8")
                self.assertIn(CAUSA.strip(), contenido)
                # Las dos corridas (original + reintento) anexan al mismo archivo.
                self.assertEqual(contenido.count(CAUSA.strip()), 2, contenido)


if __name__ == "__main__":
    unittest.main()
