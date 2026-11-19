"""Candado RELAY-CLI (M-1): relay es la entrada única a scripts/.

1. Ningún punto conocido arma una invocación directa a un módulo de scripts/:
   skill, prompts, plugins JS, lanzador y pr_watch pasan por relay. Solo se
   permite la entrada misma (.../relay.py) y el instalador (install.py, sin
   main(), no despachable por relay).
2. Todo módulo de scripts/ con main() es invocable por relay con el mismo
   código de salida que el .py directo (delegación sin reescritura).
3. Los módulos de librería (sin main) no quedan expuestos como subcomandos.
4. relay.py no trae tabla de módulos a mano: ningún nombre de módulo aparece
   como literal (agregar un script con main no exige tocar relay.py).
"""
import ast
import re
import subprocess
import sys
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
RAIZ = SCRIPTS.parent

sys.path.insert(0, str(SCRIPTS))
import relay  # noqa: E402

# Puntos que arman invocaciones (ticket: skill, prompts, plugins JS, lanzador,
# pr_watch). Los .py directos bajo scripts/ quedan fuera del grep: solo sus
# docstrings de uso, que no se ejecutan.
PUNTOS = [
    "adapters/opencode/inbox.js",
    "adapters/opencode/guard.js",
    "adapters/opencode/lanzar.py",
    "adapters/opencode/control.sh",
    "adapters/opencode/wake.py",
    "scripts/pr_watch.py",
    "scripts/relay.py",
    "SKILL.md",
    "README.md",
    "references/inbox.md",
    "references/file-mode.md",
    "references/pr-preview.md",
    "references/focus-log.md",
    "references/prompts.md",
]
PUNTOS += sorted(str(p.relative_to(RAIZ)) for p in RAIZ.glob("templates/*.md"))

# Invocación directa a un módulo (el primer token tras el intérprete nombra un
# .py bajo scripts/). La entrada misma y el instalador quedan fuera.
DIRECTA = re.compile(r"python3\s+(?!\S*relay\.py)(\S*scripts/\S+\.py)")


def con_main(path: Path) -> bool:
    try:
        arbol = ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError):
        return False
    return any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
               and n.name == "main" for n in arbol.body)


def corre(*argv: str, timeout: int = 120) -> int:
    return subprocess.run([sys.executable, *argv], capture_output=True,
                          text=True, timeout=timeout).returncode


class EntradaUnicaTest(unittest.TestCase):
    def test_sin_invocacion_directa_fuera_de_relay(self):
        restos = []
        for relativo in PUNTOS:
            path = RAIZ / relativo
            self.assertTrue(path.is_file(), relativo)
            for i, linea in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if "install.py" in linea:
                    continue  # instalador sin main(): no despachable por relay
                if m := DIRECTA.search(linea):
                    restos.append(f"{relativo}:{i}: {m.group(1)}")
        self.assertEqual(restos, [], "invocación directa fuera de relay")

    def test_todo_main_invocable_por_relay_con_igual_salida(self):
        # --help llega al módulo tal cual (los argparse imprimen ayuda con 0;
        # los manuales su uso con 2): paridad exacta sin reescribir nada.
        mods = sorted(p.stem for p in SCRIPTS.glob("*.py")
                      if p.name != "relay.py" and con_main(p))
        self.assertIn("inbox", mods)
        for mod in mods:
            with self.subTest(modulo=mod):
                directo = corre(str(SCRIPTS / f"{mod}.py"), "--help")
                por_relay = corre(str(SCRIPTS / "relay.py"), mod, "--help")
                self.assertEqual(por_relay, directo,
                                 f"relay {mod} --help sale {por_relay}, directo {directo}")

    def test_librerias_sin_main_no_expuestas(self):
        libs = sorted(p.stem for p in SCRIPTS.glob("*.py")
                      if p.name not in ("relay.py",) and not con_main(p))
        self.assertIn("firmas", libs)
        for mod in libs:
            with self.subTest(modulo=mod):
                rc = corre(str(SCRIPTS / "relay.py"), mod)
                self.assertNotEqual(rc, 0, f"relay expone {mod} sin main")

    def test_sin_tabla_de_modulos_a_mano(self):
        fuente = (SCRIPTS / "relay.py").read_text(encoding="utf-8")
        for mod in sorted(p.stem for p in SCRIPTS.glob("*.py") if p.stem != "relay"):
            with self.subTest(modulo=mod):
                self.assertIsNone(re.search(rf"['\"]{mod}['\"]", fuente),
                                   f"relay.py nombra {mod} a mano")


if __name__ == "__main__":
    unittest.main()
