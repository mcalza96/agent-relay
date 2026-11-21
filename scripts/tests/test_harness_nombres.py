"""Candado 1 (HARNESS-PUERTO): el nucleo no nombra ningun harness en codigo.

Recorre `scripts/*.py` y `scripts/*/` (salvo `scripts/tests/`: los tests
nombran harnesses por necesidad, para probarlos) y falla si un archivo
menciona un harness fuera de docstrings y comentarios: literales
(`session_v2`, rutas del harness, el CLI) o `import adapters`. La prosa
historica (docstrings) no cuenta: documenta de donde vino, no ata el codigo.

Los archivos aun sin migrar viven en `scripts/harness-menciones.txt`, que
solo puede achicarse (mismo patron que `scripts/trinquete.py`): el test
falla si un archivo listado ya esta limpio o si uno con marca no esta
listado. Determinista, sin fixtures ni procesos.
"""
import ast
import os
import sys
import unittest

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
sys.path.insert(0, SCRIPTS)
import trinquete  # noqa: E402

# Candado global: recorre scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

LISTA = os.path.join(SCRIPTS, "harness-menciones.txt")

# Literales propios de un harness fuera de docstrings. Trio del ticket:
# el nombre, la tabla de sesiones y la ruta de datos.
MARCADORES = ["opencode", "session_v2"]


def _docstrings(arbol):
    """Ids de los Constant que son docstring (modulo, funcion, clase)."""
    vistos = set()

    def _es_doc(nodo):
        cuerpo = getattr(nodo, "body", None)
        if not cuerpo:
            return
        primero = cuerpo[0]
        if (isinstance(primero, ast.Expr) and isinstance(primero.value, ast.Constant)
                and isinstance(primero.value.value, str)):
            vistos.add(id(primero.value))

    _es_doc(arbol)
    for nodo in ast.walk(arbol):
        if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            _es_doc(nodo)
    return vistos


def marcas_de(ruta):
    """Marcas de harness en literales de codigo e imports (no docstrings)."""
    with open(ruta, encoding="utf-8") as f:
        arbol = ast.parse(f.read(), filename=ruta)
    doc = _docstrings(arbol)
    halladas = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str):
            if id(nodo) in doc:
                continue
            for marca in MARCADORES:
                if marca in nodo.value:
                    halladas.add(marca)
        elif isinstance(nodo, ast.Import):
            for alias in nodo.names:
                if alias.name.split(".")[0] == "adapters":
                    halladas.add("import adapters")
        elif isinstance(nodo, ast.ImportFrom):
            if (nodo.module or "").split(".")[0] == "adapters":
                halladas.add("import adapters")
    return halladas


def archivos_nucleo():
    """Todos los .py de scripts/ salvo tests/."""
    out = []
    for raiz, dirs, ficheros in os.walk(SCRIPTS):
        dirs[:] = sorted(d for d in dirs
                         if d != "tests" and not d.startswith(".") and d != "__pycache__")
        for fn in sorted(ficheros):
            if fn.endswith(".py"):
                out.append(os.path.join(raiz, fn))
    return out


class NucleoSinNombresTest(unittest.TestCase):
    def test_sin_marcas_nuevas_y_lista_que_solo_achica(self):
        permitidos = trinquete.known(LISTA)
        con_marca = {}
        for ruta in archivos_nucleo():
            marcas = marcas_de(ruta)
            if marcas:
                con_marca[os.path.relpath(ruta, os.path.join(SCRIPTS, ".."))] = marcas
        nuevas = sorted(set(con_marca) - permitidos)
        self.assertEqual(nuevas, [],
                         f"el nucleo nombra un harness fuera de la lista: {nuevas} "
                         f"(limpia el archivo o justifica la excepcion)")
        viejas = sorted(permitidos - set(con_marca))
        self.assertEqual(viejas, [],
                         f"ya limpios, sacalos de harness-menciones.txt: {viejas}")

    def test_lista_solo_rutas_de_scripts(self):
        for linea in trinquete.known(LISTA):
            self.assertTrue(linea.startswith("scripts/") and linea.endswith(".py"),
                            f"la lista solo admite archivos del nucleo: {linea!r}")


if __name__ == "__main__":
    unittest.main()
