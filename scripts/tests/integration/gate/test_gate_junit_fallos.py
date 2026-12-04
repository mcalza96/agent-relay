"""Candados GATE-JUNIT-FALLOS: la fila del gate y el trinquete leen el JUnit.

Candado rojo (rojo-sin-fix): sobre la base, `dw/gate.py` nombra los fallos con
`_fallos_unittest`, que solo entiende unittest (`FAIL:` / `Ran N`). Con un JUnit
de vitest con 2 fallos la fila queda `fallos: None` y el trinquete no acepta
`--junit`.
"""
import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402

HERE = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
import gate.ratchet as trinquete  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

FIXTURAS = Path(HERE) / "fixtures"
DOS = FIXTURAS / "junit_dos_fallos.xml"
UNO = FIXTURAS / "junit_un_fallo.xml"
FLAKY = FIXTURAS / "junit_flaky.xml"
NOMBRES = ["a.test.ts > caso uno", "a.test.ts > caso dos"]
VIEJO = "a.test.ts > caso viejo"

# Salida de vitest: ni `Ran N` ni `FAIL:`, así que `_fallos_unittest` da None.
SALIDA_ROJO = (" FAIL  a.test.ts > caso uno\n"
               " FAIL  a.test.ts > caso dos\n"
               " Test Files  1 failed (1)\n")
SALIDA_VERDE = "Ran 2 tests in 0.010s\n\nOK\n"


@lento('repo temporal + binario real: el lector del gate corre de verdad sobre fixtures JUnit')
@salta_en_rapido
class GateJUnitFallosTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.proyecto = self.base / "app"
        self.proyecto.mkdir()
        self.gestion = self.base / "gestion"
        self.gestion.mkdir()
        self.comunes = self.base / "comunes"
        self.comunes.mkdir()
        config_local(self.proyecto).write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'junit = "reports/junit.xml"\n')
        self.filas = []

    def file(self, texto):
        fd, ruta = tempfile.mkstemp(dir=self.base)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(texto)
        return ruta

    def _git_doble(self, *args):
        if any(str(a).endswith("^{tree}") for a in args):
            return "ARBOL"
        if any("--git-common-dir" in str(a) for a in args):
            return str(self.comunes)
        return "TIP"

    def _politica(self, fixture):
        """El lector real del gate sobre una fixture copiada a un temporal."""
        temporal = self.base / ("lectura-" + fixture.stem)
        (temporal / "reports").mkdir(parents=True, exist_ok=True)
        shutil.copyfile(fixture, temporal / "reports" / "junit.xml")
        return frontera._leer_junit(str(temporal), "reports/junit.xml", str(self.proyecto))

    @contextlib.contextmanager
    def _dobles(self, codigo, salida, politica):
        with patch.multiple(dw_gate, git=self._git_doble, _commit=lambda *_: "TIP",
                            _carga_1m=lambda: 0.0, _verdes=lambda *_a, **_k: False,
                            _registrar_gate=lambda _p, f: self.filas.append(f)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)), \
             patch.object(dw_gate, "_correr_en_temporal", return_value=codigo):
            yield

    def _corre(self, codigo, salida, politica, fallos=False):
        with self._dobles(codigo, salida, politica):
            if codigo or fallos:
                with self.assertRaises(ValueError):
                    dw_gate.gate(str(self.proyecto), "SHA")
            else:
                self.assertEqual(dw_gate.gate(str(self.proyecto), "SHA"), "TIP")
        return self.filas[-1]

    # Candado rojo: antes del fix la fila queda con `fallos: None`.
    def test_rojo_con_dos_fallos_del_junit_nombra_el_test(self):
        fila = self._corre(1, SALIDA_ROJO, self._politica(DOS))
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["fallos"], NOMBRES)
        self.assertEqual(fila["junit"]["fallos"], 2)

    def test_cero_con_fallos_del_junit_nombra_y_cuenta(self):
        fila = self._corre(0, SALIDA_VERDE, self._politica(DOS), fallos=True)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["fallos"], NOMBRES)
        self.assertEqual(fila["junit"]["fallos"], 2)

    def test_flaky_suma_aviso_sin_cambiar_veredicto(self):
        fila = self._corre(0, SALIDA_VERDE, self._politica(FLAKY), fallos=True)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["junit"]["flaky"], 1)
        self.assertEqual(fila["flaky"], 1)
        self.assertTrue(any("flaky: 1" in a for a in fila["avisos"]))
        sin_flaky = self._corre(0, SALIDA_VERDE, self._politica(UNO), fallos=True)
        self.assertEqual(fila["resultado"], sin_flaky["resultado"])
        self.assertEqual(fila["fallos"], sin_flaky["fallos"])

    def test_trinquete_con_junit_conocido_da_verde(self):
        self.assertEqual(trinquete.main(["suite", "--junit", str(UNO),
                                         self.file(VIEJO + "\n")]), 0)

    def test_trinquete_con_junit_nuevo_da_rojo(self):
        self.assertEqual(trinquete.main(["suite", "--junit", str(UNO),
                                         self.file("otro.test.ts > nuevo\n")]), 1)

    def test_trinquete_acepta_junit_con_posicionales(self):
        args = ["suite", str(UNO), self.file(VIEJO + "\n"), "--junit", str(UNO)]
        self.assertEqual(trinquete.main(args), 0)

    def test_trinquete_sin_junit_sigue_leyendo_el_log(self):
        log = self.file("✖ caso viejo (3.4ms)\nℹ tests 2\n")
        self.assertEqual(trinquete.main(["suite", log, self.file("caso viejo\n")]), 0)


GEN = """\
import sys
print(' FAIL  a.test.ts > caso uno')
print(' FAIL  a.test.ts > caso dos')
print(' Test Files  1 failed (1)')
sys.exit(int(open('salida-codigo.txt', encoding='utf-8').read().strip()))
"""


@salta_en_rapido
class GateJUnitRealTest(unittest.TestCase):
    """El gate de verdad, sobre un repo temporal, deja la fila con los nombres."""

    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.repo = self.base / "app"
        self.repo.mkdir()
        self.gestion = self.base / "gestion"
        self.gestion.mkdir()
        self.corre_git("init", "-q", "-b", "main")
        self.corre_git("config", "user.email", "t@t")
        self.corre_git("config", "user.name", "t")
        self.corre_git("config", "core.hooksPath", "/dev/null")
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "python3 gen.py"\n'
            'junit = "reports/junit.xml"\n')
        (self.repo / "gen.py").write_text(GEN)
        (self.repo / "salida-codigo.txt").write_text("1")
        (self.repo / "reports").mkdir()
        shutil.copyfile(DOS, self.repo / "reports" / "junit.xml")
        self.corre_git("add", ".")
        self.corre_git("commit", "-qm", "base")
        self.sha = self.corre_git("rev-parse", "HEAD")
        self.lock = patch.dict(os.environ, {
            "VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")})
        self.lock.start()
        self.addCleanup(self.lock.stop)

    def corre_git(self, *args):
        """Git directo del fixture; vive fuera del test (T1)."""
        return subprocess.run(["git", "-C", str(self.repo), *args],
                              capture_output=True, text=True, check=True).stdout.strip()

    @lento('gate real sobre repo temporal: corre el gate y lee la fila del JUnit')
    def test_fila_real_del_gate_nombra_los_fallos_del_junit(self):
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(ValueError):
            dw_gate.gate(str(self.repo), self.sha)
        filas = [json.loads(l) for l in (self.gestion / ".sesiones" / "gates.jsonl")
                 .read_text().splitlines() if l.strip()]
        fila = filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["fallos"], NOMBRES)
        self.assertEqual(fila["junit"]["fallos"], 2)
        self.assertNotIn("gate-", self.corre_git("worktree", "list"))


if __name__ == "__main__":
    unittest.main()
