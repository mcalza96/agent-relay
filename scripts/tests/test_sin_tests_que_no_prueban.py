"""Candado QTEST-3 (2026-11-19): la suite no admite tests que no prueban nada. Detecta con AST,
sin ejecutar el head: (1) método de test sin ninguna aserción; (2) `try/except` dentro del test
que traga el fallo (`except: pass`, `except Exception` sin re-raise ni assert en el handler);
(3) mock (`patch`) que parcha la propia unidad bajo prueba: el test invoca el mismo objeto
parchado dentro del alcance del parche, o sea verifica el mock en vez del código real.

Montaje igual que QTEST-1b (`test_sin_repetidos.py`): el candado vive en la suite como TestCase,
sin script en `scripts/` ni hooks. Alcance deliberado: solo métodos `test*` de `test_*.py`;
el `tearDown` de limpieza (`except Exception: pass` al cerrar) y los `try/except` de
importación quedan fuera porque no verifican nada. `patch.dict` (entorno) queda fuera porque
no reemplaza comportamiento. Cada patrón trae su caso rojo (`test_detecta_*`): falla sin el
detector, pasa con él.
"""
import ast
import glob
import os
import unittest

AQUI = os.path.dirname(os.path.abspath(__file__))


def metodos_test(arbol):
    for clase in (n for n in ast.walk(arbol) if isinstance(n, ast.ClassDef)):
        for fn in clase.body:
            if isinstance(fn, (ast.FunctionDef, ast.AsyncFunctionDef)) and fn.name.startswith("test"):
                yield clase, fn


def es_asercion(nodo):
    if isinstance(nodo, ast.Assert):
        return True
    if isinstance(nodo, ast.Call):
        f = nodo.func
        nombre = f.attr if isinstance(f, ast.Attribute) else (f.id if isinstance(f, ast.Name) else "")
        if nombre.startswith("assert") or nombre.startswith("fail") or nombre == "skipTest":
            return True
    if isinstance(nodo, ast.With):
        # with self.assertRaises(...): el cuerpo verifica aunque no tenga asserts dentro
        return any(isinstance(i.context_expr, ast.Call) and es_asercion(i.context_expr)
                   for i in nodo.items)
    return False


def verifica(fn):
    """El método prueba algo: aserción directa o `raise SkipTest` explícito (no es verde falso)."""
    for nodo in ast.walk(fn):
        if es_asercion(nodo):
            return True
        if isinstance(nodo, ast.Raise) and "SkipTest" in ast.dump(nodo):
            return True
    return False


def handler_traga(handler):
    """Sin assert ni re-raise en el handler, la excepción muere ahí y el test sigue verde."""
    for nodo in ast.walk(handler):
        if isinstance(nodo, (ast.Assert, ast.Raise)):
            return False
        if isinstance(nodo, ast.Call) and es_asercion(nodo):
            return False
    return True


def nombres_importados(arbol):
    importados = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            for a in nodo.names:
                importados.add((a.asname or a.name).split(".")[0])
        elif isinstance(nodo, ast.ImportFrom):
            for a in nodo.names:
                if a.name != "*":
                    importados.add(a.asname or a.name)
    return importados


def objetivo_parche(llamada):
    """(modulo, atributo) que un `patch` reemplaza, o None (incluye `patch.dict`: entorno)."""
    f = llamada.func
    if isinstance(f, ast.Name):
        if f.id != "patch":
            return None
        es_patch, base = True, None
    elif isinstance(f, ast.Attribute):
        if f.attr == "object" and isinstance(f.value, (ast.Attribute, ast.Name)):
            base = f.value
            es_patch = (base.attr == "patch" if isinstance(base, ast.Attribute)
                        else base.id == "patch")
            if es_patch and len(llamada.args) >= 2:
                mod = llamada.args[0]
                atr = llamada.args[1]
                if (isinstance(mod, ast.Name) and isinstance(atr, ast.Constant)
                        and isinstance(atr.value, str)):
                    if any(k.arg == "wraps" for k in llamada.keywords):
                        return None  # envuelve el real: sigue probando código de verdad
                    return (mod.id, atr.value)
            return None
        es_patch = f.attr == "patch"
        base = None
    else:
        return None
    if es_patch and llamada.args and isinstance(llamada.args[0], ast.Constant):
        # patch("modulo.objeto[.sub]") / mock.patch("...")
        partes = str(llamada.args[0].value).split(".")
        if any(k.arg == "wraps" for k in llamada.keywords):
            return None
        if len(partes) >= 2:
            return (".".join(partes[:-1]), partes[-1])
    return None


def invoca(nodo, mod, atr):
    return any(isinstance(c, ast.Call) and isinstance(c.func, ast.Attribute)
               and c.func.attr == atr and isinstance(c.func.value, ast.Name)
               and (c.func.value.id == mod or c.func.value.id == mod.split(".")[-1])
               for c in ast.walk(nodo))


def parches_sut(arbol, fn, importados):
    """Parches cuyo objeto se invoca dentro de su alcance: el test verifica el mock."""
    hallados = []
    for dec in getattr(fn, "decorator_list", []):
        if isinstance(dec, ast.Call):
            obj = objetivo_parche(dec)
            if obj and obj[0].split(".")[-1] in importados and invoca(fn, *obj):
                hallados.append((dec.lineno, f"@{obj[0]}.{obj[1]} invocado en el test"))
    for nodo in ast.walk(fn):
        if not isinstance(nodo, ast.With):
            continue
        for item in nodo.items:
            if not isinstance(item.context_expr, ast.Call):
                continue
            obj = objetivo_parche(item.context_expr)
            if obj and obj[0].split(".")[-1] in importados and invoca(nodo, *obj):
                hallados.append((item.context_expr.lineno,
                                 f"{obj[0]}.{obj[1]} parchado e invocado en su alcance"))
    return hallados


class SinTestsQueNoPruebanTest(unittest.TestCase):
    def _arboles(self):
        for ruta in sorted(glob.glob(os.path.join(AQUI, "test_*.py"))):
            with open(ruta, encoding="utf-8") as f:
                yield ruta, ast.parse(f.read())

    def test_sin_metodos_sin_asercion(self):
        vacios = [f"{os.path.basename(r)}:{fn.lineno} {c.name}.{fn.name}"
                  for r, a in self._arboles() for c, fn in metodos_test(a) if not verifica(fn)]
        self.assertEqual(vacios, [], "test sin assert: pasa aunque el código esté roto; "
                         "agrega la aserción o borra el test")

    def test_sin_except_que_traga_el_fallo(self):
        tragados = [f"{os.path.basename(r)}:{h.lineno} {c.name}.{fn.name}"
                    for r, a in self._arboles() for c, fn in metodos_test(a)
                    for n in ast.walk(fn) if isinstance(n, ast.Try) for h in n.handlers
                    if handler_traga(h)]
        self.assertEqual(tragados, [], "except sin assert ni raise: el fallo muere ahí; "
                         "re-lanza, afirma, o saca el parsing a un helper")

    def test_sin_mock_de_la_unidad_bajo_prueba(self):
        suplantados = [f"{os.path.basename(r)}:{lin} {c.name}.{fn.name} {d}"
                       for r, a in self._arboles()
                       for c, fn in metodos_test(a)
                       for lin, d in parches_sut(a, fn, nombres_importados(a))]
        self.assertEqual(suplantados, [], "patch invocado en su alcance: el test verifica "
                         "el mock, no el código; parcha colaboradores, no lo verificado")

    # Casos rojos: cada patrón se demuestra con un test que falla sin el detector y pasa con él.
    def test_detecta_metodo_sin_asercion(self):
        malo = ast.parse("import unittest\nclass T(unittest.TestCase):\n"
                         "    def test_nada(self):\n        x = 1 + 1\n")
        bueno = ast.parse("import unittest\nclass T(unittest.TestCase):\n"
                          "    def test_algo(self):\n        self.assertEqual(1 + 1, 2)\n")
        self.assertEqual([fn.name for _, fn in metodos_test(malo) if not verifica(fn)], ["test_nada"])
        self.assertEqual([fn.name for _, fn in metodos_test(bueno) if not verifica(fn)], [])

    def test_detecta_except_que_traga_el_fallo(self):
        malo = ast.parse("import unittest\nclass T(unittest.TestCase):\n"
                         "    def test_t(self):\n        try:\n            f()\n"
                         "        except Exception:\n            pass\n")
        bueno = ast.parse("import unittest\nclass T(unittest.TestCase):\n"
                          "    def test_t(self):\n        with self.assertRaises(ValueError):\n"
                          "            f()\n")
        malos = [h for _, fn in metodos_test(malo) for n in ast.walk(fn)
                 if isinstance(n, ast.Try) for h in n.handlers if handler_traga(h)]
        buenos = [h for _, fn in metodos_test(bueno) for n in ast.walk(fn)
                  if isinstance(n, ast.Try) for h in n.handlers if handler_traga(h)]
        self.assertEqual(len(malos), 1)
        self.assertEqual(buenos, [])

    def test_detecta_mock_de_la_unidad_bajo_prueba(self):
        arbol = ast.parse("from unittest.mock import patch\nimport wake\n"
                          "import unittest\nclass T(unittest.TestCase):\n"
                          "    def test_t(self):\n"
                          "        with patch.object(wake, 'run', return_value=1):\n"
                          "            self.assertEqual(wake.run(), 1)\n")
        fn = next(fn for _, fn in metodos_test(arbol))
        self.assertEqual(len(parches_sut(arbol, fn, nombres_importados(arbol))), 1)
        arbol2 = ast.parse("from unittest.mock import patch\nimport wake\n"
                           "import unittest\nclass T(unittest.TestCase):\n"
                           "    def test_t(self):\n"
                           "        with patch.object(wake, 'sleep'):\n"
                           "            self.assertEqual(wake.run(), 1)\n")
        fn2 = next(fn for _, fn in metodos_test(arbol2))
        self.assertEqual(parches_sut(arbol2, fn2, nombres_importados(arbol2)), [])


if __name__ == "__main__":
    unittest.main()
