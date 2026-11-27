"""SUITE-UNA-VEZ (dueño M-121/M-122): la suite completa la corre solo el gate.

Candados: una suite completa sin la marca de hija (`TURNO_HIJO_ENV`) no corre
(`SystemExit` con el mensaje que enseña, sin tomar turno); con `-p`/`-k`
corre normal; la hija del gate corre normal; el modo «nuevo» no existe en
ninguna ruta (ni toma turno fuera del worker).
"""
import inspect
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

COMPLETA = ["unittest", "discover", "-s", "scripts/tests"]


def _paquete_de_juguete(destino: Path) -> Path:
    """Paquete temporal: el `__init__` llama al guard y hay 2 tests de juguete."""
    paquete = destino / "pkgjuguete"
    paquete.mkdir()
    Path(paquete, "__init__.py").write_text(
        "import os, sys\n"
        "import gate_cola\n"
        "modo, _ = gate_cola.reclamar_turno_con_salida(sys.argv)\n"
        "if os.environ.get('SUITE_MODO_FILE'):\n"
        "    open(os.environ['SUITE_MODO_FILE'], 'w').write(modo or '')\n")
    for i in range(2):
        Path(paquete, f"test_juguete{i}.py").write_text(
            "import sys, unittest\n"
            f"sys.path.insert(0, {str(destino)!r})\n"
            "import pkgjuguete  # noqa: F401 — dispara el guard al importar\n"
            "class Juguete(unittest.TestCase):\n"
            "    def test_ok(self):\n"
            "        pass\n")
    return paquete


class SuiteUnaVezTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self._env = mock.patch.dict(
            os.environ, {gate_cola.TURNOS_DIR_ENV: str(Path(self.temp.name) / "turnos")})
        self._env.start()
        self.addCleanup(self._env.stop)
        self._turnos_antes = list(gate_cola._TURNOS)
        self.addCleanup(self._restaura_turnos)

    def _restaura_turnos(self):
        del gate_cola._TURNOS[:]
        gate_cola._TURNOS.extend(self._turnos_antes)

    def test_manual_rechazada_con_mensaje_que_ensena(self):
        with self.assertRaises(SystemExit) as cm:
            gate_cola.reclamar_turno(COMPLETA, entorno={})
        mensaje = str(cm.exception.code)
        for fragmento in ("entregar", "registrar-pr", "gates.jsonl",
                          "-p", "-k", "encolar"):
            self.assertIn(fragmento, mensaje, fragmento)

    def test_manual_no_toma_turno_fuera_del_worker(self):
        with self.assertRaises(SystemExit):
            gate_cola.reclamar_turno(COMPLETA, entorno={})
        self.assertEqual(gate_cola._TURNOS, self._turnos_antes)
        libre = gate_cola.intentar_turno()
        self.assertIsNotNone(libre)
        gate_cola.liberar_turno(libre)

    def test_hija_del_gate_corre_normal(self):
        modo, espera = gate_cola.reclamar_turno(
            COMPLETA, entorno={gate_cola.TURNO_HIJO_ENV: "1"})
        try:
            self.assertEqual((modo, espera), ("heredado", 0.0))
        finally:
            gate_cola.soltar_turno()
        self.assertEqual(gate_cola._TURNOS, self._turnos_antes)

    def test_con_filtro_corre_normal(self):
        for extra in (["-p", "test_x.py"], ["-k", "rapido"]):
            self.assertEqual(gate_cola.reclamar_turno(COMPLETA + extra, entorno={}),
                             (None, 0.0))

    def test_p_ancho_cuenta_como_suite_completa(self):
        # SUITE-FUERA-DE-COLA: el patrón elige 10 de 10 módulos → completa,
        # aunque el argv traiga `-p`. El directorio es el del paquete, no el `-s`.
        with tempfile.TemporaryDirectory() as d:
            for i in range(10):
                Path(d, f"test_mod{i}.py").write_text("")
            for argv in (
                ["unittest", "discover", "-s", d, "-p", "test_*.py", "-v"],
                ["unittest", "discover", "-s", d, "-p", "test*.py"],
                ["pytest", d],
                ["python_unittest.py", "afectados", "--junit", "x"],
            ):
                self.assertTrue(gate_cola.es_suite_completa(argv, directorio=d), argv)

    def test_modo_nuevo_no_existe_en_ninguna_ruta(self):
        # Que el gate sea el único que corre suites completas es lo que hace
        # imposible la duplicación: ni el guard ni el loader conocen "nuevo".
        fuente = inspect.getsource(gate_cola.reclamar_turno)
        fuente += inspect.getsource(gate_cola.soltar_turno)
        self.assertNotIn('"nuevo"', fuente)
        loader = Path(__file__).with_name("__init__.py").read_text(encoding="utf-8")
        self.assertNotIn('"nuevo"', loader)


class SuiteManualRechazadaTest(unittest.TestCase):
    def _correr_paquete(self, paquete: Path, *, marca=False, modo_file=None):
        raiz = Path(gate_cola.__file__).resolve().parents[1]
        entorno = {k: v for k, v in os.environ.items()
                   if k != gate_cola.TURNO_HIJO_ENV}
        previo = entorno.get("PYTHONPATH", "")
        entorno["PYTHONPATH"] = os.pathsep.join(
            [str(raiz / "scripts"), previo] if previo else [str(raiz / "scripts")])
        if marca:
            entorno[gate_cola.TURNO_HIJO_ENV] = "1"
        if modo_file:
            entorno["SUITE_MODO_FILE"] = str(modo_file)
        return subprocess.run(
            [sys.executable, "-m", "unittest", "discover", "-s", str(paquete),
             "-p", "test_*.py"],
            cwd=str(raiz), env=entorno, capture_output=True, text=True, timeout=120)

    @lento("lanza unittest discover en un hijo, sin red: 2 procesos ~0.1 s")
    @integracion
    def test_paquete_temporal_sin_marca_sale_duro_sin_correr_tests(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = self._correr_paquete(_paquete_de_juguete(Path(tmp)))
            self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            for fragmento in ("[suite-completa]", "-k", "encolar"):
                self.assertIn(fragmento, proc.stderr, fragmento)
            self.assertNotIn("Ran ", proc.stdout + proc.stderr)

    @lento("lanza unittest discover en un hijo con la marca: 2 tests de juguete")
    @integracion
    def test_paquete_temporal_con_marca_corre_dos_y_es_heredado(self):
        with tempfile.TemporaryDirectory() as tmp:
            modo_file = Path(tmp, "modo.txt")
            proc = self._correr_paquete(_paquete_de_juguete(Path(tmp)),
                                        marca=True, modo_file=modo_file)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertIn("Ran 2", proc.stdout + proc.stderr)
            self.assertEqual(modo_file.read_text(), "heredado")

    @integracion
    def test_discover_sin_marca_sale_distinto_de_cero_con_mensaje(self):
        raiz = Path(gate_cola.__file__).resolve().parents[1]
        entorno = {k: v for k, v in os.environ.items()
                   if k != gate_cola.TURNO_HIJO_ENV}
        proc = subprocess.run(
            [sys.executable, "-m", "unittest", "discover", "-s", "scripts/tests"],
            cwd=str(raiz), env=entorno, capture_output=True, text=True, timeout=120)
        self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("[suite-completa]", proc.stderr)
        combinado = proc.stdout + proc.stderr
        self.assertNotIn("Ran ", combinado)
        self.assertNotIn("OK", combinado)


if __name__ == "__main__":
    unittest.main()
