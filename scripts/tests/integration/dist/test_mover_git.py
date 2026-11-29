"""Integración del codemod MOVER: git real sobre un repo de juguete aislado.

Todo git pasa por `worktree_fixture()` (un temporal por caso), nunca por el
checkout compartido. Sin `time.sleep` y marcado `@lento`/`@integracion` (T3).
"""
import importlib.util
import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento


def mover():
    """Carga el mover real por ruta, dentro de una función (cabecera limpia)."""
    ruta = Path(__file__).resolve().parents[3] / "dist" / "mover.py"
    spec = importlib.util.spec_from_file_location("mover_git_bajo_prueba", ruta)
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


@integracion
@lento('corre git mv y escrituras reales en un repo temporal por caso')
class MoverGitTest(unittest.TestCase):
    def worktree_fixture(self):
        """Repo temporal con un módulo de juguete ya commiteado."""
        temporal = tempfile.TemporaryDirectory(prefix="mover-git-")
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)

        def ejecutar_git(*args):
            return subprocess.run(["git", "-C", str(raiz), *args], check=True,
                                  capture_output=True, text=True).stdout.strip()

        ejecutar_git("init", "-q")
        ejecutar_git("config", "user.name", "Fixture")
        ejecutar_git("config", "user.email", "fixture@example.invalid")
        (raiz / "scripts").mkdir()
        modulo = raiz / "scripts" / "gate_cola.py"
        modulo.write_text("#!/usr/bin/env python3\nX = 1\n", encoding="utf-8")
        os.chmod(modulo, 0o755)
        (raiz / "scripts" / "frontera.txt").write_text(
            "R5 scripts/gate_cola.py:10  # JUGUETE\n", encoding="utf-8")
        (raiz / "scripts" / "estructura").mkdir()
        (raiz / "scripts" / "estructura" / "MOVER-JUGUETE.toml").write_text(
            'ticket = "JUGUETE"\npaquete = "gate"\n', encoding="utf-8")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "base")
        return raiz, ejecutar_git

    def test_mueve_y_la_segunda_corrida_no_cambia_nada(self):
        raiz, ejecutar_git = self.worktree_fixture()
        herramienta = mover()
        self.assertEqual(herramienta.main(["--raiz", str(raiz), "--manifiesto",
                                           "scripts/estructura/MOVER-JUGUETE.toml"]), 0)

        vieja = raiz / "scripts" / "gate_cola.py"
        nueva = raiz / "scripts" / "gate" / "queue.py"
        self.assertTrue(nueva.is_file())
        self.assertEqual(nueva.read_text(encoding="utf-8"), "#!/usr/bin/env python3\nX = 1\n")
        self.assertTrue(herramienta.es_puente(vieja.read_text(encoding="utf-8")))
        self.assertTrue(vieja.read_text(encoding="utf-8").startswith("#!/usr/bin/env python3\n"))
        self.assertEqual(stat.S_IMODE(vieja.stat().st_mode), 0o755)
        self.assertEqual(stat.S_IMODE(nueva.stat().st_mode), 0o755)
        self.assertIn("scripts/gate/queue.py:10",
                      (raiz / "scripts" / "frontera.txt").read_text(encoding="utf-8"))

        despues_de_la_primera = ejecutar_git("status", "--porcelain")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "generado")
        antes_de_la_segunda = ejecutar_git("status", "--porcelain")
        self.assertEqual(antes_de_la_segunda, "")

        self.assertEqual(herramienta.main(["--raiz", str(raiz), "--manifiesto",
                                           "scripts/estructura/MOVER-JUGUETE.toml"]), 0)
        self.assertEqual(ejecutar_git("status", "--porcelain"), antes_de_la_segunda)
        self.assertEqual(nueva.read_text(encoding="utf-8"), "#!/usr/bin/env python3\nX = 1\n")
        self.assertTrue(despues_de_la_primera, "la primera corrida sí dejó cambios")

    def test_revisar_no_escribe(self):
        raiz, ejecutar_git = self.worktree_fixture()
        herramienta = mover()
        contenido = (raiz / "scripts" / "gate_cola.py").read_text(encoding="utf-8")
        self.assertEqual(herramienta.main(
            ["--paquete", "gate", "--revisar", "--raiz", str(raiz)]), 0)
        self.assertEqual((raiz / "scripts" / "gate_cola.py").read_text(encoding="utf-8"),
                         contenido)
        self.assertFalse((raiz / "scripts" / "gate" / "queue.py").exists())
        self.assertEqual(ejecutar_git("status", "--porcelain"), "")


if __name__ == "__main__":
    unittest.main()
