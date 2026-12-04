"""Candados JUNIT-OBLIGATORIO: sin `junit` el gate es error; el núcleo no lee
`FAIL:`/`ERROR:` del log. Todo con dobles: ni suite real ni gestión real.
"""
import io
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

SHA = "a" * 40
TREE = "t" * 40
RESUMEN = {"tests": 1, "fallos": 0, "fallidos": 0, "errores": 0, "saltados": 0,
           "nombres": [], "flaky": 0, "lentos": []}


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class JunitObligatorioTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.filas = []
        self.config(junit=False)

    def config(self, junit):
        lineas = [f'gestion = "{self.gestion}"',
                  'gate = "python3 -m unittest discover -s scripts/tests"']
        if junit:
            lineas.append('junit = "reports/junit.xml"')
        config_local(self.project).write_text("\n".join(lineas) + "\n")

    def _git(self, project, *args):
        a = list(args)
        if a[:1] == ["rev-parse"] and a[1].endswith("^{tree}"):
            return TREE
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:1] == ["diff"]:
            return ""
        raise AssertionError(f"git inesperado: {a}")

    def _dobles(self):
        return (patch.object(dw_gate, "git", side_effect=self._git),
                patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s),
                patch.object(dw_gate, "_registrar_gate",
                             side_effect=lambda _p, f: self.filas.append(f)),
                patch.object(dw_gate.sys, "stdout", new=io.StringIO()))

    def _lee(self, metodo, *args):
        parches = self._dobles()
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        with patch.object(dw_gate, "_verificar_gate",
                          return_value=(0, (RESUMEN, []), "OK\n")), \
             patch.object(dw_gate, "_correr_en_temporal",
                          return_value=(0, "OK\n", (RESUMEN, []))):
            try:
                metodo(*args)
                return None
            except ValueError as exc:
                return str(exc)

    # Candado 1: sin junit, ni veredicto ni fila, y el mensaje dice qué declarar.
    def test_sin_junit_la_completa_es_error_y_dice_que_declarar(self):
        mensaje = self._lee(dw_gate.gate, str(self.project), SHA)
        self.assertIsNotNone(mensaje)
        self.assertIn("junit", mensaje)
        self.assertIn("junit = ", mensaje)
        self.assertIn(".agent-relay/proyecto.toml", mensaje)
        self.assertEqual(self.filas, [])

    def test_sin_junit_la_incremental_es_error_y_dice_que_declarar(self):
        mensaje = self._lee(dw_gate._gate_incremental, str(self.project), SHA,
                            ["test_algo"], SHA)
        self.assertIsNotNone(mensaje)
        self.assertIn("junit = ", mensaje)
        self.assertEqual(self.filas, [])

    def test_con_junit_la_completa_sigue_dando_veredicto(self):
        self.config(junit=True)
        self.assertIsNone(self._lee(dw_gate.gate, str(self.project), SHA))
        self.assertEqual(len(self.filas), 1)
        self.assertEqual(self.filas[0]["resultado"], "ok")

    # Candado 2: el núcleo del gate ya no lee fallos desde el log.
    def test_nucleo_sin_regex_sobre_fail_o_error(self):
        nucleo = Path(dw_gate.__file__).parent
        hallados = []
        for ruta in sorted(nucleo.glob("*.py")):
            for numero, linea in enumerate(ruta.read_text(encoding="utf-8").splitlines(), 1):
                if (re.search(r"re\.(?:compile|findall|finditer|match|fullmatch|search|sub)\(", linea)
                        and re.search(r"(?:FAIL|ERROR)", linea)):
                    hallados.append((ruta.name, numero, linea.strip()))
        self.assertEqual(hallados, [])


if __name__ == "__main__":
    unittest.main()
