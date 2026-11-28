"""Candados ROJO-UNA-VEZ: el rojo-sin-fix se evalúa una vez por head, ni por un
main que avanzó ni en paralelo.

El veredicto se cachea por head (la base no entra en la clave): una consulta
repetida ni corre ni deja fila. Un solo registro a la vez por head
(`.sesiones/rojo-<sha12>.lock`): el segundo espera y lee la caché del primero.
Cada corrida real trae `base`, `head` y `cache` None.
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402

from dw import gate as dw_gate  # noqa: E402
from dw import rojo as dw_rojo  # noqa: E402
import repo_base  # noqa: E402

TEST_QUE_DETECTA = "import unittest, src\nclass T(unittest.TestCase):\n    def test_f(self): self.assertEqual(src.f(), 2)\n"


@salta_en_rapido
class ConjuntosCompartidosTest(unittest.TestCase):
    """`_m_p_compartidos` devuelve M, P y COMPARTIDOS tocados (con git real, sin suites)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = str(Path(self.tmp.name) / "app")
        self.b0 = repo_base.clonar(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", self.repo, *args], capture_output=True, text=True,
                              check=True).stdout.strip()

    def commit(self, files):
        for ruta, texto in files.items():
            destino = Path(self.repo, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(texto)
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def test_devuelve_m_p_y_tocados(self):
        self.git("checkout", "-qb", "pr")
        h = self.commit({"mio.txt": "mio\n"})
        self.git("checkout", "-q", "main")
        b1 = self.commit({"ajeno.txt": "ajeno\n", "scripts/dev_worktree.py": "x\n"})
        from dw import contrato
        compartidos = {"scripts/dev_worktree.py", "scripts/tests/__init__.py",
                       "scripts/tests/integracion.py", "scripts/verificar-commit.sh", ".scrum.toml"}
        with patch.object(contrato, "compartidos", return_value=compartidos):
            m, p, tocados = dw_gate._m_p_compartidos(self.repo, self.b0, b1, self.b0, h)
        self.assertEqual(m, {"ajeno.txt", "scripts/dev_worktree.py"})
        self.assertEqual(p, {"mio.txt"})
        self.assertEqual(tocados, ["scripts/dev_worktree.py"])


@salta_en_rapido
class RojoReusoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = str(base / "app")
        repo_base.clonar(self.repo)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.repo, ".scrum.toml").write_text('gestion = "%s"\n' % self.gestion)
        self.b0 = self.commit({"src.py": "def f(): return 1\n", "test_base.py": (
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))\n")})
        self.git("checkout", "-qb", "pr")
        self.h0 = self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_QUE_DETECTA})
        self.git("checkout", "-q", "main")

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", self.repo, *args], capture_output=True, text=True,
                              check=True).stdout.strip()

    def commit(self, files):
        for ruta, texto in files.items():
            Path(self.repo, ruta).write_text(texto)
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def rojo(self, base, head, **kwargs):
        return dw_gate._rojo_sin_fix(self.repo, base, head, ticket="T", pr=7, **kwargs)

    def filas(self):
        ruta = Path(self.gestion, ".sesiones", "gates.jsonl")
        return [json.loads(l) for l in ruta.read_text().splitlines()
                if json.loads(l).get("etapa") == "rojo-sin-fix"]

    def _main_avanza_y_pr_se_pone_al_dia(self):
        b1 = self.commit({"otro.txt": "main avanza\n"})
        self.git("checkout", "-q", "pr")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "merge", "-q", "-m", "sync main", "main")
        h1 = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        return b1, h1

    @lento("git real: repo temporal con la rama del PR y una corrida acotada de unittest")
    def test_dos_consultas_mismo_head_una_corrida_una_fila(self):
        # ROJO-SIN-FIX-UNA-VEZ (test rojo b): dos consultas seguidas sobre el
        # mismo head dejan una sola corrida y una sola fila (hoy la segunda
        # deja otra fila `exacta`).
        with patch.object(dw_gate, "_correr_en_temporal",
                          wraps=dw_gate._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(self.b0, self.h0))
            self.assertIsNone(self.rojo(self.b0, self.h0))
        self.assertEqual(correr.call_count, 1)
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["base"], filas[0]["head"], filas[0]["cache"], filas[0]["resultado"]),
                         (self.b0, self.h0, None, "rojo"))

    def test_main_ajeno_reusa_sin_correr(self):
        # El head ya evaluado no vuelve a correr ni deja fila aunque main avance
        # (la base no entra en la clave del veredicto).
        self.assertIsNone(self.rojo(self.b0, self.h0))
        b1 = self.commit({"ajeno.txt": "nada que ver\n"})
        with patch.object(dw_gate, "_correr_en_temporal",
                          wraps=dw_gate._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(b1, self.h0))
        self.assertEqual(correr.call_count, 0)
        self.assertEqual(len(self.filas()), 1)

    def test_main_toca_pr_recorre(self):
        # Main avanza tocando un archivo del PR y el PR se pone al día con una
        # fusión: es otro head, así que se evalúa de nuevo (una vez, con fila).
        self.assertIsNone(self.rojo(self.b0, self.h0))
        b1, h1 = self._main_avanza_y_pr_se_pone_al_dia()
        with patch.object(dw_gate, "_correr_en_temporal",
                          wraps=dw_gate._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(b1, h1))
            self.assertIsNone(self.rojo(b1, h1))
        self.assertEqual(correr.call_count, 1)
        fila = self.filas()[-1]
        self.assertEqual((fila["base"], fila["head"], fila["cache"]), (b1, h1, None))

    def test_cambia_test_recorre(self):
        # Head nuevo (cambia un test del PR): se evalúa de nuevo, con su fila.
        self.assertIsNone(self.rojo(self.b0, self.h0))
        self.git("checkout", "-q", "pr")
        h1 = self.commit({"test_src.py": TEST_QUE_DETECTA.replace("src.f(), 2", "src.f(), 999")})
        self.git("checkout", "-q", "main")
        with patch.object(dw_gate, "_correr_en_temporal",
                          wraps=dw_gate._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(self.b0, h1))
        self.assertEqual(correr.call_count, 1)
        fila = self.filas()[-1]
        self.assertEqual((fila["base"], fila["head"], fila["cache"]), (self.b0, h1, None))

    def test_filas_traen_base_head_cache(self):
        # Cada corrida real trae base, head y cache None; la consulta repetida
        # no deja fila; la excepción deja una fila auditable y sigue exigiendo
        # el motivo en cada registro.
        self.assertIsNone(self.rojo(self.b0, self.h0))
        self.assertIsNone(self.rojo(self.b0, self.h0))
        self.assertEqual([(f["base"], f["head"], f["cache"]) for f in self.filas()],
                         [(self.b0, self.h0, None)])
        head_solo = self.commit({"solo.txt": "sin tests\n"})
        self.assertEqual(self.rojo(self.b0, head_solo, sin_rojo="solo formato"), "solo formato")
        self.assertEqual(self.rojo(self.b0, head_solo, sin_rojo="solo formato"), "solo formato")
        with self.assertRaises(ValueError):
            self.rojo(self.b0, head_solo)
        fila = self.filas()[-1]
        self.assertEqual(len(self.filas()), 2)
        self.assertEqual((fila["resultado"], fila["base"], fila["head"], fila["cache"], fila["motivo"]),
                         ("excepcion", self.b0, head_solo, None, "solo formato"))

    def test_pr_sin_tests_no_reusa_veredicto_ajeno(self):
        # Técnica R2.1 (bloqueante, M-984): el veredicto (B0, H0) es del PR,
        # no de main. Main mergea el PR (B1) y PR-B sale de B1 cambiando solo
        # src_b.py, SIN tests: es otro head, corre y falla por falta de tests.
        self.assertIsNone(self.rojo(self.b0, self.h0))
        self.git("-c", "user.name=t", "-c", "user.email=t@t",
                 "merge", "-q", "--no-ff", "-m", "merge pr", "pr")
        b1 = self.git("rev-parse", "HEAD")
        self.git("checkout", "-qb", "pr-b")
        hb = self.commit({"src_b.py": "def g(): return 1\n"})
        with patch.object(dw_gate, "_correr_en_temporal",
                          wraps=dw_gate._correr_en_temporal) as correr:
            with self.assertRaises(ValueError) as ctx:
                self.rojo(b1, hb)
        self.assertIn("no agrega ni modifica tests", str(ctx.exception))
        self.assertEqual(correr.call_count, 0)
        self.assertEqual([f for f in self.filas() if f["head"] == hb], [])

    def test_merge_de_main_con_test_ajeno_reusa(self):
        # H1 = merge de main en H0: es otro head. Ya no se reusa el veredicto de
        # H0 entre heads: se evalúa H1 una vez y deja su fila (cache None).
        self.assertIsNone(self.rojo(self.b0, self.h0))
        self.git("checkout", "-q", "main")
        b1 = self.commit({"test_base.py": (
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))  # ajeno\n")})
        self.git("checkout", "-q", "pr")
        self.git("-c", "user.name=t", "-c", "user.email=t@t",
                 "merge", "-q", "-m", "sync main", "main")
        h1 = self.git("rev-parse", "HEAD")
        with patch.object(dw_gate, "_correr_en_temporal",
                          wraps=dw_gate._correr_en_temporal) as correr:
            self.assertIsNone(self.rojo(b1, h1))
        self.assertEqual(correr.call_count, 1)
        fila = self.filas()[-1]
        self.assertEqual((fila["base"], fila["head"], fila["cache"], fila["resultado"]),
                         (b1, h1, None, "rojo"))


@salta_en_rapido
class RojoCandadoHuerfanoTest(unittest.TestCase):
    """Menor 1 (técnica R2): un lock sin pid legible y viejo se reclama, no gira."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = str(base / "app")
        os.makedirs(self.repo)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.repo, ".scrum.toml").write_text('gestion = "%s"\n' % self.gestion)

    def tearDown(self):
        self.tmp.cleanup()

    def test_candado_huerfano_sin_pid_se_reclama(self):
        head = "ab" * 20
        lock = dw_rojo._candado_rojo_ruta(self.repo, head)
        os.makedirs(os.path.dirname(lock), exist_ok=True)
        os.mkdir(lock)
        viejo = time.time() - (dw_rojo._CANDADO_ROJO_HUERFANO_S + 60)
        os.utime(lock, (viejo, viejo))
        dw_gate._tomar_candado_rojo(self.repo, head)  # vuelve, no gira para siempre
        try:
            with open(os.path.join(lock, "pid"), encoding="utf-8") as f:
                self.assertEqual(f.read().strip(), str(os.getpid()))
        finally:
            dw_gate._soltar_candado_rojo(self.repo, head)
        self.assertFalse(os.path.exists(lock))


@salta_en_rapido
class RojoConcurrenteTest(unittest.TestCase):
    """Candado 4: dos registros concurrentes del mismo head corren el rojo una sola vez."""

    DRIVER = ("import sys; from dw import gate as dw_gate; "
              "r = dw_gate._rojo_sin_fix(sys.argv[1], sys.argv[2], sys.argv[3], "
              "ticket='T', pr=7); print('DETECTA' if r is None else r)")

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(self.tmp.name)
        self.repo = str(base / "app")
        repo_base.clonar(self.repo)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.repo, ".scrum.toml").write_text('gestion = "%s"\n' % self.gestion)
        self.b0 = self.commit({"src.py": "def f(): return 1\n", "test_base.py": (
            "import unittest, src\nclass B(unittest.TestCase):\n    def test_existe(self): self.assertTrue(callable(src.f))\n")})
        self.h0 = self.commit({"src.py": "def f(): return 2\n", "test_src.py": TEST_QUE_DETECTA})

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-C", self.repo, *args], capture_output=True, text=True,
                              check=True).stdout.strip()

    def commit(self, files):
        for ruta, texto in files.items():
            Path(self.repo, ruta).write_text(texto)
            self.git("add", ruta)
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def test_concurrentes_corren_una_vez(self):
        scripts = str(Path(__file__).resolve().parents[1])
        env = dict(os.environ, PYTHONPATH=scripts)
        args = [sys.executable, "-c", self.DRIVER, self.repo, self.b0, self.h0]
        p1 = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              text=True, env=env)
        p2 = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              text=True, env=env)
        try:
            o1, e1 = p1.communicate(timeout=240)
            o2, e2 = p2.communicate(timeout=240)
        except subprocess.TimeoutExpired:
            p1.kill()
            p2.kill()
            raise
        self.assertEqual((p1.returncode, p2.returncode), (0, 0), f"{e1}\n{e2}")
        # El ganador vuelca la salida de la corrida; el que reusa solo imprime.
        # En ambos, la última línea es el veredicto.
        self.assertEqual([o.strip().splitlines()[-1] for o in (o1, o2)],
                         ["DETECTA", "DETECTA"])
        ruta = Path(self.gestion, ".sesiones", "gates.jsonl")
        filas = [json.loads(l) for l in ruta.read_text().splitlines()
                 if json.loads(l).get("etapa") == "rojo-sin-fix"]
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["base"], filas[0]["head"], filas[0]["cache"], filas[0]["resultado"]),
                         (self.b0, self.h0, None, "rojo"))
        self.assertFalse(list(Path(self.gestion, ".sesiones").glob("rojo-*.lock")),
                         "el candado del head se retiró")


if __name__ == "__main__":
    unittest.main()
