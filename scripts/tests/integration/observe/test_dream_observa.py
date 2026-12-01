"""OBSERVA: `dream.py observa` mide los mecanismos de MECANISMOS.md desde logs.

Cada mecanismo con fuente tiene caso con logs inyectados; cada ciego tiene
caso con el log ausente (sale ciego sin fallar). Rojo sin el cambio:
`dream` no trae `observa_*` (AttributeError) y el CLI `observa` sale 2.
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
from unittest import mock

from integracion import integracion
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.join(HERE, "..", "..")
import observe.dream as dream  # noqa: E402
import observe.observe as observa  # noqa: E402


BLOQ = "\n".join([
    '2026-11-18T14:54:00.565Z ses_a "grep -rn x scripts 2>&1" segundo-plano',
    '2026-11-18T15:14:15.953Z ses_a "ls inbox" segundo-plano',
    '2026-11-18T15:34:23.891Z ses_b "sleep 20; echo" sleep-umbral sleep 20 > 5',
    '2026-11-19T02:53:00.169Z ses_a "python3 scripts/relay.py inbox read inbox/ PM-x" segundo-plano',
    '2026-11-19T10:00:00.000Z ses_c "kill 123 2>/dev/null" kill-ajeno pid 123',
    "linea rota sin comillas",
]) + "\n"

GATES = [
    {"inicio": "2026-11-19T17:24:07-03:00", "proyecto": "p", "ticket": "A",
     "pr": 1, "duracion_s": 100, "resultado": "ok"},
    {"inicio": "2026-11-19T18:00:00-03:00", "proyecto": "p", "ticket": "B",
     "pr": 2, "duracion_s": 200, "resultado": "ok",
     "avisos": ["gate sin reporte de tests: declara junit"]},
    {"inicio": "2026-11-19T20:14:06-03:00", "proyecto": "p", "ticket": None,
     "pr": None, "duracion_s": 140, "resultado": "rojo"},
    {"inicio": "2026-11-20T09:00:00-03:00", "proyecto": "p", "ticket": "C",
     "pr": 3, "duracion_s": 300, "resultado": "ok"},
]

TICKS = "\n".join([
    "2026-11-20T10:00:00-03:00 tick omitido: candado de lanzamientos tomado",
    "2026-11-20T10:05:00-03:00 tick omitido: candado de lanzamientos tomado",
    "2026-11-20T10:10:00-03:00 tick omitido: candado de lanzamientos tomado",
]) + "\n"

WAKES = "\n".join([
    "2026-11-18 11:53 -0300 PO woke ses_a for M-1",
    "2026-11-18 12:13 -0300 PM-calidad woke ses_b for M-2 M-3",
]) + "\n"

WAKE_BLOQ = "PM-calidad M-9\nPM-ejecutable M-10\nPM-calidad M-11\n"

BUZON_PM = """# Inbox of PM-calidad

| Id | From | Sent | Message | Read |
|---|---|---|---|---|
| M-1 | PO | 2026-11-18 11:50 -0300 | hola | 2026-11-18 11:52 -0300 |
| M-2 | PO | 2026-11-18 12:00 -0300 | otro | 2026-11-18 12:04 -0300 |
| M-3 | PO | 2026-11-18 12:10 -0300 | sin leer | unread |
"""

ZOMBIS = "\n".join([
    "2026-11-20T10:00:00-03:00 zombis=15",
    "2026-11-20T10:01:00-03:00 zombis=900 reinicio sin trabajo vivo",
]) + "\n"

VIGILANTE = "2026-11-20T10:00:00-03:00 destrabe ses_x T1\n"


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        os.makedirs(os.path.join(self.gestion, ".sesiones"))

    def tearDown(self):
        self.tmp.cleanup()

    def log(self, rel, texto):
        path = os.path.join(self.gestion, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(texto)

    def gates(self, filas=None):
        self.log(".sesiones/gates.jsonl", "\n".join(
            json.dumps(f) for f in (GATES if filas is None else filas)) + "\n")


class TestBloqueos(Base):
    def test_segundo_plano_por_dia(self):
        self.log("inbox/.bloqueos.log", BLOQ)
        r = observa.observa_bloqueos(BLOQ)
        self.assertEqual(r["por_dia"]["2026-11-18"]["segundo_plano"], 2)
        self.assertEqual(r["por_dia"]["2026-11-19"]["segundo_plano"], 1)

    def test_solo_lectura_candidatos(self):
        r = observa.observa_bloqueos(BLOQ)
        self.assertEqual(r["solo_lectura"], 2)
        self.assertEqual(r["inbox_read"], 1)

    def test_otras_reglas(self):
        r = observa.observa_bloqueos(BLOQ)
        self.assertEqual(r["por_regla"].get("sleep-umbral"), 1)
        self.assertEqual(r["por_regla"].get("kill-ajeno"), 1)

    def test_no_parsean_no_tumba(self):
        r = observa.observa_bloqueos(BLOQ)
        self.assertEqual(r["no_parsean"], 1)

    def test_segundo_plano_con_comillas_sin_escapar(self):
        # Línea pre-DREAM-F7: el cmd trae `"` y `firmas` la corta mal;
        # la cola `segundo-plano` manda igual.
        texto = ('2026-11-18T15:14:07.565Z ses_a "grep -rn "import x" . 2>&1 " '
                 'segundo-plano\n')
        r = observa.observa_bloqueos(texto)
        self.assertEqual(r["segundo_plano"], 1)
        self.assertEqual(r["por_regla"], {"segundo-plano": 1})

    def test_regla_vieja_con_comillas_se_recupera_por_cola(self):
        texto = ('2026-11-18T18:45:42.412Z ses_a "pkill -f "suite.log" '
                 '&& echo "x"" pkill-bloqueado\n')
        r = observa.observa_bloqueos(texto)
        self.assertEqual(r["por_regla"], {"pkill-bloqueado": 1})
        self.assertEqual(r["segundo_plano"], 0)

    def test_question_cuenta(self):
        texto = ('2026-11-19T10:00:00.000Z ses_a "pregunta" question\n'
                 + BLOQ)
        r = observa.observa_bloqueos(texto)
        self.assertEqual(r["por_regla"].get("question"), 1)

    def test_espera_vacia_cuenta_como_regla(self):
        texto = ('2026-11-19T10:00:00.000Z ses_a "true" espera-vacia true\n'
                 + BLOQ)
        r = observa.observa_bloqueos(texto)
        self.assertEqual(r["por_regla"].get("espera-vacia"), 1)


class TestGates(Base):
    def test_resumen(self):
        r = observa.observa_gates(GATES)
        self.assertEqual(r["n"], 4)
        self.assertEqual(r["rojos"], 1)
        self.assertEqual(r["mediana_s"], 170)

    def test_cola_pr_nulo(self):
        r = observa.observa_gates(GATES)
        self.assertEqual(r["cola_n"], 1)
        self.assertEqual(r["cola_rojos"], 1)

    def test_sin_reporte(self):
        r = observa.observa_gates(GATES)
        self.assertEqual(r["sin_reporte"], 1)

    def _g(self, **cambios):
        base = {"inicio": "2026-11-19T20:14:06-03:00", "proyecto": "p",
                "ticket": None, "pr": None, "duracion_s": 128,
                "resultado": "rojo", "carga_1m": 3.84}
        base.update(cambios)
        return base

    def test_cache_no_suma_rojo(self):
        filas = [self._g(resultado="cache"), self._g(resultado="rojo")]
        r = observa.observa_gates(filas)
        self.assertEqual(r["rojos"], 1)

    def test_ok_incremental_no_suma_rojo(self):
        filas = [self._g(resultado="ok-incremental",
                         etapa="incremental"),
                 self._g(resultado="rojo")]
        self.assertEqual(observa.observa_gates(filas)["rojos"], 1)

    def test_rojo_sin_fix_no_suma_rojo(self):
        filas = [self._g(resultado="rojo", etapa="rojo-sin-fix"),
                 self._g(resultado="rojo")]
        self.assertEqual(observa.observa_gates(filas)["rojos"], 1)

    def test_top_fallos_y_rojos_sin_fallos(self):
        filas = [self._g(resultado="rojo",
                         fallos=["FAIL: test_x (t.Test.test_x)"]),
                 self._g(resultado="rojo",
                         fallos=["FAIL: test_x (t.Test.test_x)"]),
                 self._g(resultado="rojo")]
        r = observa.observa_gates(filas)
        self.assertEqual(r["rojos"], 3)
        self.assertEqual(r["sin_fallos"], 1)
        self.assertEqual(r["top_fallos"],
                         [{"test": "FAIL: test_x (t.Test.test_x)",
                           "n": 2}])

    def test_arboles_con_rojo_y_verde(self):
        filas = [self._g(resultado="rojo", tree="aaa"),
                 self._g(resultado="ok", tree="aaa"),
                 self._g(resultado="ok", tree="bbb")]
        r = observa.observa_gates(filas)
        self.assertEqual(r["arboles"], 2)
        self.assertEqual(r["arboles_mixtos"], 1)


class TestWakes(Base):
    def test_wakes_por_dia_y_buzon(self):
        r = observa.observa_wakes(WAKES)
        self.assertEqual(r["wakes"], 2)
        self.assertEqual(r["lineas"], 2)
        self.assertEqual(r["por_dia"], {"2026-11-18": 2})
        self.assertEqual(r["por_buzon"], {"PO": 1, "PM-calidad": 1})

    def test_wakes_otras_no_cuentan_como_wake(self):
        texto = WAKES + "2026-11-18 11:54 -0300 claude skipped: x\n"
        r = observa.observa_wakes(texto)
        self.assertEqual(r["wakes"], 2)
        self.assertEqual(r["lineas"], 3)
        self.assertEqual(r["otras"], {"claude/skipped:": 1})

    def test_wake_bloqueos_por_buzon(self):
        r = observa.observa_wake_bloqueos(WAKE_BLOQ)
        self.assertEqual(r["total"], 3)
        self.assertEqual(r["por_buzon"], {"PM-calidad": 2, "PM-ejecutable": 1})

    def test_ack_mediana_por_buzon(self):
        self.log("inbox/PM-calidad.md", BUZON_PM)
        r = observa.observa_ack(self.gestion)
        self.assertEqual(r["PM-calidad"]["n"], 2)
        self.assertEqual(r["PM-calidad"]["mediana_s"], 180)


class TestPresentesAusentes(Base):
    def test_zombis_presente(self):
        r = observa.observa_zombis(ZOMBIS)
        self.assertEqual(r["max_dia"], {"2026-11-20": 900})
        self.assertEqual(r["reinicios"], 1)

    def test_zombis_ausente_es_ciego(self):
        self.assertIsNone(observa.observa_zombis(None))

    def test_vigilante_presente(self):
        r = observa.observa_vigilante(VIGILANTE)
        self.assertEqual(r["destrabes"], 1)

    def test_vigilante_ausente_es_ciego(self):
        self.assertIsNone(observa.observa_vigilante(None))


@integracion
@lento('git real: historial del repo temporal para clasificar escapes')
class TestGit(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.join(self.tmp.name, "repo")
        os.makedirs(self.repo)
        self._ejecutar_git("init")
        self._ejecutar_git("config", "user.email", "t@t.t")
        self._ejecutar_git("config", "user.name", "t")
        self.escribir("a.txt", "uno\n")
        self._ejecutar_git("add", "a.txt")
        self._ejecutar_git("commit", "-m", "Integra BASE (BASE--PM-x) en pm/x")
        # origen sin PR mencionado
        self.escribir("a.txt", "uno\ndos\n")
        self._ejecutar_git("commit", "-am", "cambia a sin PR")
        # fix con mencion: atribuye por mensaje
        self.escribir("a.txt", "uno\ndos\ntres\n")
        self._ejecutar_git("commit", "-am", "fix: corrige a (#9)")

    def tearDown(self):
        self.tmp.cleanup()

    def _ejecutar_git(self, *args):
        """Git del fixture (helper, no del test: regla T1)."""
        subprocess.run(["git", *args], cwd=self.repo, check=True,
                       capture_output=True, text=True)

    def escribir(self, nombre, texto):
        with open(os.path.join(self.repo, nombre), "w",
                  encoding="utf-8") as f:
            f.write(texto)

    def test_escapes_clasifica_mencion_blame_y_sin_atribuir(self):
        self.escribir("a.txt", "uno\ndos\ntres\ncuatro\n")
        self._ejecutar_git("commit", "-am", "revert: vuelve atras")
        fijos = observa.observa_escapes(self.repo, dias=30)
        por_titulo = {f["titulo"]: f for f in fijos}
        self.assertEqual(por_titulo["fix: corrige a (#9)"]["pr"], 9)
        claves = set(por_titulo)
        self.assertIn("revert: vuelve atras", claves)
        self.assertIn(por_titulo["revert: vuelve atras"]["pr"],
                      ("sin atribuir", 9))


class TestEntregas(Base):
    def test_recibos_por_estado(self):
        self.log("inbox/.lanzar/T--PM-x--1.delivery", json.dumps(
            {"status": "closed", "pr": 1,
             "despliegue": {"estado": "sin_estado"}}))
        self.log("inbox/.lanzar/U--PM-x--2.delivery", json.dumps(
            {"status": "delivered", "pr": 2,
             "despliegue": {"estado": "desplegado"}}))
        r = observa.observa_entregas(self.gestion)
        self.assertEqual(r["total"], 2)
        self.assertEqual(r["por_status"], {"closed": 1, "delivered": 1})
        self.assertEqual(r["sin_desplegar"], 1)


@integracion
@lento('git real: repo aislado para medir escapes del CLI de observa')
class TestCli(Base):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        # Aislamiento del historial (ACELERAR-DREAM-OBSERVA): la tabla
        # leía el git del checkout vía `observa._repo_dream` y cada caso
        # pagaba el `git log` del historial real. El temporal no tiene
        # `.git`: `observa_escapes` falla en voz baja y la fila 20 sale
        # CIEGA sin consultar el checkout.
        self.repo_checkout = os.path.realpath(observa._repo_dream())
        self.repo_aislado = tempfile.mkdtemp(
            prefix="observa-sin-historial-")
        self.addCleanup(shutil.rmtree, self.repo_aislado, True)
        parche = mock.patch.object(observa, "_repo_dream",
                                   return_value=self.repo_aislado)
        parche.start()
        self.addCleanup(parche.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def escribir(self, rel, texto):
        path = os.path.join(self.gestion, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(texto)

    def _preparar_repo_aislado(self):
        """Prepara el repo aislado del fixture antes de espiar (regla T1)."""
        subprocess.run(["git", "init"], cwd=self.repo_aislado, check=True,
                       capture_output=True)
        subprocess.run(["git", "-c", "user.email=t@t.t", "-c", "user.name=t",
                        "commit", "--allow-empty", "-m", "fix: base"],
                       cwd=self.repo_aislado, check=True, capture_output=True)

    def test_observa_mide_y_ciega(self):
        self.escribir("inbox/.bloqueos.log", BLOQ)
        self.escribir(".sesiones/gates.jsonl",
                     "\n".join(json.dumps(f) for f in GATES) + "\n")
        self.escribir("inbox/.lanzar/tick.log", TICKS)
        self.escribir("inbox/.wakes.log", WAKES)
        self.escribir("inbox/.wake-bloqueos.log", WAKE_BLOQ)
        self.escribir("inbox/PM-calidad.md", BUZON_PM)
        salida = observa.observa(self.gestion)
        self.assertIn("1 segundo-plano: bloqueos=3", salida)
        # D9: 4, 10, 19 y 21 se eliminan sin renumerar el resto del catálogo.
        for eliminado in ("candado", "buzon-relay", "pre-push", "pr-vida"):
            self.assertNotIn(" " + eliminado + ":", salida)
        self.assertIn("14 candados-neto: CIEGO", salida)
        self.assertIn("24 head-exacto: CIEGO", salida)
        self.assertIn("cache=0", salida)
        self.assertIn("suites-por-PR:", salida)

    def test_observa_sin_logs_sale_ciego_sin_fallar(self):
        salida = observa.observa(self.gestion)
        self.assertIn("CIEGO", salida)

    def test_observa_flaky_mide_arboles_con_rojo_y_verde(self):
        filas = [
            {"inicio": "2026-11-19T17:24:07-03:00", "proyecto": "p",
             "ticket": "A", "pr": 1, "duracion_s": 100, "resultado": "ok",
             "tree": "aaa"},
            {"inicio": "2026-11-19T18:00:00-03:00", "proyecto": "p",
             "ticket": "B", "pr": 2, "duracion_s": 200, "resultado": "rojo",
             "fallos": ["FAIL: test_x"], "tree": "aaa"},
        ]
        self.escribir(".sesiones/gates.jsonl",
                     "\n".join(json.dumps(f) for f in filas) + "\n")
        salida = observa.observa(self.gestion)
        self.assertIn("18 suite:", salida)
        self.assertIn("flaky: 1 árboles con rojo y verde de 1", salida)

    def test_zombis_en_inbox_no_sale_ciego(self):
        """Rojo sin el fix: observa buscaba `.zombis-pty.log` en la raíz de la
        gestión, pero el escritor lo deja en `inbox/`. La fila 8 debe medir,
        no decir CIEGO, con el log presente en su ruta real.
        """
        self.escribir("inbox/.zombis-pty.log",
                      "2026-11-20T10:00:00-03:00 zombis=15\n")
        salida = observa.observa(self.gestion)
        self.assertIn("8 zombis: max=", salida)
        self.assertNotIn("8 zombis: CIEGO", salida)

    def test_cli_uso(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = dream.main(["observa"])
        self.assertEqual(rc, 2)
        self.assertIn("observa", dream.USO.format(prog="dream.py"))

    def test_cli_tabla(self):
        self.escribir("inbox/.bloqueos.log", BLOQ)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = dream.main(["observa", self.gestion])
        self.assertEqual(rc, 0)
        self.assertIn("1 segundo-plano: bloqueos=3", buf.getvalue())

    def test_tabla_y_cli_no_lanzan_subprocesos(self):
        """Candado de costo: `observa()` no lanza git; `observa escapes` sí."""
        self.escribir("inbox/.bloqueos.log", BLOQ)
        self.escribir(".sesiones/gates.jsonl",
                      "\n".join(json.dumps(f) for f in GATES) + "\n")
        vistos = []
        real_run = subprocess.run

        def espia(*args, **kwargs):
            cmd = list(args[0] if args else kwargs.get("args", []))
            if cmd[:1] == ["git"]:
                vistos.append(os.path.realpath(
                    kwargs.get("cwd") or os.getcwd()))
            return real_run(*args, **kwargs)

        def prohibido(*args, **kwargs):
            raise AssertionError("observa() lanzó un subproceso")

        with mock.patch.object(subprocess, "run", side_effect=prohibido):
            observa.observa(self.gestion)
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = dream.main(["observa", self.gestion])
            self.assertEqual(rc, 0)
        self.assertEqual(vistos, [])

        # `escapes` sí corre git, y solo en el repo aislado del fixture.
        self._preparar_repo_aislado()
        with mock.patch.object(subprocess, "run", side_effect=espia):
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = dream.main(["observa", "escapes", self.gestion])
            self.assertEqual(rc, 0)
        self.assertIn("20 escapes:", buf.getvalue())
        self.assertTrue(vistos)
        for cwd in vistos:
            self.assertEqual(cwd, os.path.realpath(self.repo_aislado))



class TestTablaUnica(Base):
    """Candados del refactor: una tabla, registros del catálogo, sin subprocess."""

    def test_filas_alimentadas_con_sus_registros(self):
        self.log(".sesiones/reap.jsonl", "\n".join(json.dumps(f) for f in [
            {"ts": 1795402685.9, "duracion_s": 12, "sesiones": 3},
            {"ts": 1795402700.1, "duracion_s": 8, "sesiones": 2},
        ]) + "\n")
        filas = list(GATES) + [
            {"inicio": "2026-11-19T21:00:00-03:00", "etapa": "incremental",
             "resultado": "ok-incremental", "modo": "incremental",
             "duracion_s": 5},
            {"inicio": "2026-11-19T22:00:00-03:00", "etapa": "main-post-merge",
             "sha": "abc123", "resultado": "ok"},
            {"inicio": "2026-11-19T23:00:00-03:00", "etapa": "rojo-sin-fix",
             "resultado": "rojo"},
            {"inicio": "2026-11-19T20:30:00-03:00", "etapa": "entrega",
             "ticket": "Z", "resultado": "ok"},
        ]
        self.gates(filas)
        salida = observa.observa(self.gestion)
        for fila in ("7 reap-sweep:", "15 rojo-sin-fix:",
                     "17 gate-rapido:", "22 merge-al-dia:"):
            self.assertIn(fila, salida)
            self.assertNotIn(fila + " CIEGO", salida)
        snap = observa.indicadores(self.gestion)
        for clave in ("reap_sweep", "rojo_sin_fix", "gate_rapido",
                      "merge_al_dia", "tasa_devoluciones"):
            self.assertFalse(snap[clave]["ciego"], clave)

    def test_cada_indicador_se_declara_una_sola_vez(self):
        import ast
        ruta = os.path.join(HERE, "..", "observe/observe.py")
        with open(ruta, encoding="utf-8") as f:
            arbol = ast.parse(f.read())
        tablas = [n for n in arbol.body if isinstance(n, ast.Assign)
                  and any(getattr(t, "id", None) == "INDICADORES"
                          for t in n.targets)]
        self.assertEqual(len(tablas), 1)
        filas = [e for e in tablas[0].value.elts if isinstance(e, ast.Call)]
        claves = [e.args[1].value for e in filas]
        self.assertEqual(len(claves), len(set(claves)))
        self.assertEqual(set(claves), set(observa.indicadores(self.gestion)))
        nums = [e.args[0].value for e in filas
                if e.args[0].value is not None]
        self.assertEqual(len(nums), len(set(nums)))
        self.assertNotIn(4, nums)
        self.assertNotIn(10, nums)
        self.assertNotIn(19, nums)
        self.assertNotIn(21, nums)

    def test_ciego_sale_del_catalogo(self):
        salida = observa.observa(self.gestion)
        self.assertIn("7 reap-sweep: CIEGO (falta .sesiones/reap.jsonl)", salida)
        self.assertIn("8 zombis: CIEGO (falta inbox/.zombis-pty.log)", salida)
        self.assertIn("6 vigilante: CIEGO (falta inbox/.vigilante-turnos.log)", salida)
        self.assertIn("14 candados-neto: CIEGO (falta .sesiones/aprobaciones.jsonl)", salida)

if __name__ == "__main__":
    unittest.main()
