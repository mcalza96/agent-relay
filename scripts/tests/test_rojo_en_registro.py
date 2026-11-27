"""Candados ROJO-EN-REGISTRO: el rojo-sin-fix corre en registrar-pr, acotado.

- Solo los módulos de test que el PR agrega o modifica sobre la base, nunca la
  suite completa (la corrida con el gate completo tiene 0 llamadas).
- Caché por (base, head): el segundo registro del mismo par hace 0 corridas;
  base o head distintos invalidan la caché.
- Sin tests nuevos o modificados → rechazo o excepción declarada; si los tests
  pasan sin el fix → rechazo (salvo excepción de refactor con --sin-rojo).
- Si la corrida acotada no corrió ningún test (QTEST-4 fusionado: código 5 o
  "Ran 0 tests") → rechazo "vacia" sin cachear: un pase vacuo no confirma rojo.
- En mergear, --sin-rojo deja de existir como flag; un registro sin rojo y sin
  excepción no se mergea.
- La revalidación del head (pull_identity) corre fuera del candado.

Los unitarios usan dobles (sin git ni CLI reales); la integración que necesita
la máquina real va marcada con @salta_en_rapido.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dw import aprobaciones as dw_aprobaciones  # noqa: E402
from dw import cierre as dw_cierre, entrega as dw_entrega, gate as dw_gate, nucleo as dw_nucleo, registro as dw_registro  # noqa: E402
import dev_worktree as dw  # noqa: E402
import gate_cola  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402
from test_dev_worktree import DevWorktreeFixture  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40
MAIN = "c" * 40


class RojoEnRegistroTest(unittest.TestCase):
    """Unitarios con dobles: ni git ni unittest reales."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.commondir = Path(self.tmp.name) / "common"
        self.commondir.mkdir()
        self.temporal = Path(self.tmp.name) / "temporal"
        self.temporal.mkdir()
        self.difflines = []
        self.headfiles = []
        self.corridas = []
        self.envs = []
        self.salida_acotada = ""
        self.politica = None  # resumen del JUnit de la corrida acotada
        self.codigo = 1
        self.filas = []
        git_gate = patch.object(dw_gate, "git", side_effect=self.git_falso)
        git_gate.start()
        self.addCleanup(git_gate.stop)
        git_nucleo = patch.object(dw_nucleo, "git", side_effect=self.git_falso)
        git_nucleo.start()
        self.addCleanup(git_nucleo.stop)
        correr = patch.object(dw_gate, "_correr_en_temporal", side_effect=self.correr_falso)
        correr.start()
        self.addCleanup(correr.stop)
        fila = patch.object(dw_gate, "_registrar_gate",
                             side_effect=lambda proyecto, f: self.filas.append(f))
        fila.start()
        self.addCleanup(fila.stop)
        gate = patch.object(dw_gate, "gate", side_effect=AssertionError("el rojo nunca corre la suite completa"))
        gate.start()
        self.addCleanup(gate.stop)

    def git_falso(self, repo, *args):
        if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
            return str(self.commondir)
        if args[0] == "rev-parse" and args[1].endswith("^{commit}"):
            return args[1][:-9]
        if args[0] == "rev-parse" and ":" in args[1]:
            # ROJO-REUSO R2: el reúso compara blobs (`H:ruta`); el doble
            # modela blob = rev:ruta: mismo rev → mismo blob, rev distinto
            # (par distinto) → blob distinto → invalida, como antes.
            return "blob-de-" + args[1]
        if args[0] == "diff":
            return "\n".join(self.difflines)
        if args[0] == "ls-tree":
            return "\n".join(self.headfiles)
        if args[0] == "show":
            return "import unittest\n"
        raise AssertionError(f"git inesperado: {args}")

    def correr_falso(self, project, tip, comando, preparar=None, tope=None, despues=None,
                     extra_env=None):
        self.corridas.append(comando)
        self.envs.append(extra_env)
        if preparar is not None:
            preparar(str(self.temporal))
        return self.codigo, self.salida_acotada, self.politica

    def rojo(self, **kwargs):
        return dw_gate._rojo_sin_fix("proyecto", BASE, HEAD, **kwargs)

    def test_detecta_cachea_y_nunca_corre_la_suite(self):
        self.difflines = ["pkg/test_x.py"]
        self.headfiles = ["pkg/test_x.py"]
        self.assertIsNone(self.rojo(ticket="T-1", pr=1))
        self.assertEqual(len(self.corridas), 1)
        self.assertIn("pkg.test_x", self.corridas[0])
        self.assertNotIn("discover", self.corridas[0])
        self.assertEqual([(f["etapa"], f["resultado"], f["cache"]) for f in self.filas],
                         [("rojo-sin-fix", "rojo", None)])
        with patch.object(dw_gate, "_correr_en_temporal",
                          side_effect=AssertionError("el par cacheado no re-corre")):
            self.assertIsNone(self.rojo(ticket="T-1", pr=1))
        # ROJO-REUSO: el cacheado no re-corre pero deja fila auditable (exacta).
        self.assertEqual([(f["etapa"], f["resultado"], f["cache"]) for f in self.filas],
                         [("rojo-sin-fix", "rojo", None), ("rojo-sin-fix", "rojo", "exacta")])

    def test_par_distinto_invalida_la_cache(self):
        self.difflines = ["pkg/test_x.py"]
        self.headfiles = ["pkg/test_x.py"]
        self.assertIsNone(self.rojo())
        self.assertEqual(len(self.corridas), 1)
        with patch.object(dw_gate, "_commit", side_effect=[BASE, "d" * 40]):
            self.assertIsNone(dw_gate._rojo_sin_fix("proyecto", BASE, "d" * 40))
        self.assertEqual(len(self.corridas), 2)

    def test_sin_tests_rechaza_y_excepcion_declara(self):
        self.difflines = ["pkg/a.py"]
        self.headfiles = ["pkg/a.py"]
        with self.assertRaisesRegex(ValueError, "--sin-rojo"):
            self.rojo()
        self.assertEqual((self.corridas, self.filas), ([], []))
        motivo = "refactor: movimiento puro sin cambio de comportamiento"
        self.assertEqual(self.rojo(sin_rojo=motivo), motivo)
        self.assertEqual(self.corridas, [])  # la excepción no corre nada
        self.assertEqual([(f["etapa"], f["resultado"], f["motivo"]) for f in self.filas],
                         [("rojo-sin-fix", "excepcion", motivo)])
        with patch.object(dw_gate, "_correr_en_temporal",
                          side_effect=AssertionError("la excepción cacheada no corre")):
            self.assertEqual(self.rojo(sin_rojo=motivo), motivo)
        with self.assertRaisesRegex(ValueError, '--sin-rojo'):
            self.rojo()  # la excepción se declara en cada registro

    def test_tests_que_pasan_rechazan_salvo_excepcion(self):
        self.difflines = ["pkg/test_x.py"]
        self.headfiles = ["pkg/test_x.py"]
        self.codigo = 0
        with self.assertRaisesRegex(ValueError, "pasan sobre la base"):
            self.rojo()
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas], [("rojo-sin-fix", "ok")])
        motivo = "refactor: movimiento puro verificado a mano"
        self.assertEqual(self.rojo(sin_rojo=motivo), motivo)  # la excepción cubre el pasa-en-base

    def test_suite_vacia_rechaza_igual_que_pase_vacuo(self):
        # QTEST-4 fusionado con el rojo acotado: módulos que corren 0 tests
        # (código 5 o "Ran 0 tests") no son rojo confirmado; rechaza con
        # "ningún test" y deja su fila "vacia" sin cachear.
        self.difflines = ["pkg/test_x.py"]
        self.headfiles = ["pkg/test_x.py"]
        self.codigo = 5
        with self.assertRaisesRegex(ValueError, "no corrió ningún test"):
            self.rojo(ticket="T-1", pr=1)
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas], [("rojo-sin-fix", "vacia")])
        self.assertEqual(len(self.corridas), 1)  # la vacía no se cachea: re-corre
        with self.assertRaisesRegex(ValueError, "no corrió ningún test"):
            self.rojo(ticket="T-1", pr=1)
        self.assertEqual(len(self.corridas), 2)

    def test_tope_rechaza_y_no_cachea(self):
        self.difflines = ["pkg/test_x.py"]
        self.headfiles = ["pkg/test_x.py"]
        with patch.object(dw_gate, "_correr_en_temporal", side_effect=dw_gate.TopeExcedido("colgado")):
            with self.assertRaisesRegex(ValueError, "excedió el tope"):
                self.rojo()
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas], [("rojo-sin-fix", "tope")])
        with patch.object(dw_gate, "_correr_en_temporal", side_effect=dw_gate.TopeExcedido("colgado")):
            with self.assertRaisesRegex(ValueError, "excedió el tope"):
                self.rojo()
        self.assertEqual(len(self.filas), 2)  # el tope no se cachea: no prueba nada

    def test_acotada_usa_el_dirdesc_de_la_suite(self):
        # ROJO-IMPORT 1: lo que carga en la completa carga en la acotada. Con
        # gate discovery sobre scripts/tests, la acotada corre el stem con
        # PYTHONPATH=scripts/tests (no el punteado desde la raíz, que no
        # resuelve `from integracion import ...`).
        self.difflines = ["scripts/tests/test_x.py"]
        self.headfiles = ["scripts/tests/test_x.py"]
        with patch("gestion.gate",
                   return_value="python3 -m unittest discover -s scripts/tests"):
            self.assertIsNone(self.rojo(ticket="T-1", pr=1))
        self.assertEqual(self.corridas, ["python3 -m unittest test_x"])
        self.assertIn("scripts/tests", (self.envs[0] or {}).get("PYTHONPATH", ""))

    def test_import_roto_no_cuenta_como_rojo(self):
        # ROJO-IMPORT 2: un test que no carga no detecta nada. Rechaza con
        # «el test no carga sobre la base: <error>», deja fila "carga" y no
        # cachea (re-corre, igual que vacía y tope).
        self.difflines = ["scripts/tests/test_x.py"]
        self.headfiles = ["scripts/tests/test_x.py"]
        self.salida_acotada = (
            "ERROR: test_x (unittest.loader._FailedTest.test_x)\n"
            "Traceback (most recent call last):\n"
            '  File "x", line 1, in <module>\n'
            "ModuleNotFoundError: No module named 'integracion'\n"
            "\nRan 1 test in 0.001s\n\nFAILED (errors=1)\n")
        with self.assertRaisesRegex(ValueError, "el test no carga sobre la base"):
            self.rojo(ticket="T-1", pr=1)
        with self.assertRaisesRegex(ValueError, "No module named 'integracion'"):
            self.rojo(ticket="T-1", pr=1)
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas],
                         [("rojo-sin-fix", "carga"), ("rojo-sin-fix", "carga")])
        self.assertEqual(len(self.corridas), 2)  # la carga no se cachea: re-corre

    def test_import_del_modulo_que_agrega_el_pr_es_rojo_legitimo(self):
        # ROJO-IMPORT 2 (carve-out): si lo ausente es justo lo que agrega el
        # PR, sin el fix no puede cargar: rojo legítimo, se cachea y lo dice.
        self.difflines = ["pkg/nuevo.py", "pkg/test_x.py"]
        self.headfiles = ["pkg/nuevo.py", "pkg/test_x.py"]
        self.salida_acotada = (
            "ERROR: test_x (unittest.loader._FailedTest.test_x)\n"
            "Traceback (most recent call last):\n"
            '  File "x", line 1, in <module>\n'
            "ModuleNotFoundError: No module named 'nuevo'\n"
            "\nRan 1 test in 0.001s\n\nFAILED (errors=1)\n")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertIsNone(self.rojo(ticket="T-1", pr=1))
        self.assertIn("rojo legítimo", buf.getvalue())
        self.assertEqual([(f["etapa"], f["resultado"], f["cache"]) for f in self.filas],
                         [("rojo-sin-fix", "rojo", None)])
        with patch.object(dw_gate, "_correr_en_temporal",
                          side_effect=AssertionError("el legítimo ya se cacheó")):
            self.assertIsNone(self.rojo(ticket="T-1", pr=1))

    def test_fallo_por_asercion_sigue_siendo_rojo(self):
        # ROJO-IMPORT 3: un test que carga y falla por aserción sí detecta.
        self.difflines = ["pkg/test_x.py"]
        self.headfiles = ["pkg/test_x.py"]
        self.salida_acotada = (
            "FAIL: test_algo (pkg.test_x.TestX.test_algo)\n"
            "Traceback (most recent call last):\n"
            '  File "x", line 1, in test_algo\n'
            "AssertionError: 1 != 2\n"
            "\nRan 1 test in 0.001s\n\nFAILED (failures=1)\n")
        self.assertIsNone(self.rojo(ticket="T-1", pr=1))
        self.assertEqual([(f["etapa"], f["resultado"], f["cache"]) for f in self.filas],
                         [("rojo-sin-fix", "rojo", None)])

    def test_fallo_real_mas_carga_sigue_siendo_rojo(self):
        # ROJO-JUNIT-CON-ERRORES (decisión del dueño): se invierte el aserto.
        # Un fallo real ya NO tapa un error ilegítimo: cada error del JUnit pasa
        # por el clasificador y, si uno no cita lo que agrega el diff, rechaza.
        # Reemplazo 1:1 del candado 2 de test_rojo_junit_con_errores.py.
        declarado = patch("dw.contrato.rojo", return_value="python3 -m unittest {tests}")
        declarado.start()
        self.addCleanup(declarado.stop)
        self.difflines = ["pkg/test_x.py", "pkg/test_y.py"]
        self.headfiles = ["pkg/test_x.py", "pkg/test_y.py"]
        self.politica = ({"tests": 2, "fallos": 2, "fallidos": 1, "errores": 1,
                          "saltados": 0, "flaky": 0, "lentos": [],
                          "nombres": ["test_y (unittest.loader._FailedTest.test_y)",
                                      "test_algo (pkg.test_x.TestX.test_algo)"],
                          "errores_mensajes": ["list index out of range"]}, [])
        self.salida_acotada = (
            "ERROR: test_y (unittest.loader._FailedTest.test_y)\n"
            "Traceback (most recent call last):\n"
            '  File "y", line 1, in <module>\n'
            "IndexError: list index out of range\n"
            "FAIL: test_algo (pkg.test_x.TestX.test_algo)\n"
            "Traceback (most recent call last):\n"
            '  File "x", line 1, in test_algo\n'
            "AssertionError: 1 != 2\n"
            "\nRan 2 tests in 0.001s\n\nFAILED (failures=1, errors=1)\n")
        with self.assertRaisesRegex(ValueError, "el test no carga sobre la base"):
            self.rojo(ticket="T-1", pr=1)
        with self.assertRaisesRegex(ValueError,
                                    "1 de 1 errores no es legítimo: list index out of range"):
            self.rojo(ticket="T-1", pr=1)
        self.assertEqual([(f["etapa"], f["resultado"]) for f in self.filas],
                         [("rojo-sin-fix", "carga"), ("rojo-sin-fix", "carga")])

    def test_superpone_los_tests_del_head_sobre_la_base(self):
        self.difflines = ["pkg/test_x.py", "pkg/a.py"]
        self.headfiles = ["pkg/test_x.py", "pkg/a.py"]
        self.assertIsNone(self.rojo())
        self.assertTrue((self.temporal / "pkg" / "test_x.py").is_file())
        self.assertFalse((self.temporal / "pkg" / "a.py").exists())  # producción no se superpone

    def test_mergear_acciones_dueno_sin_decision_rechaza(self):
        # Reemplaza al obsoleto `test_mergear_sin_rojo_es_opcion_desconocida`:
        # `mergear` ya declara `--sin-rojo`/`--candados-ok` (enmienda D-51).
        # Con el permiso del dueño declarado pero sin decisión que lo cite,
        # el comando rechaza con el error de `roles.exigir_decision_dueno`.
        config = self.temporal / ".agent-relay" / "proyecto.toml"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text('[roles.dueno]\nbuzon = "dueno"\n'
                          'acciones = ["sin-rojo", "candados-ok"]\n')
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "dueno"}):
            for flag in ("--sin-rojo", "--candados-ok"):
                with self.assertRaisesRegex(ValueError, "exige una decisión del dueño"):
                    dw.main(["mergear", str(self.temporal), "--pr", "1",
                             flag, "M-42: motivo sin decisión registrada"])

    def test_registrar_pr_declara_sin_rojo(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            with self.assertRaises(SystemExit) as ctx:
                dw.main(["registrar-pr", "--help"])
        self.assertEqual(ctx.exception.code, 0)
        self.assertIn("--sin-rojo", buf.getvalue())

    def test_mergear_exige_rojo_o_excepcion(self):
        with self.assertRaisesRegex(ValueError, "sin rojo"):
            dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD}, 1)
        dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD,
                                    "rojo": {"base": BASE, "head": HEAD}}, 1)
        dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD, "sin_rojo": "refactor"}, 1)
        with self.assertRaisesRegex(ValueError, "sin rojo"):
            dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD,
                                        "rojo": {"base": BASE, "head": "f" * 40}}, 1)


@salta_en_rapido
class RojoEnRegistroIntegracionTest(DevWorktreeFixture, unittest.TestCase):
    """Con la máquina real: orden del candado y flujo punta a punta."""

    def test_revalidacion_del_head_fuera_del_candado(self):
        # El pull_identity que revalida el head corre fuera de launch_lock:
        # ninguna de sus llamadas ve el candado tomado.
        e = self.launch()
        sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        nivel = [0]
        real_lock = inbox.launch_lock

        @contextlib.contextmanager
        def espiar_lock(root):
            nivel[0] += 1
            try:
                with real_lock(root):
                    yield
            finally:
                nivel[0] -= 1

        estados = []
        original = pr_watch.pull_identity

        def espiar_pull(project, number, **kwargs):
            estados.append(nivel[0])
            return original(project, number, **kwargs)

        with patch.object(inbox, "launch_lock", side_effect=espiar_lock), \
                patch.object(pr_watch, "pull_identity", side_effect=espiar_pull):
            # Fase 1 directa (sin el dren del fixture: este test observa el
            # encolado y drena a mano para ver dónde corre cada llamada).
            self.pr_number, self.pr_sha, self.pr_branch = 1, sha, e["branch"]
            self.approve_head(1, sha)
            resultado = dw_registro.register_pr(str(self.root), e["id"], 1, sha)
        # GATE-COLA: registrar-pr encola; el registro observa y la
        # revalidación corre en el worker, también fuera del candado.
        self.assertEqual(resultado["status"], "gate-encolado")
        self.assertEqual(resultado["pr_head"], sha)
        self.assertEqual(estados, [0])
        with patch.object(inbox, "launch_lock", side_effect=espiar_lock), \
                patch.object(pr_watch, "pull_identity", side_effect=espiar_pull), \
                patch.object(dw_aprobaciones, "encolar_merge",
                             return_value={"estado": "merge-encolado", "gate_pedido": "G-2"}):
            # El gate verde encola el merge; se dobla para medir solo este gate.
            hechos = gate_cola.avanzar(str(self.root.parent))
        self.assertEqual(hechos, [(resultado["gate_pedido"], "ok")])
        self.assertEqual(estados, [0, 0])  # registro + revalidación, ambas fuera

    def test_registro_sin_tests_rechaza_y_excepcion_cierra(self):
        e = self.launch()
        solo = Path(e["directory"]) / "solo.txt"
        solo.write_text("sin tests\n")
        self.git("add", "solo.txt", repo=e["directory"])
        self.git("commit", "-qm", "cambio sin tests", repo=e["directory"])
        sha = self.git("rev-parse", "HEAD", repo=e["directory"])
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        with self.assertRaisesRegex(ValueError, "no agrega ni modifica tests"):
            self.register_pr(e, sha)
        motivo = "refactor: movimiento puro verificado a mano"
        pedido = dw_registro.register_pr(str(self.root), e["id"], 1, sha, sin_rojo=motivo)
        # GATE-COLA: la excepción cierra en el worker, no en el proceso.
        self.assertEqual(pedido["status"], "gate-encolado")
        with patch.object(dw_aprobaciones, "encolar_merge",
                          return_value={"estado": "merge-encolado", "gate_pedido": "G-2"}):
            # El gate verde encola el merge; se dobla para medir solo este gate.
            hechos = gate_cola.avanzar(str(self.root.parent))
        self.assertEqual(hechos, [(pedido["gate_pedido"], "ok")])
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e["id"]).read_text())
        self.assertEqual(recibo["sin_rojo"], motivo)
        filas = [json.loads(linea) for linea in
                 (self.root.parent / ".sesiones" / "gates.jsonl").read_text().splitlines()
                 if json.loads(linea).get("etapa") == "rojo-sin-fix"]
        self.assertEqual([(f["resultado"], f["motivo"]) for f in filas], [("excepcion", motivo)])


if __name__ == "__main__":
    unittest.main()
