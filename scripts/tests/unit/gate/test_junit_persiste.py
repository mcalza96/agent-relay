"""GATE-JUNIT-PERSISTE: el gate rojo deja la lista completa de fallos junto al log.

Candados unitarios (dobles, sin suite real):
- gate rojo con N fallos conocidos → existe `<sha>-<inicio>.fallos.txt` junto
  al log con los N nombres completos, y la fila lo cita en `fallos_txt`
  además del log;
- gate verde con un resto previo del mismo nombre no deja archivo de fallos
  (lo retira) y la fila no cita ni log ni fallos_txt.

Ambos fallan en la base sin el fix con aserción (el rojo porque el archivo no
existe; el verde porque el resto sembrado sigue ahí).
"""
import io
import os
import tempfile
import unittest
from datetime import datetime
from pathlib import Path
from unittest.mock import patch

from gate import failures as fallos  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

NOMBRES = [
    "mod_uno.Caso > test_rompe_uno",
    "mod_uno.Caso > test_rompe_dos",
    "mod_dos.Otro > test_rompe_tres",
    "mod_dos.Otro > test_rompe_cuatro",
    "mod_tres.Solo > test_rompe_cinco",
]
SALIDA_ROJA = "....FFFFF\nFAILED (failures=5)\n"
SALIDA_VERDE = ".....\nRan 5 tests in 0.010s\n\nOK\n"


def junit_rojo():
    casos = "".join(
        f'<testcase classname="{n.split(" > ")[0]}" name="{n.split(" > ")[1]}" time="0.1">'
        '<failure message="boom">boom</failure></testcase>'
        for n in NOMBRES)
    return ('<?xml version="1.0"?><testsuite tests="5" failures="5" errors="0" skipped="0">'
            f'{casos}</testsuite>')


def junit_verde():
    casos = "".join(
        f'<testcase classname="{n.split(" > ")[0]}" name="{n.split(" > ")[1]}" time="0.1"/>'
        for n in NOMBRES)
    return ('<?xml version="1.0"?><testsuite tests="5" failures="0" errors="0" skipped="0">'
            f'{casos}</testsuite>')


class Reloj(datetime):
    """`now()` entrega el inicio controlado; `fromisoformat` sigue real."""

    cola = None

    @classmethod
    def now(cls, tz=None):
        return cls.fromisoformat(next(cls.cola))


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class JunitPersisteTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.proyecto = str(base / "app")
        os.makedirs(self.proyecto)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        self.scratch = base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        Path(self.proyecto, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\n')
        self.comunes = base / "comunes"
        self.comunes.mkdir()
        self.filas = []

    def _politica(self, xml):
        (self.scratch / "reports" / "junit.xml").write_text(xml, encoding="utf-8")
        return fallos._leer_junit(str(self.scratch), "reports/junit.xml", self.proyecto)

    def _git(self, *args):
        if args and args[-1].endswith("^{tree}"):
            return "ARBOL"
        if "--git-common-dir" in args:
            return str(self.comunes)
        raise AssertionError(f"git inesperado: {args}")

    def _corre_gate(self, inicio, xml, salida, codigo):
        Reloj.cola = iter([inicio])
        politica = self._politica(xml)
        parches = (
            patch.multiple(dw_gate, git=self._git, _commit=lambda *_: "TIP",
                           _carga_1m=lambda: 0.0,
                           _registrar_gate=lambda proyecto, fila: self.filas.append(fila)),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
            patch.object(dw_gate, "datetime", Reloj),
            patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)),
        )
        for parche in parches:
            parche.start()
        self.addCleanup(lambda: [p.stop() for p in reversed(parches)])
        return politica

    def test_rojo_deja_fallos_txt_con_los_n_nombres(self):
        self._corre_gate("2026-12-01T10:00:00", junit_rojo(), SALIDA_ROJA, 1)
        with self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        fila = self.filas[-1]
        logs = Path(self.gestion, ".sesiones", "gate-logs")
        esperado = "TIP-20261201100000.fallos.txt"
        ruta = logs / esperado
        self.assertTrue(ruta.is_file(), f"falta {esperado} junto al log")
        self.assertEqual(ruta.read_text(encoding="utf-8").splitlines(), NOMBRES)
        self.assertEqual(fila.get("fallos_txt"), str(ruta))
        self.assertEqual(fila.get("log"), str(logs / "TIP-20261201100000.log"))

    def test_verde_retira_el_resto_y_no_cita_nada(self):
        logs = Path(self.gestion, ".sesiones", "gate-logs")
        logs.mkdir(parents=True, exist_ok=True)
        resto = logs / "TIP-20261201110000.fallos.txt"
        resto.write_text("mod_viejo.Caso > test_viejo\n", encoding="utf-8")
        self._corre_gate("2026-12-01T11:00:00", junit_verde(), SALIDA_VERDE, 0)
        self.assertEqual(dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7), "TIP")
        fila = self.filas[-1]
        self.assertFalse(resto.exists(), "el verde deja un .fallos.txt con nombres viejos")
        self.assertNotIn("fallos_txt", fila)
        self.assertNotIn("log", fila)


if __name__ == "__main__":
    unittest.main()
