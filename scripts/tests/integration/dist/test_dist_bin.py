"""Candados DIST-BIN (dueño 2026-11-20, zipapp): el binario se comporta igual.

1. En un directorio sin el repo, `relay --help` y `relay init` funcionan con el .pyz.
2. `relay status` delega igual desde el repo y desde el .pyz (mismo output salvo rutas).
3. El sha256 publicado coincide con el binario construido.
4. Ninguna ruta del dueño (`/Users/`) queda fija dentro del binario.
5. Con python3 bajo el mínimo medido (3.10) sale error claro y exit != 0.
6. La versión sale del commit exacto; con el árbol sucio se niega.

El .pyz se construye una vez por proceso desde un repo git temporal con los
scripts reales (hermético: no depende de la limpieza del checkout) y las dos
clases lo comparten de solo lectura.

Reparto (TESTS-DEUDA-GLOBALES): los unitarios son puros (sin procesos: leen
el .pyz y llaman a las funciones, ≤10 ms); el cableado real vive en 1 e2e
(`test_e2e_*`, con `integracion`): el .pyz se corre de verdad y la puerta de
python viejo se verifica con el intérprete real en un solo lote.
"""
import hashlib
import os
import re
import shutil
import stat as stat_mod
import subprocess
import sys
import tempfile
import unittest
import zipfile
from unittest import mock

# r2 (rojo-sin-fix): el descubrimiento por ruta mete los paquetes `dist` de
# tests en sys.path y tapan el namespace `dist` de scripts/, del que `install`
# reexporta. Restauramos las rutas reales antes de importar produccion; bajo
# `discover -s scripts/tests` este bloque no cambia nada.
sys.modules.pop("dist", None)
sys.path[:] = [p for p in sys.path if not p.endswith(("/dist", "/integration", "/unit"))]
_RAIZ_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, _RAIZ_TESTS)                   # scripts/tests -> integracion
sys.path.insert(0, os.path.dirname(_RAIZ_TESTS))  # scripts -> dist.install

from integracion import integracion, salta_en_rapido
from worktree_fixture import lento
from pathlib import Path

AQUI = Path(__file__).resolve().parents[2]
SCRIPTS = AQUI.parent

sys.path.insert(0, str(SCRIPTS))
import build  # noqa: E402
import install  # noqa: E402
import relay  # noqa: E402

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

SHIM_VIEJO = ("import sys\n"
              "sys.version_info = (3, 8, 10, 'final', 0)\n")


def corre(*argv, cwd=None, env=None, timeout=120):
    return subprocess.run([sys.executable, *argv], capture_output=True,
                          text=True, timeout=timeout, cwd=cwd, env=env)


def corre_intérprete_viejo(argv, env=None):
    """Lanza el intérprete real < 3.10; el proceso vive fuera del test (T1)."""
    return subprocess.run(argv, capture_output=True, text=True, timeout=120,
                          env=env)


def git(repo, *args):
    r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                       text=True, timeout=120)
    assert r.returncode == 0, "git %s: %s" % (" ".join(args), r.stderr)
    return r.stdout.strip()


def normaliza(texto):
    # Salvo el prog: en el checkout es `relay.py`; en 3.14 el zipapp
    # anuncia `<intérprete> <ruta al .pyz>`. Todo lo demás debe ser igual.
    texto = re.sub(r"(?m)^usage: \S+ \S*\.pyz", "usage: PROG", texto)
    texto = re.sub(r"(?m)^\S+ \S*\.pyz: error:", "PROG: error:", texto)
    texto = texto.replace("usage: relay.py", "usage: PROG")
    return texto.replace("relay.py: error:", "PROG: error:")


def arma_fixture():
    """Repo git temporal + .pyz construido (una vez por clase)."""
    tmp = tempfile.TemporaryDirectory(prefix="distbin-test-")
    base = Path(tmp.name)
    repo = base / "repo"
    shutil.copytree(str(SCRIPTS), str(repo / "scripts"),
                    ignore=shutil.ignore_patterns("tests", "__pycache__"))
    git(repo, "init", "-q")
    git(repo, "-c", "user.name=t", "-c", "user.email=t@e",
        "add", "scripts")
    git(repo, "-c", "user.name=t", "-c", "user.email=t@e",
        "commit", "-qm", "fixture")
    head = git(repo, "rev-parse", "HEAD")
    version = git(repo, "rev-parse", "--short", "HEAD")
    salida = base / "dist"
    salida.mkdir()
    pyz, sha, version_build, head_build = build.construye(repo, salida)
    assert version_build == version, (version_build, version)
    assert head_build == head, (head_build, head)
    return {"tmp": tmp, "repo": repo, "salida": salida, "pyz": pyz,
            "sha": sha, "version": version, "head": head}


_FIXTURE = None


def fixture():
    """El .pyz de la corrida, construido una vez por proceso y compartido.

    Las dos clases (pura y e2e) solo leen del fixture: el .pyz, su repo y
    sus hashes. Todo lo que un test escribe va a su propio temporal, así
    que compartir no acopla tests y ahorra un build (git + zipapp).
    """
    global _FIXTURE
    if _FIXTURE is None:
        import atexit
        _FIXTURE = arma_fixture()
        atexit.register(_FIXTURE["tmp"].cleanup)
    return _FIXTURE


class DistBinPuro(unittest.TestCase):
    """Unitarios puros: sin procesos, solo lecturas y funciones (≤10 ms)."""

    @classmethod
    def setUpClass(cls):
        cls.fx = fixture()
        cls.repo = cls.fx["repo"]
        cls.pyz = cls.fx["pyz"]
        cls.sha = cls.fx["sha"]
        cls.version = cls.fx["version"]
        cls.head = cls.fx["head"]

    def test_puerta_python(self):
        self.assertIsNone(relay._revisa_python((3, 10, 0)))
        self.assertIsNone(relay._revisa_python((3, 14, 9)))
        self.assertIsNotNone(relay._revisa_python((3, 9, 6)))
        self.assertIn("3.10", relay._revisa_python((3, 9, 6)))

    def test_puerta_mensaje_menciona_minimo(self):
        # Lo que el e2e verifica corriendo el binario con el shim: el mensaje
        # exige 3.10 y dice python3.
        mensaje = relay._revisa_python((3, 8, 10, "final", 0))
        self.assertIsNotNone(mensaje)
        self.assertIn("3.10", mensaje)
        self.assertIn("python3", mensaje)

    def test_normaliza_prog_del_pyz(self):
        self.assertEqual(normaliza("usage: /usr/bin/python3 /x/relay.pyz status"),
                         "usage: PROG status")
        self.assertEqual(normaliza("/usr/bin/python3 /x/relay.pyz: error: algo"),
                         "PROG: error: algo")
        self.assertEqual(normaliza("usage: relay.py status"),
                         "usage: PROG status")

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

    def test_invoca_forma_y_entrada_ejecutable(self):
        # En el checkout apunta a relay.py; empaquetado las mismas fuentes
        # viajan dentro del .pyz (lo que el test viejo verificaba corriendo
        # el binario se cubre en el e2e de cableado).
        self.assertEqual(relay.invoca("status"),
                         ["python3", str(relay.ruta()), "status"])
        self.assertTrue(os.access(str(self.pyz), os.X_OK),
                        "el .pyz queda ejecutable")
        with zipfile.ZipFile(str(self.pyz)) as z:
            self.assertEqual(z.read("__main__.py").decode("utf-8"),
                             build.MAIN_SHIM)
            self.assertEqual(z.read("relay.py"),
                             (SCRIPTS / "relay.py").read_bytes())

    def test_version_corta_sale_del_commit(self):
        with mock.patch.object(build, "corre_git",
                               side_effect=["", "abc1234", "f" * 40]):
            version, head = build.prepara(self.repo)
        self.assertEqual(version, "abc1234")
        self.assertEqual(head, "f" * 40)

    def test_sucio_se_niega(self):
        with mock.patch.object(build, "corre_git",
                               return_value="M scripts/relay.py"):
            with self.assertRaises(ValueError) as ctx:
                build.prepara(self.repo)
        self.assertIn("sucio", str(ctx.exception))

    def test_build_desde_pyz_se_niega(self):
        # Desde el .pyz no hay checkout que empaquetar: `prepara` lo rechaza
        # antes de tocar git (lo que el test viejo verificaba corriendo el
        # binario se cubre en el e2e de cableado).
        with self.assertRaisesRegex(ValueError, "checkout"):
            build.prepara(Path(str(self.pyz)))

    def test_init_instala_entradas(self):
        # Lo que el e2e verificaba corriendo `pyz init` más `install.check`:
        # instalar las entradas en un directorio nuevo es una llamada pura
        # (sin proceso real); el despacho CLI queda probado con las corridas
        # reales de --help/status/build del e2e.
        with tempfile.TemporaryDirectory(prefix="distbin-init-") as vacio:
            destino = Path(vacio) / "nuevo"
            install.install(destino)
            self.assertEqual(install.install(destino, check=True), [])
            for relativo in install.entries():
                self.assertTrue((destino / relativo).exists(), relativo)


@salta_en_rapido
class DistBinE2e(unittest.TestCase):
    """Cableado real del binario (1 e2e): se corre el .pyz de verdad."""

    @classmethod
    def setUpClass(cls):
        cls.fx = fixture()
        cls.repo = cls.fx["repo"]
        cls.pyz = cls.fx["pyz"]
        cls.sha = cls.fx["sha"]
        cls.version = cls.fx["version"]
        cls.head = cls.fx["head"]

    @lento("corre el .pyz y un intérprete real < 3.10: build y procesos")
    def test_e2e_cableado_y_puerta(self):
        # El .pyz corre fuera del repo y anuncia los comandos.
        with tempfile.TemporaryDirectory(prefix="distbin-solo-") as vacio:
            ayuda = corre(str(self.pyz), "--help", cwd=vacio)
            self.assertEqual(ayuda.returncode, 0, ayuda.stderr)
            self.assertIn("init", ayuda.stdout)
        # `relay status` delega igual desde el repo y desde el .pyz (mismo
        # output salvo rutas): un solo argv representativo; la normalización
        # del prog tiene su propio puro y el segundo argv probaba lo mismo.
        repo_relay = str(SCRIPTS / "relay.py")
        env = dict(os.environ, COLUMNS="200")  # usage sin wrap: el largo del prog no debe pesar
        with tempfile.TemporaryDirectory(prefix="distbin-par-") as vacio:
            directo = corre(repo_relay, "status", "--help", cwd=vacio, env=env)
            empaquetado = corre(str(self.pyz), "status", "--help", cwd=vacio, env=env)
            self.assertEqual(empaquetado.returncode, directo.returncode,
                             (["status", "--help"], empaquetado.stderr))
            self.assertEqual(normaliza(empaquetado.stdout),
                             normaliza(directo.stdout))
            self.assertEqual(normaliza(empaquetado.stderr),
                             normaliza(directo.stderr))
        # Sin checkout no hay nada que empaquetar: `build` se niega.
        negado = corre(str(self.pyz), "build")
        self.assertNotEqual(negado.returncode, 0)
        self.assertIn("checkout", negado.stderr)
        # Puerta de python viejo con shim: el .pyz se niega con el mensaje
        # (el rc != 0 ya valida que el shim actúa; la sonda aparte sobraba.
        # Misma puerta en checkout que empaquetado: el código es el mismo y
        # el mensaje tiene su puro).
        with tempfile.TemporaryDirectory(prefix="distbin-py38-") as tmp:
            shim = Path(tmp) / "sitecustomize.py"
            shim.write_text(SHIM_VIEJO, encoding="utf-8")
            env = dict(os.environ)
            viejo = str(shim.parent)
            env["PYTHONPATH"] = (viejo + os.pathsep + env["PYTHONPATH"]
                                 if env.get("PYTHONPATH") else viejo)
            r = corre(str(self.pyz), "--help", env=env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("3.10", r.stderr)
            self.assertIn("python3", r.stderr)
        # Devolución M-266: el mínimo se verifica con un intérprete real
        # menor que el mínimo (el 3.9.6 de macOS), no solo con un shim. Si ese
        # intérprete falta, skip explícito con motivo. Una sola corrida
        # verifica versión y que `relay.py` (el archivo que contiene la
        # puerta, antes de importar nada) parsea en el intérprete viejo; el
        # resto de módulos no necesita parsear porque la puerta sale antes de
        # importarlos. La puerta es a nivel de módulo (antes del despacho),
        # así que un argv basta.
        viejo = Path("/usr/bin/python3")
        if not viejo.exists():
            self.skipTest("sin intérprete real < 3.10 "
                          "(se usa /usr/bin/python3 de macOS)")
        version = corre_intérprete_viejo(
            [str(viejo), "-c",
             "import py_compile, sys; "
             "assert sys.version_info[:2] < %r, "
             "'el candado exige un interprete real bajo el minimo'; "
             "py_compile.compile(%r, doraise=True)"
             % (tuple(relay.MIN_PYTHON), str(SCRIPTS / "relay.py"))])
        self.assertEqual(version.returncode, 0, version.stderr)
        r = corre_intérprete_viejo([str(viejo), str(self.pyz), "--help"])
        self.assertEqual(r.returncode, 2, (["--help"], r.stderr))
        self.assertIn(">= %s" % ".".join(str(n) for n in relay.MIN_PYTHON),
                      r.stderr)
        self.assertNotIn("Traceback", r.stderr + r.stdout)


if __name__ == "__main__":
    unittest.main()


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
