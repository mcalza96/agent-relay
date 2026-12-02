"""Candado R2 (M-4956): el zipapp trae `adapters/` y los lista desde dentro.

Sin el fix, `vuelca_commit` solo empaqueta `scripts/` y `harnesses_conocidos()`
dentro del pyz queda vacío: este test es rojo.
"""
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from integracion import salta_en_rapido
from worktree_fixture import lento

AQUI = Path(__file__).resolve().parent
SCRIPTS = AQUI.parent
sys.path.insert(0, str(SCRIPTS))
import dist.build as build  # noqa: E402

ESPERADOS = ("claude", "codex", "opencode")


def _construye_pyz(base):
    """Repo temporal con `scripts/` y adapters commiteados; devuelve el .pyz."""
    repo = base / "repo"
    shutil.copytree(str(SCRIPTS), str(repo / "scripts"),
                    ignore=shutil.ignore_patterns("tests", "__pycache__"))
    shutil.copytree(str(SCRIPTS.parent / "adapters"), str(repo / "adapters"),
                    ignore=shutil.ignore_patterns("__pycache__"))
    comandos = (
        ["init", "-q"],
        ["-c", "user.name=t", "-c", "user.email=t@e", "add", "scripts", "adapters"],
        ["-c", "user.name=t", "-c", "user.email=t@e", "commit", "-qm", "fixture"],
    )
    for args in comandos:
        r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                           text=True, timeout=120)
        assert r.returncode == 0, "git %s: %s" % (" ".join(args), r.stderr)
    salida = base / "dist"
    salida.mkdir()
    return build.construye(repo, salida)[0]


def _conocidos_dentro(pyz, cwd):
    """Sonda con el .pyz en sys.path, desde un cwd sin checkout."""
    sonda = (
        "import sys; sys.path.insert(0, %r); "
        "import core.roles as roles; "  # puente retirado: el destino
        "conocidos = roles.harnesses_conocidos(); "
        "assert %r <= conocidos, conocidos; "
        "print(' '.join(sorted(conocidos)))" % (str(pyz), set(ESPERADOS))
    )
    return subprocess.run([sys.executable, "-c", sonda], cwd=str(cwd),
                          capture_output=True, text=True, timeout=120)


def _cargar_dentro(pyz, cwd, nombre):
    """Sonda con el .pyz en sys.path: exige `harness.cargar` leyendo desde el zip."""
    sonda = (
        "import sys; sys.path.insert(0, %r); "
        "import harness; "
        "mod = harness.cargar(harness._dir_adapters(), %r); "
        "assert mod.BINARIO_HUMO == %r, mod.BINARIO_HUMO; "
        "assert callable(mod.crear); "
        "assert %r in mod.__file__, mod.__file__; "
        "print(mod.__file__)" % (str(pyz), nombre, nombre, str(pyz))
    )
    return subprocess.run([sys.executable, "-c", sonda], cwd=str(cwd),
                          capture_output=True, text=True, timeout=120)


@salta_en_rapido
@lento('construye un repo git y un zipapp reales en un temporal')
class PyzTraeAdaptersTest(unittest.TestCase):
    """El .pyz se construye una vez por clase y los dos tests solo lo leen.

    Ni el zip ni las sondas escriben en el repo del fixture: el .pyz, su
    repo y sus hashes se comparten de solo lectura. Todo lo que un test
    escribe va a su propio temporal.
    """

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="pyz-adapters-")
        cls.base = Path(cls._tmp.name)
        cls.pyz = _construye_pyz(cls.base)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_pyz_trae_adapters(self):
        """Construye el .pyz en un tmp y exige los adapters vivos dentro de él."""
        with zipfile.ZipFile(str(self.pyz)) as z:
            nombres = z.namelist()
        for nombre in ESPERADOS:
            self.assertIn("adapters/%s/harness.py" % nombre, nombres)
        vacio = self.base / "vacio"
        vacio.mkdir(exist_ok=True)
        r = _conocidos_dentro(self.pyz, vacio)
        self.assertEqual(r.returncode, 0, r.stderr)
        for nombre in ESPERADOS:
            self.assertIn(nombre, r.stdout.split())

    def test_cargar_adapter_dentro_del_pyz(self):
        """R3: `harness.cargar` devuelve el puerto de claude leyendo desde el .pyz."""
        vacio = self.base / "vacio-cargar"
        vacio.mkdir(exist_ok=True)
        r = _cargar_dentro(self.pyz, vacio, "claude")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("adapters/claude/harness.py", r.stdout)


if __name__ == "__main__":
    unittest.main()
