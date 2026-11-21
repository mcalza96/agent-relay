"""Candados 2026-11-11 (dueño): Codex fuera de la skill.

- adapters/codex/ puede existir solo con wake.py (driver de despertar,
  permitido 2026-11-18 por el dueño, M-66, EJEC-0E) y harness.py (puerto del
  lanzador, permitido 2026-11-21 por el dueño, LANZAR-PUERTO); siguen
  prohibidos adapters/codex.md y scripts/tests/test_codex_wake.py, y cualquier
  otro archivo en adapters/codex/ falla.
- Ningún código operativo de scripts/*.py o adapters/ nombra a codex, salvo
  los drivers permitidos adapters/codex/wake.py y adapters/codex/harness.py,
  el archivo único de umbrales
  scripts/umbrales.py (2026-11-19, dueño M-406 vía UMBRALES-UNICO: el archivo
  único incluye los umbrales del driver codex; solo números por harness, sin
  lógica de flujo) y la única excepción del punto
  de compatibilidad del prefijo legado en
  scripts/dw/nucleo.py tras CORTE-DW (antes scripts/dev_worktree.py;
  ramas codex/dev/ anteriores al 2026-11-11).
- Las entregas nuevas usan rama dev/<pedido>.

2026-11-18 (dueño, M-66, EJEC-0E): el dueño permite el driver de despertar;
Codex sigue fuera del flujo de la skill.

2026-11-19 (dueño M-429, vía PO M-170): camino Codex de lanzar borrado
(`--harness`, `_lanzar_codex`, caída a opencode); se recupera desde 0ef2c41
cuando Codex tenga guard propio. adapters/codex/wake.py (despertar) sigue.

2026-11-21 (dueño, cuota de OpenCode Go agotada, LANZAR-PUERTO): lanzar vuelve
a lanzar devs en Codex, pero detrás del puerto: lanzar.py y inbox.py reciben el
nombre del harness como dato del pedido y no lo nombran; todo lo propio de
Codex vive en adapters/codex/harness.py. El resto de la prohibición sigue.

No se rastrean scripts/tests/: sus fixtures con ramas codex/dev/ son la prueba
exigida de que las entregas legadas se cierran, descartan y registran, no
referencias operativas. La lista genérica de SKILL.md:18 y la historia de
references/lessons.md tampoco son operativas y quedan fuera.
"""
import sys
import unittest
from pathlib import Path

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

RAIZ = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(RAIZ / "scripts"))


class SinCodexTest(unittest.TestCase):
    def test_sin_adaptador_ni_test_de_codex(self):
        for ruta in ("adapters/codex.md",
                     "scripts/tests/test_codex_wake.py"):
            self.assertFalse((RAIZ / ruta).exists(), ruta)
        directorio = RAIZ / "adapters/codex"
        if directorio.exists():
            entradas = sorted(p.name for p in directorio.iterdir()
                              if p.is_file())
            self.assertEqual(entradas, ["harness.py", "wake.py"], str(entradas))

    def test_operativa_sin_codex_salvo_prefijo_legado(self):
        candidatos = sorted((RAIZ / "scripts").glob("*.py"))
        candidatos += sorted((RAIZ / "scripts" / "dw").glob("*.py"))
        candidatos += [p for p in sorted((RAIZ / "adapters").rglob("*"))
                       if p.is_file() and p.suffix in (".py", ".js", ".sh", ".md")]
        # M-429: lanzar no nombra a codex (inbox.py y lanzar.py fuera; LANZAR-PUERTO
        # lo mantiene: el harness llega como dato y su código vive en harness.py);
        # 2026-11-19 (dueño M-406, UMBRALES-UNICO): umbrales.py nombra cada
        # harness solo como clave de número, sin lógica de flujo.
        permitidos = {"scripts/dev_worktree.py", "scripts/dw/nucleo.py",
                      "adapters/codex/wake.py", "adapters/codex/harness.py",
                      "scripts/umbrales.py"}
        for path in candidatos:
            texto = path.read_text(encoding="utf-8", errors="replace")
            for i, linea in enumerate(texto.splitlines(), 1):
                if "codex" not in linea.lower():
                    continue
                relativo = str(path.relative_to(RAIZ))
                self.assertIn(relativo, permitidos, f"{relativo}:{i}: {linea.strip()}")
        compat = (RAIZ / "scripts/dw/nucleo.py").read_text(encoding="utf-8")
        self.assertIn("anteriores al 2026-11-11", compat)

    def test_entrega_nueva_usa_prefijo_dev(self):
        from dw import nucleo as dw_nucleo
        directorio, rama = dw_nucleo._location("/tmp/x/app", "T-1")
        self.assertEqual(rama, "dev/T-1")
        self.assertEqual(directorio, "/tmp/x/.scrum-worktrees/app/T-1")


if __name__ == "__main__":
    unittest.main()
