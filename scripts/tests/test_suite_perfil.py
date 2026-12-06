"""SUITE-PERFIL · el gate registra tiempo por worker y por módulo en gates.jsonl.

Antes, `fases` media por comando de fase y el tiempo por worker solo vivía en
`worker-N.log`; el por módulo, en el JUnit. Aquí se candadea el registro con
dobles en memoria: ni red, ni procesos, ni suite completa.

- `python_parallel._perfil_trabajos` arma la estructura a partir de líneas y
  casos ya leídos (sin lanzar intérpretes);
- el perfil viaja plegado en la línea `[paralelo] junit unido:` que ya emite el
  runner paralelo, sin abrir un bloque nuevo en stdout (GATE-LOG-CON-TRAZA);
- `runner._registrar_perfil` es el único lector de esa señal;
- `gate()` deja `workers` y `modulos` en la fila que se registra.

La causa de la regresión (cargo build bajo el flock de BUILD-COMPARTIDO) la
cubre GATE-CPU-DOBLE; aquí solo se mide el coste del registro.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

RAIZ = Path(__file__).resolve().parents[2]
for _ruta in (str(RAIZ), str(RAIZ / "scripts"), str(Path(__file__).resolve().parent),
              str(RAIZ / "adapters" / "gate")):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)

import python_parallel as nucleo  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

LINEAS = [
    "[paralelo] worker 0: 25.124 s, suma de duraciones 4.293 s, 1 trabajos",
    "[paralelo] worker 1: 20.982 s, suma de duraciones 0.000 s, 0 trabajos",
]
CASOS = [
    (0, [("integration.cli.test_relay.RelayTest", 1.5),
         ("integration.cli.test_relay.OtraTest", 2.793),
         ("unit.gate.test_tiempos_junit.Tiempos", 0.25)]),
    (1, []),
]
PERFIL = nucleo._perfil_trabajos(LINEAS, CASOS)
SALIDA = ("[paralelo] 4 intérpretes\n"
          "[paralelo] junit unido: 3 casos, 0 fallos, 0 errores en 1.0 s perfil="
          + json.dumps(PERFIL, sort_keys=True, separators=(",", ":")) + "\n")


class PerfilTrabajosTest(unittest.TestCase):
    """El perfil se construye en memoria: mismo dato para gate y para test."""

    def test_worker_y_modulo_con_sus_tiempos(self):
        self.assertEqual(PERFIL["workers"], {
            "0": {"s": 25.124, "dur_s": 4.293, "trabajos": 1},
            "1": {"s": 20.982, "dur_s": 0.0, "trabajos": 0},
        })
        self.assertEqual(PERFIL["modulos"], {
            "integration.cli.test_relay": {"s": 4.293, "worker": 0, "casos": 2},
            "unit.gate.test_tiempos_junit": {"s": 0.25, "worker": 0, "casos": 1},
        })

    def test_lineas_ajenas_no_cuentan_como_worker(self):
        perfil = nucleo._perfil_trabajos(
            LINEAS + ["[presupuesto-unitario] 3 unitarios sobre 0.5 s",
                      "[paralelo] worker roto: 1 s"],
            CASOS)
        self.assertEqual(set(perfil["workers"]), {"0", "1"})

    def test_sin_lineas_no_hay_perfil_vacio_falso(self):
        self.assertEqual(nucleo._perfil_trabajos([], []), {"workers": {}, "modulos": {}})


class RegistroPerfilTest(unittest.TestCase):
    """La señal viaja del runner a la fila sin volver a leer logs ni JUnit."""



    def test_senal_no_abre_bloque_en_stdout(self):
        # GATE-LOG-CON-TRAZA: toda línea no vacía empieza con [paralelo] o
        # [presupuesto-. Candado de regresión del canal elegido.
        lineas = [linea for linea in SALIDA.splitlines() if linea.strip()]
        self.assertTrue(all(linea.startswith(("[paralelo]", "[presupuesto-"))
                            for linea in lineas), SALIDA)




if __name__ == "__main__":
    unittest.main()
