#!/usr/bin/env python3
"""ROJO-SIN-FIX-AISLADO2: toda corrida carga el paquete de tests antes que ningún módulo.

Los candados corren el adapter como subproceso, sobre un repo fixture con un
paquete `scripts/tests` propio: con la variable de repo quitada del entorno,
`rojo`, `correr -- <módulo>` y `afectados` ven el aislamiento del `__init__.py`.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(SCRIPTS.parent / "adapters" / "gate"))
import python_unittest as adaptador  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import repite  # noqa: E402
from dw.fallos import _leer_junit_xml  # noqa: E402
from gate_cola import MENSAJE_SUITE_MANUAL  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

ADAPTER = SCRIPTS.parent / "adapters" / "gate" / "python_unittest.py"

INIT = """\
import os, sys, tempfile
import gestion  # M-4287: solo resuelve si el padre del paquete está en sys.path
_log = os.environ.get("AISLADO_INIT_LOG")
if _log:
    with open(_log, "a", encoding="utf-8") as f:
        f.write("init\\n")
os.environ["SCRUM_TEST_REPO"] = "repo-bajo-prueba"
os.environ["SCRUM_SKILL"] = "skill-aislada"
_home = tempfile.mkdtemp(prefix="home-tests-")
os.environ["HOME"] = _home
with open(os.path.join(_home, "marca"), "w", encoding="utf-8") as f:
    f.write("init-corro")
import gate_cola as _turnos
try:
    _modo, _espera = _turnos.reclamar_turno(sys.argv)
except SystemExit as _salida:
    sys.stderr.write(str(_salida.code) + "\\n")
    os._exit(1)
"""

OBSERVA = """\
import json, os, sys, unittest
class Observa(unittest.TestCase):
    def test_ve(self):
        with open(os.environ["AISLADO_SALIDA"], "w", encoding="utf-8") as f:
            json.dump({"repo": os.environ.get("SCRUM_TEST_REPO"),
                       "skill": os.environ.get("SCRUM_SKILL"),
                       "home": os.environ.get("HOME"),
                       "marca": open(os.path.join(os.environ["HOME"], "marca")).read(),
                       "id_tests": id(sys.modules["tests"]) if "tests" in sys.modules else None}, f)
"""

IDS = """\
import os, sys, unittest
{importa}
class Ids(unittest.TestCase):
    def test_id(self):
        with open(os.environ["AISLADO_IDS"], "a", encoding="utf-8") as f:
            f.write(str(id(sys.modules.get("tests"))) + "\\n")
"""

GATE_COLA = """\
import os
TURNOS_DIR_ENV = "GATE_COLA_TURNOS_DIR"
def reclamar_turno(argv, entorno=None):
    descubre = "discover" in list(argv)[1:]
    with open(os.environ["AISLADO_TURNO_LOG"], "a", encoding="utf-8") as f:
        f.write("reclamar:" + ("descubre" if descubre else "no-descubrimiento") + "\\n")
    if descubre:
        raise SystemExit({mensaje!r})
    return None, 0.0
def soltar_turno():
    pass
""".format(mensaje=MENSAJE_SUITE_MANUAL)


@integracion
@lento('adapter como subproceso con fixture git y HOME temporal')
class AislamientoCadaCorridaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.raiz = Path(self.tmp.name)
        (self.raiz / "scripts" / "tests").mkdir(parents=True)
        (self.raiz / ".scrum.toml").write_text('junit = "junit.xml"\n', encoding="utf-8")
        (self.raiz / "scripts" / "gestion.py").write_text("", encoding="utf-8")
        (self.raiz / "scripts" / "gate_cola.py").write_text(GATE_COLA, encoding="utf-8")
        (self.raiz / "scripts" / "tests" / "__init__.py").write_text(INIT, encoding="utf-8")
        self.salida = self.raiz / "salida.json"
        self.init_log = self.raiz / "init.log"
        self.ids = self.raiz / "ids.log"
        self.turno_log = self.raiz / "turno.log"

    def _modulo(self, nombre, fuente):
        (self.raiz / "scripts" / "tests" / f"{nombre}.py").write_text(fuente, encoding="utf-8")

    def _correr(self, argv, pythonpath=""):
        env = os.environ.copy()
        for clave in ("SCRUM_TEST_REPO", "SCRUM_SKILL", "SCRUM_GESTION",
                      "GATE_COLA_TURNO_HIJO", "PYTHONPATH"):
            env.pop(clave, None)
        env["PYTHONPATH"] = pythonpath
        env["AISLADO_SALIDA"] = str(self.salida)
        env["AISLADO_INIT_LOG"] = str(self.init_log)
        env["AISLADO_IDS"] = str(self.ids)
        env["AISLADO_TURNO_LOG"] = str(self.turno_log)
        return subprocess.run([sys.executable, str(ADAPTER), *argv], cwd=self.raiz,
                              env=env, capture_output=True, text=True, timeout=60)

    def _reiniciar(self):
        for archivo in (self.salida, self.init_log, self.ids, self.turno_log):
            archivo.unlink(missing_ok=True)

    def _git(self, *args):
        return subprocess.run(["git", "-C", str(self.raiz), *args], check=True,
                              capture_output=True, text=True).stdout.strip()

    def _commit(self, mensaje):
        self._git("-c", "user.name=t", "-c", "user.email=t@t", "add", ".")
        self._git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", mensaje)
        return self._git("rev-parse", "HEAD")

    def _preparar_git(self):
        self._git("init", "-q", "-b", "main")
        base = self._commit("base")
        (self.raiz / "scripts" / "mod.py").write_text("VALOR = 2\n", encoding="utf-8")
        head = self._commit("head")
        return base, head

    def test_rojo_y_regate_aislan_sin_depender_de_la_seleccion(self):
        self._modulo("test_observa", OBSERVA)
        comandos = (
            (["rojo", "scripts/tests/test_observa.py"], ""),
            (["correr", "--junit", "junit.xml", "--", "test_observa"],
             str(self.raiz / "scripts" / "tests")),
        )
        for argv, pythonpath in comandos:
            with self.subTest(argv=argv):
                self._reiniciar()
                proc = self._correr(argv, pythonpath)
                self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                visto = json.loads(self.salida.read_text(encoding="utf-8"))
                self.assertEqual(visto["repo"], "repo-bajo-prueba")
                self.assertEqual(visto["skill"], "skill-aislada")
                self.assertEqual(visto["marca"], "init-corro")
                self.assertTrue(visto["home"].startswith(
                    os.path.join(tempfile.gettempdir(), "home-tests-")))

    def test_paquete_corre_una_sola_vez_con_y_sin_import_tests(self):
        self._modulo("test_sin_import", IDS.format(importa=""))
        self._modulo("test_con_import", IDS.format(importa="import tests  # noqa: F401"))
        proc = self._correr(["rojo", "scripts/tests/test_sin_import.py",
                             "scripts/tests/test_con_import.py"])
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(len(self.init_log.read_text(encoding="utf-8").splitlines()), 1)
        ids = self.ids.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(ids), 2)
        self.assertEqual(ids[0], ids[1])
        self.assertIn('tests="2"', (self.raiz / "junit.xml").read_text(encoding="utf-8"))

    def test_regresion_m4287_carga_sin_module_not_found(self):
        self._modulo("test_sin_import", IDS.format(importa=""))
        proc = self._correr(["rojo", "scripts/tests/test_sin_import.py"])
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertNotIn("No module named 'gestion'", proc.stderr)
        self.assertEqual(len(self.init_log.read_text(encoding="utf-8").splitlines()), 1)

    def test_seleccion_con_bootstrap_queda_aislada(self):
        arbol = {"scripts/mod.py": "",
                 "scripts/tests/test_directo.py": "import mod\n",
                 "scripts/tests/test_boot.py": "import tests\n"}

        def falso_git(project, *args):
            if args[:3] == ("diff", "--name-only", "--no-renames"):
                return "scripts/mod.py\n"
            if args[:3] == ("ls-tree", "-r", "--name-only"):
                return "\n".join(arbol)
            if args[0] == "show":
                return arbol[args[1].split(":", 1)[1]]
            raise AssertionError(args)

        with patch.object(adaptador, "_git", side_effect=falso_git), \
             patch.object(adaptador, "_compartidos", return_value=set()):
            elegidos, motivo = adaptador._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        # G-898: el bootstrap a mano sigue en la selección; sin él,
        # test_dev_worktree.py::test_seleccion_gate_incluye_el_bootstrap_de_la_suite
        # exige ['test_00_boot', 'test_foo'] y el gate queda rojo (log 8f65eb86).
        self.assertEqual(elegidos, ["test_boot", "test_directo"])

        self._modulo("test_directo", "import mod\n" + OBSERVA)
        self._modulo("test_boot", "import tests\n" + IDS.format(importa=""))
        (self.raiz / "scripts" / "mod.py").write_text("VALOR = 1\n", encoding="utf-8")
        base, head = self._preparar_git()
        proc = self._correr(["afectados", "--junit", "junit.xml", "--base", base,
                             "--head", head, "--dir", "scripts/tests"],
                            str(self.raiz / "scripts" / "tests"))
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("[afectados] test_boot test_directo", proc.stdout)
        self.assertEqual(json.loads(self.salida.read_text(encoding="utf-8"))["repo"],
                         "repo-bajo-prueba")

    def test_rechazo_incremental_nombra_el_test_fallido(self):
        """El silencio de G-898: el log nombró el FAIL, la fila dijo «sin nombres»."""
        self._modulo("test_nombrado", """\
import unittest
class Falla(unittest.TestCase):
    def test_de_verdad(self):
        self.assertEqual(1, 2)
""")
        proc = self._correr(["correr", "--junit", "junit.xml", "--", "test_nombrado"],
                            str(self.raiz / "scripts" / "tests"))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        resumen, aviso = _leer_junit_xml(str(self.raiz / "junit.xml"))
        self.assertIsNone(aviso)
        nombres = resumen["nombres"]
        self.assertEqual(nombres, ["test_nombrado.Falla > test_de_verdad"])

        fila = {"sha": "abc123456789", "resultado": "rojo", "fallos": nombres}
        with patch.object(dw_gate, "_filas_gate", return_value=[fila]), \
             patch.object(dw_gate, "git", return_value="destino123"), \
             patch.object(repite, "rojo_en_arbol", return_value={"fallos": []}):
            estado, detalle, heredados = dw_gate._rojo_heredado(
                "proyecto", "destino", "abc123456789", ValueError("gate rojo"))
        self.assertEqual(estado, "rojo")
        self.assertIsNone(heredados)
        self.assertIn("test_nombrado.Falla > test_de_verdad", detalle)
        self.assertNotIn("sin nombres", detalle)

    def test_turno_no_cambia(self):
        self._modulo("test_observa", OBSERVA)
        comandos = (
            (["rojo", "scripts/tests/test_observa.py"], ""),
            (["correr", "--junit", "junit.xml", "--", "test_observa"],
             str(self.raiz / "scripts" / "tests")),
        )
        for argv, pythonpath in comandos:
            proc = self._correr(argv, pythonpath)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(self.turno_log.read_text(encoding="utf-8").splitlines(),
                         ["reclamar:no-descubrimiento", "reclamar:no-descubrimiento"])
        proc = self._correr(["correr", "--junit", "junit.xml", "--",
                             "discover", "-s", "scripts/tests"])
        self.assertEqual(proc.returncode, 1)
        self.assertIn(MENSAJE_SUITE_MANUAL, proc.stderr)


if __name__ == "__main__":
    unittest.main()
