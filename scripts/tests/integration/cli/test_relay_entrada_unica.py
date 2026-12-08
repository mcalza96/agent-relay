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

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

import ast
import contextlib
import importlib
import io
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from integracion import salta_en_rapido
from worktree_fixture import lento
from pathlib import Path

TESTS = Path(__file__).resolve().parents[2]
SCRIPTS = TESTS.parent
RAIZ = SCRIPTS.parent

import arbol_real  # noqa: E402
import cli.relay as relay  # noqa: E402
from core import projects as registry  # noqa: E402 -- DIR_ENV pin for children
from core import turn  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
from core.bridge import destino_de, es_puente  # noqa: E402
from core.paths import fuente, ruta_vieja, script  # noqa: E402 -- fuente real del módulo movido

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
    "scripts/worktree/pr_watch.py",
    "scripts/cli/relay.py",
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

# Enmienda de ESTRUCTURA-ENTRADA-UNICA: el grep de rutas literales no ve las
# rutas armadas por partes. Solo cuentan las que parten de una raíz del repo:
# un prefijo dinámico (la skill instalada) apunta a otro árbol, y su argv lo
# resuelve #980, fuera de este pedido.
RAICES = frozenset({"RAIZ", "SCRIPTS", "REPO"})


def _py_armado(nodo: ast.Call) -> str | None:
    """El `.py` de scripts/ al que apunta un `os.path.join` desde el repo."""
    if not (isinstance(nodo.func, ast.Attribute) and nodo.func.attr == "join"):
        return None
    if not nodo.args:
        return None
    base = nodo.args[0]
    if isinstance(base, ast.Name) and base.id in RAICES:
        pass
    elif (isinstance(base, ast.Call) and isinstance(base.func, ast.Name)
          and base.func.id in ("str", "Path") and base.args
          and isinstance(base.args[0], ast.Name) and base.args[0].id in RAICES):
        pass
    elif isinstance(base, ast.Constant) and base.value == ".":
        pass
    else:
        return None
    partes = [a.value for a in nodo.args
              if isinstance(a, ast.Constant) and isinstance(a.value, str)]
    if "scripts" not in partes:
        return None
    return next((p for p in partes[partes.index("scripts") + 1:]
                 if p.endswith(".py")), None)


def _declara_main(texto: str) -> bool:
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return False
    return any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
               and n.name == "main" for n in arbol.body)


def con_main(path: Path) -> bool:
    try:
        return _declara_main(path.read_text(encoding="utf-8"))
    except OSError:
        return False


def con_main_resuelto(path: Path) -> bool:
    """Declara main, o es puente cuyo destino lo declara (R2, M-4926)."""
    try:
        texto = path.read_text(encoding="utf-8")
        if es_puente(texto):
            destino = destino_de(path.stem).replace(".", "/")
            texto = (SCRIPTS / (destino + ".py")).read_text(encoding="utf-8")
    except (OSError, KeyError):
        return False
    return _declara_main(texto)


def sale(*argv: str, timeout: int = 120, entorno=None) -> tuple:
    r = subprocess.run([sys.executable, *argv], capture_output=True,
                       text=True, timeout=timeout, env=entorno)
    return r.returncode, r.stdout, r.stderr


def child_env(tmp: str) -> dict:
    """Env for relay children: temp registry + temp home.

    The opencode shell exports AGENT_RELAY_DIR at the real registry;
    inheriting it fail-closes the child (core.projects.base refuses
    the real registry under suite). Both vars point inside tmp so the
    child never touches the real registry in any environment.
    """
    casa = os.path.join(tmp, "casa")
    os.makedirs(os.path.join(casa, ".codex"), exist_ok=True)
    registro = os.path.join(tmp, "registro")
    os.makedirs(registro, exist_ok=True)
    return {**os.environ, "PYTHONPATH": str(SCRIPTS),
            registry.DIR_ENV: registro, "HOME": casa}


def run_observa_on_missing() -> tuple:
    """Runs `observa <missing>` direct and via relay in isolated children.

    Shared body for the M-229 parity check: both children share one
    temp root, with the real registry never in reach.
    """
    with tempfile.TemporaryDirectory() as tmp:
        ausente = str(Path(tmp) / "no-existe")
        entorno = child_env(tmp)
        modulo = fuente("observa").relative_to(SCRIPTS).with_suffix("")
        directo = sale("-m", ".".join(modulo.parts), ausente, entorno=entorno)
        por_relay = sale(str(SCRIPTS / "cli/relay.py"), "observa",
                         ausente, entorno=entorno)
    return directo, por_relay


def read_registry_snapshot(real: str):
    """Bytes of the real registry file, or None when absent."""
    try:
        with open(os.path.join(real, registry.REGISTRO), "rb") as f:
            return f.read()
    except OSError:
        return None


def llama_en_proceso(func, args, programa: str = "relay") -> tuple:
    """Corre func(args) en proceso con argv, entorno y salida aislados.

    Devuelve (rc, stdout, stderr). Atrapa SystemExit (argparse lo usa para
    --help con 0 y para el error de subcomando con 2); None cuenta como 0,
    igual que sys.exit(main(...)) en el bloque __main__ directo. argv se
    simula ([programa, *args]) para los main que lean sys.argv en vez del
    parámetro. Todo se restaura en finally para no contaminar el proceso.
    """
    viejo_argv, viejo_environ = sys.argv, os.environ.copy()
    sal, err = io.StringIO(), io.StringIO()
    sys.argv = [programa, *args]
    try:
        with contextlib.redirect_stdout(sal), contextlib.redirect_stderr(err):
            try:
                rc = func(list(args))
            except SystemExit as e:
                rc = e.code if isinstance(e.code, int) else (0 if e.code is None else 1)
    finally:
        sys.argv = viejo_argv
        os.environ.clear()
        os.environ.update(viejo_environ)
    return (rc if isinstance(rc, int) else 0), sal.getvalue(), err.getvalue()


def directo_en_proceso(mod: str) -> int:
    """rc de la fuente real de `mod` con --help (equivale a su __main__: M-229).

    ESTRUCTURA-ENTRADA-UNICA: la raíz ya no tiene un `.py` por comando, así que
    se importa el destino declarado en `core.layout`, nunca un archivo borrado.
    """
    nombre = turn._nombre_despacho(mod)
    return llama_en_proceso(importlib.import_module(nombre).main, ["--help"],
                            programa=f"{mod}.py")[0]


def relay_en_proceso(*args: str) -> int:
    """rc de relay <args> en proceso, por la entrada real (relay.main)."""
    return llama_en_proceso(relay.main, list(args),
                            programa="relay.py")[0]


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
    """El bloque __main__ llama main() o main(sys.argv[1:]) (M-229).

    Si la ruta vieja ya es puente, se juzga el fuente del destino: el puente
    no tiene bloque propio y hereda la convención del módulo movido.
    """
    try:
        texto = path.read_text(encoding="utf-8")
        if es_puente(texto):
            destino = destino_de(path.stem).replace(".", "/")
            texto = (SCRIPTS / (destino + ".py")).read_text(encoding="utf-8")
        arbol = ast.parse(texto)
    except (OSError, SyntaxError, KeyError):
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
@lento('importa y ejecuta todos los modulos en hijos aislados')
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

    def test_rutas_armadas_por_partes_apuntan_a_py_existente(self):
        # Enmienda del dueño: la ruta se arma por partes, así que el grep de
        # rutas literales no la ve. Un join desde una raíz del repo no puede
        # nombrar un .py que ya no está en scripts/.
        fallos = []
        for path in arbol_real.archivos("*.py"):
            relativo = path.relative_to(RAIZ).as_posix()
            if relativo.startswith(("scripts/tests/", "scripts/estructura/")):
                continue  # fixtures sintéticos y manifiestos de movimientos
            try:
                arbol = ast.parse(path.read_text(encoding="utf-8"))
            except (OSError, SyntaxError, ValueError):
                continue
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.Call):
                    continue
                nombre = _py_armado(nodo)
                if nombre and not (SCRIPTS / nombre).is_file():
                    fallos.append(f"{relativo}:{nodo.lineno}: scripts/{nombre}")
        self.assertEqual(fallos, [], "ruta armada por partes a .py inexistente")

    def test_el_detector_ve_el_join_y_no_la_ruta_de_la_skill(self):
        codigo = ('import os\nfrom core.paths import SCRIPTS\n'
                  'os.path.join(str(SCRIPTS), "scripts", "no_existe.py")\n')
        nodo = next(n for n in ast.walk(ast.parse(codigo))
                    if isinstance(n, ast.Call))
        self.assertEqual(_py_armado(nodo), "no_existe.py")
        ajena = ast.parse('os.path.join(skill, "scripts", "proyectos.py")\n')
        nodo = next(n for n in ast.walk(ajena) if isinstance(n, ast.Call))
        self.assertIsNone(_py_armado(nodo))  # la skill instalada no es este repo

    def test_todo_main_invocable_por_relay_con_igual_salida(self):
        # --help llega al módulo tal cual (los argparse imprimen ayuda con 0;
        # los manuales su uso con 2): paridad exacta sin reescribir nada.
        # En proceso vía la entrada real (relay.main): 0 intérpretes. La
        # puerta de skill (skill_al_dia.verificar, con git y posible
        # auto-avance) se neutraliza aquí y se ejercita por subprocess en
        # test_argumentos_llegan_al_modulo; la paridad que se candadea es la
        # delegación al main() del módulo, idéntica en ambos caminos.
        import sweep.skill_sync as skill_al_dia
        mods = sorted(turn.modulos())
        self.assertIn("inbox", mods)
        original = skill_al_dia.verificar
        skill_al_dia.verificar = lambda *a, **k: None
        registro = relay.exigir_registro
        relay.exigir_registro = lambda *a, **k: None
        try:
            for mod in mods:
                with self.subTest(modulo=mod):
                    directo = directo_en_proceso(mod)
                    por_relay = relay_en_proceso(mod, "--help")
                    self.assertEqual(por_relay, directo,
                                     f"relay {mod} --help sale {por_relay}, directo {directo}")
        finally:
            skill_al_dia.verificar = original
            relay.exigir_registro = registro

    def test_librerias_sin_main_no_expuestas(self):
        # En proceso vía la entrada real (relay.main): argparse rechaza el
        # subcomando desconocido con SystemExit(2). 0 intérpretes.
        # RELAY-UNA-LECTURA: `build_parser` → `modulos` → `_fuentes` releía
        # todo scripts/*.py por librería; se calcula una vez y se comparte.
        libs = sorted(p.stem for p in arbol_real.archivos("scripts/*.py")
                      if p.name not in ("relay.py",) and not con_main_resuelto(p))
        self.assertIn("procesos", libs)
        fuentes = relay._fuentes
        llamadas = []
        with mock.patch.object(turn, "_fuentes",
                               lambda: llamadas.append(1) or fuentes()):
            mods = relay.modulos()  # una sola lectura del árbol
            with mock.patch.object(relay, "modulos", return_value=mods):
                for mod in libs:
                    with self.subTest(modulo=mod):
                        rc = relay_en_proceso(mod)
                        self.assertNotEqual(rc, 0, f"relay expone {mod} sin main")
        self.assertLessEqual(len(llamadas), 2, f"_fuentes se llamó {len(llamadas)} veces")

    def test_sin_tabla_de_modulos_a_mano(self):
        fuente = script("relay").read_text(encoding="utf-8")
        for mod in sorted(p.stem for p in arbol_real.archivos("scripts/*.py") if p.stem != "relay"):
            with self.subTest(modulo=mod):
                self.assertIsNone(re.search(rf"['\"]{mod}['\"]", fuente),
                                   f"relay.py nombra {mod} a mano")

    def test_bloque_main_recibe_argv_sin_programa(self):
        # M-229: dream pasaba sys.argv entero y 'relay dream <cmd>' imprimía
        # el uso. Todo módulo despachable por relay declara la convención en
        # su bloque __main__: main(sys.argv[1:]) o main().
        mods = sorted(turn.modulos())
        self.assertIn("observa", mods)
        for mod in mods:
            with self.subTest(modulo=mod):
                self.assertTrue(
                    bloque_main_compatible(fuente(mod)),
                    f"{mod}: su __main__ no llama main(sys.argv[1:]) ni main()")

    def test_argumentos_llegan_al_modulo(self):
        # M-229: 'invocable' solo probaba --help. Con un subcomando real los
        # argumentos tienen que llegar: mismo código y misma salida que el
        # .py directo (umbrales sobre ruta inexistente sale 1, no el uso).
        # Testigo por subprocess: ejercita la entrada real con código y
        # salida (incluye la puerta de skill), mientras el resto va en
        # proceso.
        directo, por_relay = run_observa_on_missing()
        self.assertEqual(por_relay, directo, "salida relay observa")

    def test_subprocess_ignores_real_registry_dir(self):
        """A real-registry AGENT_RELAY_DIR never reaches the child (R1).

        With AGENT_RELAY_DIR pointing at the real registry in the
        environment, the run stays green and the real registry file is
        byte-identical afterwards.
        """
        real = registry._casa_real()
        self.assertTrue(real, "no real home known: nothing to isolate from")
        antes = read_registry_snapshot(real)
        with mock.patch.dict(os.environ, {registry.DIR_ENV: real}):
            with tempfile.TemporaryDirectory() as tmp:
                entorno = child_env(tmp)
                self.assertNotEqual(os.path.realpath(entorno[registry.DIR_ENV]),
                                    os.path.realpath(real))
            directo, por_relay = run_observa_on_missing()
        self.assertEqual(por_relay, directo, "salida relay observa")
        self.assertEqual(read_registry_snapshot(real), antes,
                         "the real registry changed")

    @lento('hereda salta_en_rapido de la clase; sin git ni subprocess reales')
    def test_puente_despachable_solo_si_destino_con_main(self):
        """Rojo sin el fix en cualquier base: juzga el destino, no el puente (R3).

        Dos puentes sintéticos con entrada en la tabla: el destino del primero
        declara `main` y el del segundo no. Con `_despachable(texto)` viejo
        bastaba `es_puente` y el segundo daba True (rojo); con el fix que
        resuelve el destino, da False (verde). No depende de los puentes que
        haya —o no haya— en la base.
        """
        import core.layout

        puente = "from core.bridge import alias; alias(__name__)\n"
        tabla = {
            "tte_viejo_con": ("dist", "tte_nuevo_con"),
            "tte_viejo_sin": ("dist", "tte_nuevo_sin"),
        }
        fuentes = {
            "dist.tte_nuevo_con": "def main(argv=None):\n    return 0\n",
            "dist.tte_nuevo_sin": "X = 1\n",
        }
        with mock.patch.dict(core.layout.MODULES, tabla):
            with mock.patch.object(turn, "_lee_modulo",
                                   side_effect=lambda nombre: fuentes[nombre]):
                self.assertTrue(relay._despachable(puente, "tte_viejo_con"))
                self.assertFalse(relay._despachable(puente, "tte_viejo_sin"))


if __name__ == "__main__":
    unittest.main()
