"""Candados GATE-DOS-NIVELES (rebanada gate.py): el verde del árbol se reserva a la completa.

La entrega corre solo los tests afectados (`_seleccion_gate` → `_gate_registro`
→ `_gate_incremental`); el registro corre la suite completa aunque el árbol ya
haya pasado incremental. Eso exige que el incremental NO marque la caché verde
por árbol: si la marcara, el registro reutilizaría el verde sin correr la
completa. El reparto entre entrega y registro vive en `gate_cola` (otra
rebanada); aquí solo el invariante de `gate.py`.

- La entrega con diff de un módulo es incremental con sus módulos; con
  COMPARTIDOS o no-.py cae a completa (caracterización de `_seleccion_gate`,
  en verde antes y después).
- `_gate_registro` despacha por esa selección sin llamar a la completa cuando
  toca incremental (el camino de la entrega).
- Rojo sin el fix: el incremental deja fila `ok-incremental` sin crear
  `scrum-gate-verde`; el árbol sigue pidiendo suite completa.
- La fila de caché por árbol la escribe `gate()` (caracterización) y el chequeo
  de caché sigue en un solo punto de scripts/dw/.

Unitarios con dobles: ni un proceso real (git, el gate y Popen son dobles).
"""
import ast
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from dw import gate as dw_gate  # noqa: E402

CANDADO_GLOBAL = True  # AST de scripts/dw


def _proyecto_descubrimiento(base: Path):
    """(project, gestion): proyecto falso con gate por descubrimiento."""
    project = str(base / "app")
    os.makedirs(project, exist_ok=True)
    gest = str(base / "gestion")
    os.makedirs(gest, exist_ok=True)
    Path(project, ".scrum.toml").write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gest)
    return project, gest


class GitDoble:
    """git falso para la selección: un prod cambiado y dos tests, uno afectado."""

    def __init__(self, cambiados, contenidos, desde="b" * 40, arbol="e" * 40):
        self.cambiados = cambiados
        self.contenidos = contenidos
        self.desde = desde
        self.arbol = arbol

    def __call__(self, project, *args):
        a = list(args)
        if a[:2] == ["rev-parse", "refs/remotes/origin/main"]:
            return "c" * 40
        if a[0] == "rev-parse" and len(a) == 2 and a[1].endswith("^{commit}"):
            return a[1][:-9]
        if a[0] == "rev-parse" and len(a) == 2 and a[1].endswith("^{tree}"):
            return self.arbol
        if a[0] == "merge-base":
            return self.desde
        if a[:3] == ["diff", "--name-only", "--no-renames"]:
            return "\n".join(self.cambiados) + ("\n" if self.cambiados else "")
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return "\n".join(sorted(self.contenidos)) + "\n"
        if a[0] == "show":
            ref, _, ruta = a[1].partition(":")
            try:
                return self.contenidos[ruta]
            except KeyError:
                raise AssertionError(f"show inesperado: {a!r}")
        raise AssertionError(f"git inesperado: {a!r}")


CONTENIDOS_UN_MODULO = {
    "prod_foo.py": "VALOR = 1\n",
    "tests/test_foo.py": "import unittest\nimport prod_foo\n",
    "tests/test_otro.py": "import unittest\n",
    "scripts/tests/__init__.py": "",
}


class SeleccionTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)

    @contextlib.contextmanager
    def _seleccion(self, cambiados):
        project, _ = _proyecto_descubrimiento(Path(self.temp.name))
        git = GitDoble(cambiados, CONTENIDOS_UN_MODULO)
        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s):
            yield project

    def test_entrega_un_modulo_corre_solo_sus_tests(self):
        # La entrega con diff de un módulo corre solo sus tests (incremental
        # con los módulos); si corriera la suite completa, este candado cae.
        with self._seleccion(["prod_foo.py"]) as project:
            seleccion = dw_gate._seleccion_gate(project, None, "a" * 40, None)
        self.assertEqual(seleccion[0], "incremental")
        self.assertEqual(seleccion[2], ["test_foo"])

    def test_entrega_compartidos_o_no_py_corre_completa(self):
        # COMPARTIDOS y los no-.py son invisibles al grafo: suite completa.
        for cambiados, motivo in ((["scripts/dev_worktree.py"], "el diff toca COMPARTIDOS"),
                                  (["docs/nota.md"], "el diff toca no-.py")):
            with self._seleccion(cambiados) as project:
                self.assertEqual(dw_gate._seleccion_gate(project, None, "a" * 40, None),
                                 ("completa", motivo))

    def test_gate_registro_de_entrega_despacha_incremental(self):
        # La entrega usa `_seleccion_gate`: con un módulo, incremental con sus
        # módulos y sin llamar al gate completo.
        with self._seleccion(["prod_foo.py"]) as project:
            with patch.object(dw_gate, "gate",
                              side_effect=AssertionError("entrega: sin suite completa")) as completa, \
                 patch.object(dw_gate, "_gate_incremental",
                              return_value="a" * 40) as incremental:
                dw_gate._gate_registro(project, "a" * 40, None, ticket="T-1")
        completa.assert_not_called()
        incremental.assert_called_once()
        self.assertEqual(incremental.call_args[0][2], ["test_foo"])

    def test_gate_registro_de_entrega_compartidos_despacha_completa(self):
        # Con COMPARTIDOS la entrega cae a la suite completa.
        with self._seleccion(["scripts/dev_worktree.py"]) as project:
            with patch.object(dw_gate, "gate", return_value="a" * 40) as completa, \
                 patch.object(dw_gate, "_gate_incremental",
                              side_effect=AssertionError("compartidos: sin incremental")) as incremental:
                dw_gate._gate_registro(project, "a" * 40, None, ticket="T-1")
        incremental.assert_not_called()
        completa.assert_called_once()


class IncrementalVerdeTest(unittest.TestCase):
    def test_incremental_no_marca_el_verde_del_arbol(self):
        # Rojo sin el fix (DOS-NIVELES): el verde por árbol se reserva a la
        # suite completa; si el incremental lo marcara, el registro
        # reutilizaría el verde sin correr completa.
        base = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(base, ignore_errors=True))
        project = str(base / "app")
        os.makedirs(project)
        Path(project, ".scrum.toml").write_text(
            'gate = "python3 -m unittest discover -s tests"\n')
        gitdir = base / "gitdir"
        gitdir.mkdir()

        def git(repo, *args):
            a = list(args)
            if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
                return "e" * 40
            if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
                return str(gitdir)
            raise AssertionError(f"git inesperado: {a!r}")

        def corre(*_a, **_k):
            print("Ran 1 test in 0.001s\n\nOK\n")
            return 0

        filas = []
        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: filas.append(f)), \
             patch.object(dw_gate, "_correr_en_temporal", side_effect=corre), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            dw_gate._gate_incremental(project, "a" * 40, ["test_a"], "b" * 40)
        self.assertEqual(filas[-1]["modo"], "incremental")
        self.assertFalse((gitdir / "scrum-gate-verde").is_file())


class CacheTest(unittest.TestCase):
    def test_cache_por_arbol_la_escribe_el_gate(self):
        # Con el árbol ya verde, el gate deja una fila `cache` con la etapa
        # pedida (la entrega) sin correr la suite.
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        comunes = Path(temp.name) / "comunes"
        comunes.mkdir()
        (comunes / "scrum-gate-verde").write_text("ARBOL\n")
        filas = []

        def git(*args):
            if args[2].endswith("^{tree}"):
                return "ARBOL"
            if "--git-common-dir" in args:
                return str(comunes)
            if args[1:3] == ("merge-base", "refs/remotes/origin/main"):
                return "BASE"
            raise AssertionError(f"git inesperado: {args}")

        with patch.multiple(dw_gate, git=git, _commit=lambda *_: "TIP",
                             _carga_1m=lambda: 0.0,
                             _registrar_gate=lambda p, f: filas.append(f)), \
             patch.object(dw_gate, "_verificar_gate",
                          side_effect=AssertionError("no debe correr")), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate.gate("/tmp/proyecto-falso", "SHA", ticket="T-1",
                                          etapa="entrega"), "TIP")
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["resultado"], filas[0]["etapa"], filas[0]["modo"]),
                         ("cache", "entrega", "completa"))

    def test_un_solo_chequeo_de_cache_en_dw(self):
        # Una sola cadena "scrum-gate-verde" en scripts/dw/.
        dw = Path(dw_gate.__file__).parent
        hallados = [(r.name, n.lineno) for r in dw.glob("*.py")
                    for n in ast.walk(ast.parse(r.read_text(encoding="utf-8")))
                    if isinstance(n, ast.Constant) and n.value == "scrum-gate-verde"]
        self.assertEqual(len(hallados), 1, hallados)


if __name__ == "__main__":
    unittest.main()
