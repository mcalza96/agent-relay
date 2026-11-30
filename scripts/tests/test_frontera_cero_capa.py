"""Candados FRONTERA-CERO-CAPA: bajo `adapters/` solo harness de verdad.

Rojos sin el fix, uno por entrada borrada de `frontera.txt`:
(a) `adapters/hermes-kanban` y `adapters/gate` eran R0 (familia no declarada);
(b) la marca del doble chocaba con prosa del núcleo (R2 en harness.py y
    observa.py);
(c) el doble definía tres funciones públicas fuera de la lista blanca (R4).

Ninguna aserción se relaja: cada caso sintético sigue siendo rojo donde debe.
"""

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

import ast
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[1]
sys.path.insert(0, str(HERE.parent))
import arbol_real  # noqa: E402
import frontera  # noqa: E402

CANDADO_GLOBAL = True

SIMULADORES = ("terminar", "simular_pregunta", "simular_herramienta")


def _fuentes_nucleo(raiz):
    """(ruta posix, Path) del código Python del núcleo, sin tests."""
    for base in ("scripts", "adapters/lib"):
        carpeta = raiz / base
        if not carpeta.is_dir():
            continue
        for path in sorted(carpeta.rglob("*.py")):
            if "tests" not in path.parts:
                yield path.relative_to(raiz).as_posix(), path


def _arbol_minimo(raiz):
    for rel in ("scripts/harness.py", "scripts/gate/boundary.py"):
        destino = raiz / rel
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text("", encoding="utf-8")


class FronteraCeroCapaTest(unittest.TestCase):
    def test_a_todo_directorio_de_adapters_es_familia_declarada(self):
        """R0: una familia se declara por harness.py o por el adapter del gate."""
        v = arbol_real.violaciones_reales()
        self.assertNotIn(("R0", "adapters/hermes-kanban", ""), v)
        self.assertNotIn(("R0", "adapters/gate", ""), v)
        self.assertFalse([x for x in v if x[0] == "R0" and x[1].startswith("adapters/")], v)
        self.assertFalse(any(r == "R4" and "hermes-kanban" in p for r, p, _ in v), v)
        self.assertFalse((RAIZ / "adapters" / "hermes-kanban").exists())
        self.assertTrue((RAIZ / "references" / "hermes-kanban" / "create_backlog.py").is_file())

        declaradas = frontera._declaradas(RAIZ, frontera._familias(RAIZ))
        for subdir in sorted((RAIZ / "adapters").iterdir()):
            if subdir.is_dir() and subdir.name != "lib":
                with self.subTest(adapter=subdir.name):
                    self.assertIn(subdir.name, declaradas)

        # La regla sigue vetando un directorio nuevo sin familia declarada.
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            _arbol_minimo(raiz)
            (raiz / "adapters" / "gate").mkdir(parents=True)
            (raiz / "adapters" / "gate" / "python_unittest.py").write_text(
                "def _main(): pass\n", encoding="utf-8")
            (raiz / "adapters" / "inventado").mkdir()
            (raiz / "adapters" / "inventado" / "x.py").write_text("x = 1\n", encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertFalse(any(r == "R0" and p == "adapters/gate" for r, p, _ in v))
            self.assertIn(("R0", "adapters/inventado", ""), v)

    def test_b_marca_del_doble_no_es_prosa_del_nucleo(self):
        """R2: la marca del doble no puede ser una palabra que el núcleo use."""
        v = arbol_real.violaciones_reales()
        self.assertNotIn(("R2", "scripts/harness.py", "falso"), v)
        self.assertNotIn(("R2", "scripts/observe/observe.py", "falso"), v)
        self.assertFalse(any(r == "R2" and d == "falso" for r, _, d in v), v)

        dobles = []
        for nombre, tiene in sorted(frontera._familias(RAIZ).items()):
            fuente = (RAIZ / "adapters" / nombre / "harness.py")
            if tiene and "en memoria" in fuente.read_text(encoding="utf-8"):
                dobles.append(nombre)
        self.assertEqual(len(dobles), 1, "tiene que haber un solo doble en memoria")
        for doble in dobles:
            marca = frontera._TOKEN.findall(doble)
            for rel, path in _fuentes_nucleo(RAIZ):
                arbol = ast.parse(path.read_text(encoding="utf-8"), filename=rel)
                for nombre in frontera._identificadores(arbol):
                    toks = frontera._TOKEN.findall(nombre)
                    with self.subTest(fuente=rel, marca=doble):
                        self.assertFalse(
                            any(toks[i:i + len(marca)] == marca
                                for i in range(len(toks) - len(marca) + 1)),
                            f"{rel} nombra a {doble}")

        # Un choque nuevo sigue siendo R2: la regla no se relajó.
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            _arbol_minimo(raiz)
            adapter = raiz / "adapters" / "marca_nueva" / "harness.py"
            adapter.parent.mkdir(parents=True)
            adapter.write_text("MARCAS = ()\n", encoding="utf-8")
            (raiz / "scripts" / "prosa.py").write_text(
                'TEXTO = "la marca_nueva del núcleo"\n', encoding="utf-8")
            self.assertIn(("R2", "scripts/prosa.py", "marca_nueva"),
                          frontera.violaciones(raiz))

    def test_c_el_adapter_de_pruebas_no_define_simuladores_publicos(self):
        """R4: los controles del doble viven en tests, no en el adapter."""
        v = arbol_real.violaciones_reales()
        for nombre in SIMULADORES:
            with self.subTest(simulador=nombre):
                self.assertFalse(any(r == "R4" and d == nombre for r, _, d in v), v)

        # Reemplazo 1:1 de las tres entradas borradas: los tres siguen en tests.
        texto = (HERE / "doble_ficticio.py").read_text(encoding="utf-8")
        for nombre in SIMULADORES:
            self.assertIn(f"def {nombre}(", texto)

        # Una función pública nueva en un adapter sigue siendo R4.
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            _arbol_minimo(raiz)
            adapter = raiz / "adapters" / "nuevo" / "harness.py"
            adapter.parent.mkdir(parents=True)
            adapter.write_text("MARCAS = ()\ndef crear(root): pass\ndef publica(): pass\n",
                               encoding="utf-8")
            self.assertIn(("R4", "adapters/nuevo/harness.py", "publica"),
                          frontera.violaciones(raiz))


if __name__ == "__main__":
    unittest.main()
