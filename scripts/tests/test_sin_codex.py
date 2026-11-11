"""Candados 2026-11-11 (dueño): Codex fuera de la skill.

- No existe adapters/codex, su doc ni su test.
- Ningún código operativo de scripts/*.py o adapters/ nombra a codex; la única
  excepción es el punto de compatibilidad del prefijo legado en
  scripts/dev_worktree.py (ramas codex/dev/ anteriores al 2026-11-11).
- Las entregas nuevas usan rama dev/<pedido>.

No se rastrean scripts/tests/: sus fixtures con ramas codex/dev/ son la prueba
exigida de que las entregas legadas se cierran, descartan y registran, no
referencias operativas. La lista genérica de SKILL.md:18 y la historia de
references/lessons.md tampoco son operativas y quedan fuera.
"""
import sys
import unittest
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(RAIZ / "scripts"))


class SinCodexTest(unittest.TestCase):
    def test_sin_adaptador_ni_test_de_codex(self):
        for ruta in ("adapters/codex", "adapters/codex.md",
                     "scripts/tests/test_codex_wake.py"):
            self.assertFalse((RAIZ / ruta).exists(), ruta)

    def test_operativa_sin_codex_salvo_prefijo_legado(self):
        candidatos = sorted((RAIZ / "scripts").glob("*.py"))
        candidatos += [p for p in sorted((RAIZ / "adapters").rglob("*"))
                       if p.is_file() and p.suffix in (".py", ".js", ".sh", ".md")]
        permitidos = {"scripts/dev_worktree.py"}
        for path in candidatos:
            texto = path.read_text(encoding="utf-8", errors="replace")
            for i, linea in enumerate(texto.splitlines(), 1):
                if "codex" not in linea.lower():
                    continue
                relativo = str(path.relative_to(RAIZ))
                self.assertIn(relativo, permitidos, f"{relativo}:{i}: {linea.strip()}")
        compat = (RAIZ / "scripts/dev_worktree.py").read_text(encoding="utf-8")
        self.assertIn("anteriores al 2026-11-11", compat)

    def test_entrega_nueva_usa_prefijo_dev(self):
        import dev_worktree as dw
        directorio, rama = dw._location("/tmp/x/app", "T-1")
        self.assertEqual(rama, "dev/T-1")
        self.assertEqual(directorio, "/tmp/x/.scrum-worktrees/app/T-1")


if __name__ == "__main__":
    unittest.main()
