"""Candado PERF-29 (dueño 2026-11-25): la fila del gate trae la duración
real de la corrida y de cada fase.

Rojo sin el fix (dos defectos en `dw/gate.py` + uno en `dw/cierre.py`):
- `duracion_s = max(total - espera, 0)`: `t0` ya es el inicio de la corrida
  (la espera en cola pasó al reclamar el turno), así que restar `espera` lo
  deja en 0 siempre que la cola supera a la corrida (G-41/G-42: espera
  755-769 s, corrida ~230 s → `duracion_s: 0`).
- Sin fases: el gate de costos es `typegen && tsc && build && (mkdir &&
  vitest ...)` y la fila solo traía el total.
"""
import json
import os
import sys
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import _junit_falso  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _filas(gestion):
    ruta = Path(gestion) / ".sesiones" / "gates.jsonl"
    if not ruta.is_file():
        return []
    return [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines() if l.strip()]


@lento('corre gates reales en worktrees temporales: mide fases y duración')
@salta_en_rapido
class GateFasesTest(DevWorktreeFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        self._candado = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")})
        self._candado.start()
        self.addCleanup(self._candado.stop)

    def con_gate(self, comando):
        with open(self.project / ".scrum.toml", "a", encoding="utf-8") as f:
            f.write(f"gate = '{comando}'\n")

    def test_duracion_real_aunque_la_cola_supere_a_la_corrida(self):
        e = self.launch()
        sha = self.commit(e)
        self.con_gate(f"{_junit_falso.comando()} && echo verde && exit 0")
        antes = _filas(self.root.parent)
        dw_gate.gate(str(self.project), sha, espera=30.0)
        fila = _filas(self.root.parent)[len(antes)]
        self.assertEqual(fila["espera_s"], 30.0)
        # Sin el fix: max(total - 30, 0) = 0 porque la corrida dura ~1 s.
        self.assertGreater(fila["duracion_s"], 0, "duracion_s sale 0: se restó la espera de la corrida")

    def test_fases_por_paso_con_tiempos_que_suman_el_total(self):
        e = self.launch()
        sha = self.commit(e)
        # El JUnit va dentro de la primera fase para no cambiar el número de
        # fases; comillas dobles adentro para no cerrar el literal TOML de gate.
        self.con_gate(f'sh -c "{_junit_falso.comando()} && echo uno" && sleep 0.3 && echo dos')
        antes = _filas(self.root.parent)
        dw_gate.gate(str(self.project), sha)
        fila = _filas(self.root.parent)[len(antes)]
        # Sin el fix: la fila no trae "fases".
        self.assertIn("fases", fila)
        self.assertEqual(len(fila["fases"]), 3)
        intermedia = [v for k, v in fila["fases"].items() if "sleep" in k]
        self.assertEqual(len(intermedia), 1)
        self.assertGreaterEqual(intermedia[0], 0.25)
        self.assertLessEqual(abs(sum(fila["fases"].values()) - fila["duracion_s"]), 1.0)

    def test_operador_no_separable_cae_a_corrida_unica(self):
        e = self.launch()
        sha = self.commit(e)
        self.con_gate(f"{_junit_falso.comando()}; echo a; echo b")
        antes = _filas(self.root.parent)
        self.assertEqual(dw_gate.gate(str(self.project), sha), sha)
        fila = _filas(self.root.parent)[len(antes)]
        self.assertEqual(fila["resultado"], "ok")
        self.assertNotIn("fases", fila)


if __name__ == "__main__":
    unittest.main()
