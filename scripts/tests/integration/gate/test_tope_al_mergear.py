"""Candado estático TOPE-HUERFANO (M-643 opción b): el mecanismo muerto no vuelve.

Mira código ejecutable, no comentarios ni documentación: constantes string del
AST salvo docstrings. Lo prohibido es el mecanismo, no la prosa: el docstring de
`scripts/frontera.py` que nombra el archivo viejo queda fuera del candado.

- rojo: el literal en una constante de código;
- verde: el mismo literal en un comentario (y en un docstring).

Se conservan los dos tests de `VersionadoTest` porque `frontera.txt` (T1/T3)
los nombra como deuda congelada: siguen guardando `frontera.archivos_nucleo`,
que vive y se usa en la regla R5. El candado nuevo es puro (AST y `os.walk`);
esos dos siguen siendo integración, como antes.
"""
import ast
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

AQUI = Path(__file__).resolve().parent

# El candado recorre el núcleo completo: el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

RAIZ = Path(__file__).resolve().parents[3]  # scripts/
LITERAL = "tope-nucleo"  # el literal vive en tests/, fuera del núcleo escaneado

import gate.boundary as tope  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def lineas_ejecutables(texto: str) -> list[int]:
    """Líneas con el literal en strings del AST, sin comentarios ni docstrings."""
    arbol = ast.parse(texto)
    docstrings = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            if nodo.body and isinstance(nodo.body[0], ast.Expr):
                valor = nodo.body[0].value
                if isinstance(valor, ast.Constant) and isinstance(valor.value, str):
                    docstrings.add(id(valor))
    return sorted(n.lineno for n in ast.walk(arbol)
                  if isinstance(n, ast.Constant) and isinstance(n.value, str)
                  and id(n) not in docstrings and LITERAL in n.value)


def _nucleo_py():
    for raiz, dirs, ficheros in os.walk(RAIZ):
        dirs[:] = sorted(d for d in dirs
                         if d not in ("tests", "__pycache__") and not d.startswith("."))
        for nombre in sorted(ficheros):
            if nombre.endswith(".py"):
                yield Path(raiz) / nombre


def git_en(repo, *args):
    proc = subprocess.run(["git", "-C", repo, "-c", "user.name=t",
                           "-c", "user.email=t@t", *args],
                          capture_output=True, text=True, timeout=60)
    if proc.returncode:
        raise ValueError(f"git {' '.join(args)}: {proc.stderr.strip()}")
    return proc.stdout.strip()


@lento('repo git temporal: solo lo versionado, sin tests')
@integracion
class VersionadoTest(unittest.TestCase):
    def test_solo_lo_versionado_y_sin_tests(self):
        with tempfile.TemporaryDirectory() as tmp:
            git_en(tmp, "init", "-q")
            scripts = os.path.join(tmp, "scripts")
            os.makedirs(os.path.join(scripts, "tests"))
            prod = os.path.join(scripts, "a.py")
            with open(prod, "w", encoding="utf-8") as f:
                f.write("x = 1\n")
            with open(os.path.join(scripts, "suelto.py"), "w", encoding="utf-8") as f:
                f.write("y = 2\n")
            with open(os.path.join(scripts, "tests", "test_x.py"), "w", encoding="utf-8") as f:
                f.write("z = 3\n")
            git_en(tmp, "add", "scripts/a.py", "scripts/tests/test_x.py")
            git_en(tmp, "commit", "-qm", "base")
            with open(os.path.join(scripts, "nuevo.py"), "w", encoding="utf-8") as f:
                f.write("w = 4\n")
            vistos = tope.archivos_nucleo(scripts=scripts)
            self.assertEqual(vistos, [prod])

    def test_sin_repo_cae_al_walk(self):
        with tempfile.TemporaryDirectory() as tmp:
            solo = os.path.join(tmp, "solo.py")
            with open(solo, "w", encoding="utf-8") as f:
                f.write("x = 1\n")
            self.assertEqual(tope.archivos_nucleo(scripts=tmp), [solo])


class LiteralEnCodigoTest(unittest.TestCase):
    """Rojo con el literal en código; verde con el mismo literal en prosa."""

    def test_literal_en_constante_de_codigo_es_rojo(self):
        self.assertEqual(lineas_ejecutables(f'RUTA = "scripts/{LITERAL}.txt"\n'), [1])

    def test_literal_en_comentario_es_verde(self):
        fuente = f'# RUTA = "scripts/{LITERAL}.txt"\nX = 1\n'
        self.assertEqual(lineas_ejecutables(fuente), [])

    def test_literal_en_docstring_es_verde(self):
        fuente = f'"""Archivo viejo: {LITERAL}.txt ya no existe."""\nX = 1\n'
        self.assertEqual(lineas_ejecutables(fuente), [])

    def test_docstring_de_frontera_no_cuenta(self):
        ruta = RAIZ / "gate/boundary.py"
        self.assertEqual(lineas_ejecutables(ruta.read_text(encoding="utf-8")), [])


class NucleoSinLiteralTest(unittest.TestCase):
    """El candado sobre el árbol real: ningún .py del núcleo lleva el literal en código."""

    def test_ningun_py_del_nucleo_lleva_el_literal_en_codigo(self):
        rutas = list(_nucleo_py())
        self.assertGreater(len(rutas), 0, "el escaneo del núcleo no encontró archivos")
        malas = []
        for ruta in rutas:
            lineas = lineas_ejecutables(ruta.read_text(encoding="utf-8"))
            if lineas:
                malas.append(f"{ruta.relative_to(RAIZ)}:{','.join(map(str, lineas))}")
        self.assertEqual(malas, [], "el mecanismo de topes volvió al núcleo")


if __name__ == "__main__":
    unittest.main()
