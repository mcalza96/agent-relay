"""Integración del modo retiro: git real sobre un repo de juguete aislado.

Todo git pasa por `worktree_fixture()` (un temporal por caso), nunca por el
checkout compartido. Sin `time.sleep`; marcado `@lento`/`@integracion` (T3).
"""
import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento

PUENTE = "from core.bridge import alias; alias(__name__)\n"
MANIFIESTO = "scripts/estructura/RETIRO-JUGUETE.toml"


def mover():
    ruta = Path(__file__).resolve().parents[3] / "dist" / "mover.py"
    spec = importlib.util.spec_from_file_location("mover_retiro_git_bajo_prueba", ruta)
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


@integracion
@lento('corre git rm y escrituras reales en un repo temporal por caso')
class RetiroGitTest(unittest.TestCase):
    def worktree_fixture(self):
        """Repo con un puente ya movido y un importador, commiteados."""
        temporal = tempfile.TemporaryDirectory(prefix="retiro-git-")
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)

        def ejecutar_git(*args):
            return subprocess.run(["git", "-C", str(raiz), *args], check=True,
                                  capture_output=True, text=True).stdout.strip()

        ejecutar_git("init", "-q")
        ejecutar_git("config", "user.name", "Fixture")
        ejecutar_git("config", "user.email", "fixture@example.invalid")
        (raiz / "scripts" / "estructura").mkdir(parents=True)
        (raiz / "scripts" / "gate_cola.py").write_text(PUENTE, encoding="utf-8")
        (raiz / "scripts" / "gate").mkdir()
        (raiz / "scripts" / "gate" / "queue.py").write_text("X = 1\n", encoding="utf-8")
        (raiz / "scripts" / "cliente.py").write_text("import gate_cola\n", encoding="utf-8")
        (raiz / "scripts" / "frontera.txt").write_text(
            "R5 scripts/gate_cola.py:10  # JUGUETE\n", encoding="utf-8")
        (raiz / MANIFIESTO).write_text(
            'ticket = "RETIRO-JUGUETE"\nmodo = "retiro"\n', encoding="utf-8")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "base")
        return raiz, ejecutar_git

    def test_corre_dos_veces_y_la_segunda_no_cambia_nada(self):
        raiz, ejecutar_git = self.worktree_fixture()
        herramienta = mover()
        self.assertEqual(herramienta.main(["--raiz", str(raiz), "--manifiesto",
                                           MANIFIESTO]), 0)
        self.assertFalse((raiz / "scripts" / "gate_cola.py").exists())
        self.assertEqual((raiz / "scripts" / "cliente.py").read_text(encoding="utf-8"),
                         "import gate.queue as gate_cola\n")
        self.assertNotIn("scripts/gate_cola.py",
                         (raiz / "scripts" / "frontera.txt").read_text(encoding="utf-8"))

        primera = ejecutar_git("status", "--porcelain")
        self.assertTrue(primera, "la primera corrida sí dejó cambios")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "generado")
        antes = ejecutar_git("status", "--porcelain")
        self.assertEqual(antes, "")

        self.assertEqual(herramienta.main(["--raiz", str(raiz), "--manifiesto",
                                           MANIFIESTO]), 0)
        self.assertEqual(ejecutar_git("status", "--porcelain"), antes)

    def test_con_pendiente_no_escribe_ni_borra(self):
        raiz, ejecutar_git = self.worktree_fixture()
        (raiz / "docs").mkdir()
        (raiz / "docs" / "nota.md").write_text("usa scripts/gate_cola.py\n",
                                               encoding="utf-8")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "nota")
        puente = raiz / "scripts" / "gate_cola.py"
        importador = raiz / "scripts" / "cliente.py"
        contenido = importador.read_text(encoding="utf-8")

        self.assertEqual(mover().main(["--raiz", str(raiz), "--manifiesto",
                                       MANIFIESTO]), 2)
        self.assertEqual(ejecutar_git("status", "--porcelain"), "")
        self.assertTrue(puente.is_file())
        self.assertEqual(importador.read_text(encoding="utf-8"), contenido)


if __name__ == "__main__":
    unittest.main()
