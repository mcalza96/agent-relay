"""Candados DIST-BIN (dueño 2026-11-20, zipapp): el binario se comporta igual.

1. En un directorio sin el repo, `relay --help` y `relay init` funcionan con el .pyz.
2. `relay status` delega igual desde el repo y desde el .pyz (mismo output salvo rutas).
3. El sha256 publicado coincide con el binario construido.
4. Ninguna ruta del dueño (`/Users/`) queda fija dentro del binario.
5. Con python3 bajo el mínimo medido (3.10) sale error claro y exit != 0.
6. La versión sale del commit exacto; con el árbol sucio se niega.

El .pyz se construye una vez por corrida desde un repo git temporal con los
scripts reales (hermético: no depende de la limpieza del checkout).
"""
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from integracion import salta_en_rapido
from pathlib import Path

AQUI = Path(__file__).resolve().parent
SCRIPTS = AQUI.parent

sys.path.insert(0, str(SCRIPTS))
import build  # noqa: E402
import relay  # noqa: E402

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

SHIM_VIEJO = ("import sys\n"
              "sys.version_info = (3, 8, 10, 'final', 0)\n")


def corre(*argv, cwd=None, env=None, timeout=120):
    return subprocess.run([sys.executable, *argv], capture_output=True,
                          text=True, timeout=timeout, cwd=cwd, env=env)


def git(repo, *args):
    r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                       text=True, timeout=120)
    assert r.returncode == 0, "git %s: %s" % (" ".join(args), r.stderr)
    return r.stdout.strip()


@salta_en_rapido
class DistBinTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="distbin-test-")
        base = Path(cls.tmp.name)
        cls.repo = base / "repo"
        shutil.copytree(str(SCRIPTS), str(cls.repo / "scripts"),
                        ignore=shutil.ignore_patterns("tests", "__pycache__"))
        git(cls.repo, "init", "-q")
        git(cls.repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "add", "scripts")
        git(cls.repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "commit", "-qm", "fixture")
        cls.head = git(cls.repo, "rev-parse", "HEAD")
        cls.version = git(cls.repo, "rev-parse", "--short", "HEAD")
        cls.salida = base / "dist"
        cls.salida.mkdir()
        pyz, sha, version, head = build.construye(cls.repo, cls.salida)
        cls.pyz = pyz
        cls.sha = sha
        assert version == cls.version, (version, cls.version)
        assert head == cls.head, (head, cls.head)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def normaliza(self, texto):
        # Salvo el prog: en el checkout es `relay.py`; en 3.14 el zipapp
        # anuncia `<intérprete> <ruta al .pyz>`. Todo lo demás debe ser igual.
        texto = re.sub(r"(?m)^usage: \S+ \S*\.pyz", "usage: PROG", texto)
        texto = re.sub(r"(?m)^\S+ \S*\.pyz: error:", "PROG: error:", texto)
        texto = texto.replace("usage: relay.py", "usage: PROG")
        return texto.replace("relay.py: error:", "PROG: error:")

    def test_puerta_python(self):
        self.assertIsNone(relay._revisa_python((3, 10, 0)))
        self.assertIsNone(relay._revisa_python((3, 14, 9)))
        self.assertIsNotNone(relay._revisa_python((3, 9, 6)))
        self.assertIn("3.10", relay._revisa_python((3, 9, 6)))

    def test_help_e_init_sin_repo(self):
        with tempfile.TemporaryDirectory(prefix="distbin-solo-") as vacio:
            ayuda = corre(str(self.pyz), "--help", cwd=vacio)
            self.assertEqual(ayuda.returncode, 0, ayuda.stderr)
            self.assertIn("init", ayuda.stdout)
            destino = Path(vacio) / "nuevo"
            inicio = corre(str(self.pyz), "init", str(destino), cwd=vacio)
            self.assertEqual(inicio.returncode, 0, inicio.stderr)
            self.assertIn("OK", inicio.stdout)
            import install
            self.assertEqual(install.install(destino, check=True), [])
            for relativo in install.entries():
                self.assertTrue((destino / relativo).exists(), relativo)

    def test_status_delega_igual_repo_y_pyz(self):
        repo_relay = str(SCRIPTS / "relay.py")
        env = dict(os.environ, COLUMNS="200")  # usage sin wrap: el largo del prog no debe pesar
        with tempfile.TemporaryDirectory(prefix="distbin-par-") as vacio:
            for argv in (["status", "--help"], ["status"]):
                directo = corre(repo_relay, *argv, cwd=vacio, env=env)
                empaquetado = corre(str(self.pyz), *argv, cwd=vacio, env=env)
                self.assertEqual(empaquetado.returncode, directo.returncode,
                                 (argv, empaquetado.stderr))
                self.assertEqual(self.normaliza(empaquetado.stdout),
                                 self.normaliza(directo.stdout), argv)
                self.assertEqual(self.normaliza(empaquetado.stderr),
                                 self.normaliza(directo.stderr), argv)

    def test_invoca_apunta_a_entrada_ejecutable(self):
        sonda = corre("-c", "import sys; sys.path.insert(0, %r); "
                            "import relay; print(relay.invoca('status')[1])"
                      % str(self.pyz))
        self.assertEqual(sonda.returncode, 0, sonda.stderr)
        self.assertEqual(os.path.realpath(sonda.stdout.strip()),
                         os.path.realpath(str(self.pyz)))
        r = corre(os.path.realpath(sonda.stdout.strip()), "status", "--help")
        self.assertEqual(r.returncode, 0, r.stderr)
        repo = corre("-c", "import sys; sys.path.insert(0, %r); "
                           "import relay; print(relay.invoca('status')[1])"
                     % str(SCRIPTS))
        self.assertTrue(repo.stdout.strip().endswith("relay.py"), repo.stdout)

    def test_sha256_coincide(self):
        esperado = hashlib.sha256(self.pyz.read_bytes()).hexdigest()
        texto = self.sha.read_text(encoding="utf-8").strip()
        self.assertEqual(texto, "%s  relay.pyz" % esperado)
        self.assertEqual(self.sha.name,
                         "relay-%s-macos.sha256" % self.version)

    def test_sin_rutas_del_dueno(self):
        with zipfile.ZipFile(str(self.pyz)) as z:
            nombres = z.namelist()
            self.assertIn("__main__.py", nombres)
            self.assertIn("relay.py", nombres)
            # CORTE-DW: el zip incluye el paquete dw/ (decisión DIST-BIN).
            for mod in ("nucleo", "lineas", "entrega", "registro", "preview",
                        "gate", "cierre"):
                self.assertIn("dw/%s.py" % mod, nombres, mod)
            for nombre in nombres:
                if nombre.endswith("/"):
                    continue
                self.assertTrue(nombre.endswith(".py"), nombre)
                self.assertNotIn("/Users/", nombre, nombre)
                self.assertNotIn(b"/Users/", z.read(nombre), nombre)

    def test_python_viejo_error_claro(self):
        with tempfile.TemporaryDirectory(prefix="distbin-py38-") as tmp:
            shim = Path(tmp) / "sitecustomize.py"
            shim.write_text(SHIM_VIEJO, encoding="utf-8")
            env = dict(os.environ)
            viejo = str(shim.parent)
            env["PYTHONPATH"] = (viejo + os.pathsep + env["PYTHONPATH"]
                                 if env.get("PYTHONPATH") else viejo)
            sonda = corre("-c", "import sys; print(tuple(sys.version_info))",
                          env=env)
            self.assertTrue(sonda.stdout.startswith("(3, 8, 10"),
                            sonda.stdout)
            for binario in (str(self.pyz), str(SCRIPTS / "relay.py")):
                with self.subTest(binario=binario):
                    r = corre(binario, "--help", env=env)
                    self.assertNotEqual(r.returncode, 0)
                    self.assertIn("3.10", r.stderr)
                    self.assertIn("python3", r.stderr)

    def test_interprete_viejo_real_corte_limpio(self):
        # Devolución M-266: el mínimo se verifica con un intérprete real
        # menor que el mínimo (el 3.9.6 de macOS), no con un shim. Si ese
        # intérprete falta, skip explícito con motivo.
        viejo = Path("/usr/bin/python3")
        if not viejo.exists():
            self.skipTest("sin intérprete real < 3.10 "
                          "(se usa /usr/bin/python3 de macOS)")
        sonda = subprocess.run(
            [str(viejo), "-c", "import sys; print(sys.version_info[:2])"],
            capture_output=True, text=True, timeout=120)
        self.assertEqual(sonda.returncode, 0, sonda.stderr)
        self.assertLess(tuple(int(n) for n in
                              sonda.stdout.strip("()\n ").split(", ")),
                        relay.MIN_PYTHON,
                        "el candado exige un intérprete real bajo el mínimo")
        # (a) cada scripts/*.py y scripts/dw/*.py compila en el intérprete viejo: si uno no
        # parseara, la puerta de relay.py no alcanzaría a cortar limpio.
        for fuente in sorted(SCRIPTS.glob("*.py")) + sorted((SCRIPTS / "dw").glob("*.py")):
            r = subprocess.run([str(viejo), "-m", "py_compile", str(fuente)],
                               capture_output=True, text=True, timeout=120)
            self.assertEqual(r.returncode, 0,
                             (fuente.name, r.stderr))
        # (b) el .pyz corta limpio con rc 2 y sin traceback, delegue o no.
        for argv in (["--help"], ["inbox", "--help"]):
            r = subprocess.run([str(viejo), str(self.pyz), *argv],
                               capture_output=True, text=True, timeout=120)
            self.assertEqual(r.returncode, 2, (argv, r.stderr))
            self.assertIn(">= %s" % ".".join(str(n) for n in relay.MIN_PYTHON),
                          r.stderr)
            self.assertNotIn("Traceback", r.stderr + r.stdout)

    def test_version_sale_del_commit_y_sucio_se_niega(self):
        self.assertEqual(self.sha.name,
                         "relay-%s-macos.sha256" % self.version)
        (self.repo / "scripts" / "relay.py").write_text(
            (self.repo / "scripts" / "relay.py").read_text() + "\n",
            encoding="utf-8")
        with self.assertRaises(ValueError) as ctx:
            build.construye(self.repo, self.salida)
        self.assertIn("sucio", str(ctx.exception))
        git(self.repo, "checkout", "-q", "--", "scripts/relay.py")

    def test_build_desde_pyz_se_niega(self):
        r = corre(str(self.pyz), "build")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("checkout", r.stderr)


if __name__ == "__main__":
    unittest.main()
