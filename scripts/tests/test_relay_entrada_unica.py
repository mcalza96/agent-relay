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
5. Convención de argv (M-229): todo módulo con main recibe argv sin el
   programa (o nada); su bloque __main__ llama main(sys.argv[1:]) o main().
6. Los argumentos llegan: relay <mod> <subcomando real> sale igual que el
   .py directo (código y salida), no solo --help.
"""
import ast
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
import ast
import re
import subprocess
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
RAIZ = SCRIPTS.parent

sys.path.insert(0, str(SCRIPTS))
import relay  # noqa: E402

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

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


def sale(*argv: str, timeout: int = 120) -> tuple:
    r = subprocess.run([sys.executable, *argv], capture_output=True,
                       text=True, timeout=timeout)
    return r.returncode, r.stdout, r.stderr


def _es_argv_sin_programa(nodo: ast.Call) -> bool:
    """main() o main(sys.argv[1:]): argv sin el programa (M-229)."""
    if not isinstance(nodo.func, ast.Name) or nodo.func.id != "main":
        return False
    if not nodo.args and not nodo.keywords:
        return True
    if len(nodo.args) == 1 and not nodo.keywords:
        arg = nodo.args[0]
        if not (isinstance(arg, ast.Subscript)
                and isinstance(arg.value, ast.Attribute)
                and isinstance(arg.value.value, ast.Name)
                and arg.value.value.id == "sys"
                and arg.value.attr == "argv"):
            return False
        corte = arg.slice
        return (isinstance(corte, ast.Slice)
                and isinstance(corte.lower, ast.Constant)
                and corte.lower.value == 1)
    return False


def bloque_main_compatible(path: Path) -> bool:
    """El bloque __main__ llama main() o main(sys.argv[1:]) (M-229)."""
    try:
        arbol = ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError):
        return False
    for nodo in ast.walk(arbol):
        if not isinstance(nodo, ast.If):
            continue
        prueba = ast.dump(nodo.test)
        if "__main__" not in prueba:
            continue
        for hijo in ast.walk(nodo):
            if isinstance(hijo, ast.Call) and _es_argv_sin_programa(hijo):
                return True
    return False


@salta_en_rapido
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

    def test_bloque_main_recibe_argv_sin_programa(self):
        # M-229: dream pasaba sys.argv entero y 'relay dream <cmd>' imprimía
        # el uso. Todo módulo despachable por relay declara la convención en
        # su bloque __main__: main(sys.argv[1:]) o main().
        mods = sorted(p.stem for p in SCRIPTS.glob("*.py")
                      if p.name != "relay.py" and con_main(p))
        self.assertIn("dream", mods)
        for mod in mods:
            with self.subTest(modulo=mod):
                self.assertTrue(
                    bloque_main_compatible(SCRIPTS / f"{mod}.py"),
                    f"{mod}.py: su __main__ no llama main(sys.argv[1:]) ni main()")

    def test_argumentos_llegan_al_modulo(self):
        # M-229: 'invocable' solo probaba --help. Con un subcomando real los
        # argumentos tienen que llegar: mismo código y misma salida que el
        # .py directo (umbrales sobre ruta inexistente sale 1, no el uso).
        with tempfile.TemporaryDirectory() as tmp:
            ausente = str(Path(tmp) / "no-existe")
            directo = sale(str(SCRIPTS / "dream.py"), "umbrales", ausente)
            por_relay = sale(str(SCRIPTS / "relay.py"), "dream", "umbrales",
                             ausente)
        self.assertEqual(por_relay, directo, "salida relay dream umbrales")


if __name__ == "__main__":
    unittest.main()
