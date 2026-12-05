"""ROJO-SIN-FIX-GENERICO: el control de rojo sin el fix vale en cualquier lenguaje.

Con `rojo = "sh run.sh {tests}"` en el proyecto fixture, los tests elegidos por
`tests_glob` se superponen sobre la base sin mirar la extensión y los corre ese
comando: la fila es `rojo`/`ok` (detecta/no-detecta), nunca `excepcion`. Sin la
clave, agent-relay sigue con `python3 -m unittest` y módulos punteados.
"""
import contextlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

_AQUI = Path(__file__).resolve().parent
from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

# El proceso del gate puede traer un `gestion` viejo (sin los lectores) y los
# fixtures usan stubs: cargo el del árbol por ruta, sin depender del orden.
_espec = importlib.util.spec_from_file_location("gestion", script("gestion"))
gestion = importlib.util.module_from_spec(_espec)
_espec.loader.exec_module(gestion)

import python_unittest as adaptador  # noqa: E402 -- el gate lo corre con adapters/gate en el path

from core import receipt_contract as contrato  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402 -- conteo se dobla: el pin hermético no corre el puente
from gate import red as comandos_rojo  # noqa: E402  CORTE-CAPAS-CORE: casa nueva
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

RUN = ("#!/bin/sh\n"
       "junit=resultados.xml\n"
       "total=0\n"
       "casos=''\n"
       'for t in "$@"; do\n'
       '  test -f "$t" || { echo "sin archivo: $t"; exit 2; }\n'
       '  if sh "$t"; then\n'
       '    casos="$casos<testcase classname=\\"ts\\" name=\\"$t\\" time=\\"0.001\\"/>\\n"\n'
       '  else\n'
       '    casos="$casos<testcase classname=\\"ts\\" name=\\"$t\\" time=\\"0.001\\"><failure message=\\"fallo\\"/></testcase>\\n"\n'
       '  fi\n'
       '  total=$((total + 1))\n'
       "done\n"
       'printf \'<testsuite name="ts" tests="%s">\\n%s</testsuite>\\n\' "$total" "$casos" > "$junit"\n'
       '[ "$total" -eq 0 ] && exit 5\n'
       'grep -q failure "$junit" && exit 1\n'
       "exit 0\n")
DETECTA = "echo '[ts] corrido'\ngrep -q '=> 2' src.ts\n"
PASA = "echo '[ts] corrido'\ngrep -q 'export const f' src.ts\n"


class SinClaveTest(unittest.TestCase):
    """Sin `rojo`: el caso conocido de agent-relay da exactamente lo de hoy."""

    def test_lectores_y_argv_sin_clave(self):
        with tempfile.TemporaryDirectory() as td, \
                patch.dict(sys.modules, {"gestion": gestion}), \
                patch.dict(os.environ, {"PYTHONPATH": "/falso/wt/scripts"}):
            config_local(td).write_text(
                'gate = "python3 -m unittest discover -s scripts/tests"\n')
            self.assertIsNone(contrato.rojo(td))
            self.assertEqual(contrato.tests_glob(td), contrato.TESTS_GLOB_DEFAULT)
            rutas = ["scripts/tests/test_x.py", "lib/a.test.ts"]
            self.assertEqual([p for p in rutas if contrato.es_test(td, p)], rutas)
            with patch("gestion.gate", return_value="python3 -m unittest discover -s scripts/tests"):
                comando, extra, corridos = comandos_rojo.comando_rojo(td, ["scripts/tests/test_x.py"])
            self.assertEqual((comando, extra, corridos),
                             ("python3 -m unittest test_x",
                              {"PYTHONPATH": "scripts/tests"},
                              ["test_x"]))

    def test_incremental_y_rojo_no_heredan_pythonpath(self):
        vistos = {}
        def espia(p, t, c, **kw):
            vistos["extra"] = kw.get("extra_env")
            return 0, "", None
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {"PYTHONPATH": "/falso"}), \
                patch.object(dw_gate, "_exigir_junit", lambda p: None), patch.object(dw_gate, "_commit", lambda p, t: t), \
                patch.object(dw_gate, "git", lambda p, *a: "a"), patch.object(dw_gate, "_comando_incremental", lambda c, m: (["u"], "scripts/tests")), \
                patch.object(dw_gate, "_correr_en_temporal", side_effect=espia), patch.object(adaptador, "_junit_de_config", return_value="j.xml"), patch.object(adaptador, "_correr", return_value=0), patch.object(frontera, "conteo", lambda r: {}):
            with self.assertRaises(ValueError):
                dw_gate._gate_incremental(td, "t", ["m"], base="b")
            adaptador._rojo(["t.py"]); self.assertEqual(os.environ["PYTHONPATH"], os.getcwd())
        self.assertEqual(vistos["extra"], {"PYTHONPATH": "scripts/tests"})


@salta_en_rapido
@lento('fixture git real con .ts falso ejecutado por sh')
class RojoGenericoTest(unittest.TestCase):
    """Proyecto fixture con rojo propio y un test `.ts` falso (git y `sh` reales)."""

    def setUp(self):
        self.gestiones = patch.dict(sys.modules, {"gestion": gestion})
        self.gestiones.start()
        self.addCleanup(self.gestiones.stop)
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = base / "app"
        self.repo.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\n'
            'rojo = "sh run.sh {tests}"\n'
            'tests_glob = "tests/*.spec.ts"\n'
            'junit = "resultados.xml"\n')
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@t")
        self.git("config", "user.name", "t")
        self.base = self.commit({"src.ts": "export const f = () => 1;\n", "run.sh": RUN})
        self.lock = patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(base / "candado")})
        self.lock.start()
        self.addCleanup(self.lock.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], capture_output=True, text=True,
                              check=True).stdout.strip()

    def commit(self, archivos):
        for ruta, texto in archivos.items():
            destino = Path(self.repo, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(texto)
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def filas(self):
        ruta = Path(self.gestion, ".sesiones", "gates.jsonl")
        if not ruta.is_file():
            return []
        return [json.loads(l) for l in ruta.read_text().splitlines() if l.strip()]

    def vereditos(self):
        comun = Path(self.git("rev-parse", "--path-format=absolute", "--git-common-dir"))
        ruta = comun / "scrum-rojo-verde"
        if not ruta.is_file():
            return []
        return [json.loads(l)["veredicto"] for l in ruta.read_text().splitlines() if l.strip()]

    def test_test_ts_detecta_el_cambio_y_deja_fila_rojo(self):
        head = self.commit({"src.ts": "export const f = () => 2;\n",
                            "tests/detecta.spec.ts": DETECTA})
        fuera = io.StringIO()
        with contextlib.redirect_stdout(fuera):
            self.assertIsNone(dw_gate._rojo_sin_fix(str(self.repo), self.base, head,
                                                    ticket="T", pr=1))
        self.assertIn("[ts] corrido", fuera.getvalue())  # el .ts se superpuso y lo corrió `rojo`
        self.assertNotIn("sin archivo", fuera.getvalue())
        fila = self.filas()[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertNotIn("motivo", fila)
        self.assertEqual(self.vereditos(), ["detecta"])

    def test_test_ts_que_pasa_deja_fila_ok_sin_excepcion(self):
        head = self.commit({"src.ts": "export const f = () => 2;\n",
                            "tests/tautologico.spec.ts": PASA})
        with self.assertRaisesRegex(ValueError, "los tests del PR pasan sobre la base"):
            dw_gate._rojo_sin_fix(str(self.repo), self.base, head, ticket="T", pr=2)
        self.assertEqual([f["resultado"] for f in self.filas()], ["ok"])
        self.assertEqual(self.vereditos(), [])

    def test_tests_glob_decide_que_se_pasa_al_rojo(self):
        rutas = ["scripts/tests/test_x.py", "tests/detecta.spec.ts"]
        tests = [p for p in rutas if contrato.es_test(str(self.repo), p)]
        self.assertEqual(tests, ["tests/detecta.spec.ts"])
        self.assertEqual(contrato.rojo(str(self.repo)), "sh run.sh {tests}")
        comando, extra, corridos = comandos_rojo.comando_rojo(str(self.repo), rutas)
        self.assertEqual((comando, extra, corridos),
                         ("sh run.sh tests/detecta.spec.ts", None, tests))


if __name__ == "__main__":
    unittest.main()
