"""Candado GATE-INCREMENTAL-COMPLETO: selección grande → discover canónico.

Evidencia (ticket): el runner por lista de módulos da falsos rojos de import
(`ModuleNotFoundError integracion`) y topa los 900 s cuando la selección cubre
casi toda la suite (casi todo importa `dev_worktree`). Si la selección cubre al
menos `umbrales.gate_incremental_max_frac` de los módulos, `_gate_incremental`
corre el gate completo y la fila dice `modo: completa` / `motivo:
"seleccion >= umbral"`. Una selección pequeña sigue en incremental.

Unitarios con dobles: ni git, ni procesos, ni la gestión real. El `git` falso
sirve el árbol con 10 módulos de test para poder fijar la fracción al 60 % y al
10 % sin correr la suite.
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from dw import gate as dw_gate  # noqa: E402
import _junit_falso  # noqa: E402

SALIDA_VERDE = "Ran 4 tests in 0.002s\n\nOK\n"


class UmbralTest(unittest.TestCase):
    def test_umbral_es_medio_y_no_esta_en_por_defecto(self):
        # Fuera de POR_DEFECTO: ese dict es un candado literal que test_umbrales
        # compara completo; el umbral nuevo vive como constante del archivo.
        import umbrales
        self.assertEqual(umbrales.gate_incremental_max_frac, 0.5)
        self.assertNotIn("gate_incremental_max_frac", umbrales.POR_DEFECTO)


class FraccionTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.project, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'junit = "reports/junit.xml"\n'
            'gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s tests"\n')
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.tip = "a" * 40
        self.tree = "e" * 40
        self.base = "b" * 40
        self.modulos_suite = [f"test_{i}" for i in range(10)]
        self.filas = []

    def _git(self, project, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
            return self.tree
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return "\n".join(f"tests/{m}.py" for m in self.modulos_suite) + "\n"
        raise AssertionError(f"git inesperado: {a!r}")

    def test_seleccion_60_por_ciento_corre_discover_y_deja_motivo(self):
        # 6 de 10 módulos = 0,6 >= 0,5: corre la completa (discover canónico),
        # NO la lista de módulos, y la fila deja modo y motivo.
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)), \
             patch.object(dw_gate, "_verificar_gate", return_value=(0, (_junit_falso.resumen(), []), SALIDA_VERDE)) as completa, \
             patch.object(dw_gate, "_correr_en_temporal",
                          side_effect=AssertionError("incremental: no debe correr la lista de módulos")), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate._gate_incremental(
                self.project, self.tip, self.modulos_suite[:6], self.base), self.tip)
        completa.assert_called_once()
        fila = self.filas[-1]
        self.assertEqual(fila["modo"], "completa")
        self.assertEqual(fila["motivo"], "seleccion >= umbral")
        self.assertEqual(fila["resultado"], "ok")

    def test_seleccion_10_por_ciento_sigue_en_incremental(self):
        # 1 de 10 módulos = 0,1 < 0,5: sigue el runner por lista y NO llama al
        # gate completo; la fila sigue siendo `ok-incremental` sin motivo.
        def corre(*_a, **_k):
            return 0, SALIDA_VERDE, (_junit_falso.resumen(), [])

        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)), \
             patch.object(dw_gate, "_verificar_gate",
                          side_effect=AssertionError("no debe correr la suite completa")), \
             patch.object(dw_gate, "_correr_en_temporal", side_effect=corre), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate._gate_incremental(
                self.project, self.tip, self.modulos_suite[:1], self.base), self.tip)
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "ok-incremental")
        self.assertEqual(fila["modo"], "incremental")
        self.assertEqual(fila["modulos"], ["test_0"])
        self.assertNotIn("motivo", fila)


if __name__ == "__main__":
    unittest.main()
