"""Candado AST para mantener la política común fuera de los adapters."""
from __future__ import annotations

CANDADO_GLOBAL = True

import ast
import posixpath
import re
from pathlib import Path
import tempfile
import unittest


RAIZ = Path(__file__).resolve().parents[2]

# (regla, archivo relativo, símbolo). Cada excepción tiene un dueño explícito
# que la retirará; exigir su presencia hace que esta lista solo pueda achicarse.
EXCEPCIONES = {
    ("politica", "adapters/opencode/lanzar.py", "_load_queue"): "LANZAR-NUCLEO",
    ("politica", "adapters/opencode/lanzar.py", "_active_counts"): "LANZAR-NUCLEO",
    ("politica", "adapters/opencode/lanzar.py", "try_launch_one"): "LANZAR-NUCLEO",
    ("politica", "adapters/opencode/lanzar.py", "main"): "LANZAR-NUCLEO",
    ("politica", "adapters/opencode/inbox.js", "esLider"): "DESPERTAR-DISPARO",
    ("politica", "adapters/opencode/inbox.js", "lanzarKick"): "DESPERTAR-DISPARO",
    ("politica", "adapters/opencode/inbox.js", "barridoRuta"): "DESPERTAR-DISPARO",
    ("politica", "adapters/opencode/inbox.js", "pidVivo"): "DESPERTAR-DISPARO",
    ("politica", "adapters/opencode/wake.py", "reap_finished"): "WAKE-PUERTO",
    ("politica", "adapters/opencode/wake.py", "reap_borrados"): "WAKE-PUERTO",
    ("politica", "adapters/opencode/wake.py", "sweep"): "DESPERTAR-DISPARO",
    ("politica", "adapters/opencode/wake.py", "reap"): "WAKE-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isSleepBlocked"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isGitBlocked"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isSubagentRolBlocked"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isLaunchctlBlocked"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "parseKillPids"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isProtectedCommand"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isDescendantDouble"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "managedCloseBlocked"): "GUARD-PUERTO",
    ("politica", "adapters/opencode/guard.js", "isLongCommand"): "GUARD-PUERTO",
    ("politica", "scripts/dw/nucleo.py", "_idle"): "INTEGRAR-PUERTO",
}


def _modulo(path: Path, base: Path) -> str:
    return ".".join(path.relative_to(base).with_suffix("").parts)


def _importaciones(nodo: ast.AST, modulo: str, paquete: str) -> list[str]:
    if isinstance(nodo, ast.Import):
        return [alias.name for alias in nodo.names]
    if isinstance(nodo, ast.ImportFrom):
        if nodo.level:
            prefijo = paquete.split(".")
            base = ".".join(prefijo[:len(prefijo) - nodo.level + 1])
            base = ".".join(p for p in (base, nodo.module or "") if p)
        else:
            base = nodo.module or ""
        return [base, *[".".join(p for p in (base, alias.name) if p)
                        for alias in nodo.names]]
    return []


def _politica(nombre: str) -> bool:
    return (nombre == "sweep" or nombre.startswith("reap") or
            nombre.startswith("diagnose") or nombre.startswith("tick") or
            nombre.startswith("cola") or nombre.startswith("cupo") or nombre in {
                "_load_queue", "_active_counts", "try_launch_one",
                "esLider", "lanzarKick", "barridoRuta", "pidVivo",
                "isSleepBlocked", "isGitBlocked", "isSubagentRolBlocked",
                "isLaunchctlBlocked", "parseKillPids", "isProtectedCommand",
                "isDescendantDouble", "managedCloseBlocked", "isLongCommand", "_idle"})


def _funciones_js(texto: str) -> set[str]:
    return set(re.findall(
        r"(?:\bfunction\s+|\b(?:const|let|var)\s+)([A-Za-z_$][\w$]*)\s*(?:=\s*(?:async\s*)?(?:\([^)]*\)|[\w$]+)\s*=>|\()",
        texto))


def _imports_js(texto: str) -> set[str]:
    """Extrae especificadores de imports estáticos y dinámicos sin ejecutar JS."""
    patron = re.compile(
        r"\bimport\s+(?:[^;\n]*?\s+from\s*)?['\"]([^'\"]+)['\"]"
        r"|\b(?:require|import)\s*\(\s*['\"]([^'\"]+)['\"]\s*\)")
    return {spec for match in patron.findall(texto) for spec in match if spec}


def _destino_adapter_js(path: Path, spec: str, adapters: Path) -> str | None:
    if not spec.startswith("."):
        return None
    destino = Path(path.parent, spec)
    normalizado = Path(posixpath.normpath(destino.as_posix()))
    try:
        relativo = normalizado.relative_to(adapters)
    except ValueError:
        return None
    # Una ruta relativa dentro del árbol adapters identifica una dependencia
    # entre módulos aunque el archivo destino todavía no exista.
    return relativo.with_suffix("").as_posix()


def _violaciones(raiz: Path) -> set[tuple[str, str, str]]:
    halladas: set[tuple[str, str, str]] = set()
    scripts = raiz / "scripts"
    adapters = raiz / "adapters"
    adapter_modules: dict[str, str] = {}
    for path in adapters.rglob("*.py"):
        module = _modulo(path, adapters)
        adapter_modules[module] = path.parent.relative_to(adapters).as_posix()

    for path in scripts.rglob("*.py"):
        rel = path.relative_to(raiz).as_posix()
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=rel)
        package = _modulo(path, scripts)
        for node in ast.walk(tree):
            if isinstance(node, (ast.Import, ast.ImportFrom)):
                if any(name == "adapters" or name.startswith("adapters.")
                       for name in _importaciones(node, package, package)):
                    halladas.add(("import_scripts", rel, "adapters"))

    for path in adapters.rglob("*.py"):
        rel = path.relative_to(raiz).as_posix()
        family = path.parent.relative_to(adapters).as_posix()
        module = _modulo(path, adapters)
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=rel)
        for node in ast.walk(tree):
            if (isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and
                    (_politica(node.name) or
                     (rel == "adapters/opencode/lanzar.py" and node.name == "main"))):
                halladas.add(("politica", rel, node.name))
            if isinstance(node, (ast.Import, ast.ImportFrom)):
                for imported in _importaciones(node, module, module):
                    target = imported.removeprefix("adapters.")
                    target_family = adapter_modules.get(target)
                    if target_family and target_family != family:
                        halladas.add(("adapter_import", rel, target))
    for path in adapters.rglob("*.js"):
        rel = path.relative_to(raiz).as_posix()
        familia = path.relative_to(adapters).parts[0]
        texto = path.read_text(encoding="utf-8")
        for nombre in _funciones_js(texto):
            if _politica(nombre):
                halladas.add(("politica", rel, nombre))
        for spec in _imports_js(texto):
            destino = _destino_adapter_js(path, spec, adapters)
            destino_familia = destino.split("/", 1)[0] if destino else None
            if (familia != "lib" and destino_familia and destino_familia not in {familia, "lib"}):
                halladas.add(("adapter_import", rel, destino.replace("/", ".")))

    idle = scripts / "dw/nucleo.py"
    if idle.exists():
        tree = ast.parse(idle.read_text(encoding="utf-8"), filename="scripts/dw/nucleo.py")
        if any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)) and n.name == "_idle"
               for n in ast.walk(tree)):
            halladas.add(("politica", "scripts/dw/nucleo.py", "_idle"))
    return halladas


def _aplicar_excepciones(violaciones: set[tuple[str, str, str]],
                         excepciones: dict[tuple[str, str, str], str]) -> set[tuple[str, str, str]]:
    muertas = set(excepciones) - violaciones
    if muertas:
        raise AssertionError(f"Excepciones muertas: {sorted(muertas)}")
    return violaciones - set(excepciones)


class FronteraNucleoTest(unittest.TestCase):
    def test_punto_de_entrada_barrido_vive_en_scripts(self):
        barrido = RAIZ / "scripts" / "barrido.py"
        self.assertTrue(barrido.is_file())
        self.assertNotIn("adapters", barrido.relative_to(RAIZ).parts)

    def test_frontera_y_excepciones_vigentes(self):
        violaciones = _violaciones(RAIZ)
        restantes = _aplicar_excepciones(violaciones, EXCEPCIONES)
        self.assertEqual(set(), restantes, f"Violaciones nuevas: {sorted(restantes)}")

    def test_ast_detecta_las_tres_clases_de_violacion(self):
        with tempfile.TemporaryDirectory() as temp:
            raiz = Path(temp)
            (raiz / "scripts").mkdir()
            (raiz / "adapters/a").mkdir(parents=True)
            (raiz / "adapters/b").mkdir(parents=True)
            (raiz / "scripts/x.py").write_text("import adapters.b.mod\n")
            (raiz / "adapters/a/core.py").write_text(
                "from adapters.b.core import VALUE\ndef reap_tasks(): pass\n")
            (raiz / "adapters/b/mod.py").write_text("VALUE = 1\n")
            (raiz / "adapters/b/core.py").write_text("VALUE = 1\n")
            halladas = _violaciones(raiz)
            self.assertIn(("import_scripts", "scripts/x.py", "adapters"), halladas)
            self.assertIn(("politica", "adapters/a/core.py", "reap_tasks"), halladas)
            self.assertIn(("adapter_import", "adapters/a/core.py", "b.core"), halladas)

    def test_excepcion_muerta_falla(self):
        excepcion = ("politica", "adapters/a/core.py", "sweep")
        with self.assertRaisesRegex(AssertionError, "Excepciones muertas"):
            _aplicar_excepciones(set(), {excepcion: "WAKE-PUERTO"})

    def test_excepcion_viva_se_acepta_con_ticket(self):
        excepcion = ("politica", "adapters/a/core.js", "lanzarKick")
        violaciones = {excepcion}
        self.assertEqual(set(), _aplicar_excepciones(
            violaciones, {excepcion: "WAKE-PUERTO"}))

    def test_harness_cargar_y_adaptadores_son_imports_validos(self):
        with tempfile.TemporaryDirectory() as temp:
            raiz = Path(temp)
            (raiz / "scripts").mkdir()
            (raiz / "scripts/x.py").write_text(
                "import harness\nharness.cargar(root, nombre)\n"
                "harness.adaptadores(root)\n")
            self.assertFalse(any(v[0] == "import_scripts" for v in _violaciones(raiz)))

    def test_js_detecta_funciones_de_disparo_y_liderazgo(self):
        with tempfile.TemporaryDirectory() as temp:
            raiz = Path(temp)
            (raiz / "adapters/opencode").mkdir(parents=True)
            (raiz / "adapters/opencode/inbox.js").write_text(
                "function esLider() {}\nconst lanzarKick = () => {};\n")
            halladas = _violaciones(raiz)
            self.assertIn(("politica", "adapters/opencode/inbox.js", "esLider"), halladas)
            self.assertIn(("politica", "adapters/opencode/inbox.js", "lanzarKick"), halladas)

    def test_js_detecta_imports_entre_familias_y_omite_los_validos(self):
        with tempfile.TemporaryDirectory() as temp:
            raiz = Path(temp)
            (raiz / "adapters/opencode").mkdir(parents=True)
            (raiz / "adapters/claude").mkdir(parents=True)
            (raiz / "adapters/opencode/x.js").write_text(
                "import { y } from '../claude/y.js';\n"
                "import '../claude/side.js';\n"
                "const a = require('../claude/req.js');\n"
                "const b = import('../claude/dynamic.js');\n"
                "import external from 'package';\n"
                "import './same.js';\n")
            halladas = _violaciones(raiz)
            self.assertEqual({
                ("adapter_import", "adapters/opencode/x.js", "claude.y"),
                ("adapter_import", "adapters/opencode/x.js", "claude.side"),
                ("adapter_import", "adapters/opencode/x.js", "claude.req"),
                ("adapter_import", "adapters/opencode/x.js", "claude.dynamic"),
            }, {v for v in halladas if v[0] == "adapter_import"})
            self.assertNotIn(("adapter_import", "adapters/opencode/x.js", "opencode.same"), halladas)
            with self.assertRaises(AssertionError):
                self.assertEqual(set(), _aplicar_excepciones(halladas, {}))


if __name__ == "__main__":
    unittest.main()
