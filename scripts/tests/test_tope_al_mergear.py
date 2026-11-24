"""Candados TOPE-AL-MERGEAR: el tope baja en el flujo, no a mano.

- El veredicto del candado 3 (`test_harness_tope.veredicto`, puro) es verde
  cuando un archivo queda bajo su tope, incluido bajo 1.000 con excepcion
  (ese verde es el fix: sin el, el mismo caso era rojo). Sigue rojo sobre
  el tope, sobre 1.000 sin excepcion, y con excepcion de tope <= 1.000.
- `archivos_nucleo` lee solo lo versionado (`git ls-files`): un .py no
  versionado bajo `scripts/` no cambia el conjunto (determinista por arbol).
- Ningun test escribe .py bajo el `scripts/` real (fuera de `tests/` y de
  tempdirs): el walk anterior veia esos droppings y el veredicto dejaba de
  ser funcion del arbol.

Todo con dobles o repos temporales salvo el scan estatico del propio
directorio de tests (puro AST, sin procesos). El ajuste del flujo en
`register_pr` (bajar topes y sacar excepciones que ya caben, sin subir
nunca) se prueba al cablearlo: el diseno esta pendiente de decision (ver
reporte TOPE-AL-MERGEAR).
"""
import ast
import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_harness_tope as tope  # noqa: E402
from integracion import integracion  # noqa: E402

AQUI = os.path.dirname(os.path.abspath(__file__))

# Candado global: recorre los tests en disco; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

TOPES = {"scripts/dream.py": 1411}


class VeredictoTest(unittest.TestCase):
    def test_bajo_su_tope_es_verde_con_el_fix(self):
        self.assertEqual(tope.veredicto(TOPES, {"scripts/dream.py": 1400}), [])

    def test_bajo_mil_con_excepcion_es_verde(self):
        self.assertEqual(tope.veredicto(TOPES, {"scripts/dream.py": 900}), [])

    def test_igual_al_tope_es_verde(self):
        self.assertEqual(tope.veredicto(TOPES, {"scripts/dream.py": 1411}), [])

    def test_sobre_su_tope_sigue_rojo(self):
        fallos = tope.veredicto(TOPES, {"scripts/dream.py": 1412})
        self.assertEqual(len(fallos), 1)
        self.assertIn("pasan el tope 1411", fallos[0])

    def test_sobre_mil_sin_excepcion_sigue_rojo(self):
        fallos = tope.veredicto({}, {"scripts/nuevo.py": 1001})
        self.assertEqual(len(fallos), 1)
        self.assertIn("sin excepcion", fallos[0])

    def test_bajo_mil_sin_excepcion_es_verde(self):
        self.assertEqual(tope.veredicto({}, {"scripts/nuevo.py": 999}), [])

    def test_excepcion_con_tope_chico_sigue_roja(self):
        fallos = tope.veredicto({"scripts/x.py": 900}, {"scripts/x.py": 900})
        self.assertEqual(len(fallos), 1)
        self.assertIn("saca la excepcion", fallos[0])

    def test_archivo_ajeno_a_la_lista_no_falla(self):
        self.assertEqual(tope.veredicto(TOPES, {"scripts/dream.py": 1411,
                                                "scripts/otro.py": 10}), [])


def _git(repo, *args):
    proc = subprocess.run(["git", "-C", repo, "-c", "user.name=t",
                           "-c", "user.email=t@t", *args],
                          capture_output=True, text=True, timeout=60)
    if proc.returncode:
        raise ValueError(f"git {' '.join(args)}: {proc.stderr.strip()}")
    return proc.stdout.strip()


@integracion
class VersionadoTest(unittest.TestCase):
    def test_solo_lo_versionado_y_sin_tests(self):
        with tempfile.TemporaryDirectory() as tmp:
            _git(tmp, "init", "-q")
            scripts = os.path.join(tmp, "scripts")
            os.makedirs(os.path.join(scripts, "tests"))
            prod = os.path.join(scripts, "a.py")
            with open(prod, "w", encoding="utf-8") as f:
                f.write("x = 1\n")
            with open(os.path.join(scripts, "suelto.py"), "w", encoding="utf-8") as f:
                f.write("y = 2\n")
            with open(os.path.join(scripts, "tests", "test_x.py"), "w", encoding="utf-8") as f:
                f.write("z = 3\n")
            _git(tmp, "add", "scripts/a.py", "scripts/tests/test_x.py")
            _git(tmp, "commit", "-qm", "base")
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


# Raices que apuntan al checkout real (no a fixtures ni tempdirs): escribir
# o borrar bajo ellas durante la suite contamina el walk de los candados.
_REALES = {"HERE", "SCRIPTS", "RAIZ", "ROOT", "REPO", "SKILL", "AQUI"}
_ESCRIBE_METODO = {"write_text", "write_bytes", "unlink", "rmdir"}
_BORRA_OS = {"makedirs", "mkdir", "remove", "rmtree"}
_COPIA_OS = {"copy", "copy2", "move", "copytree"}


def _es_real(nodo):
    """True si el nodo designa una ruta bajo el checkout real."""
    if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str):
        v = nodo.value
        if v.startswith(("/", "~")):
            return False
        partes = v.split("/")
        # El literal trae `scripts/` (con slash): `os.path.join(base,
        # "scripts", ...)` con base fixture no lo trae y no se marca.
        return "scripts/" in v and "scripts/tests/" not in v and "tests" not in partes
    if isinstance(nodo, ast.Name):
        return nodo.id in _REALES
    if isinstance(nodo, ast.Attribute):
        return _es_real(nodo.value)
    if isinstance(nodo, ast.BinOp):
        return _es_real(nodo.left)
    if isinstance(nodo, ast.Subscript):
        return _es_real(nodo.value)
    if isinstance(nodo, ast.JoinedStr):
        nombres = {n.id for n in ast.walk(nodo) if isinstance(n, ast.Name)}
        if nombres & _REALES:
            return True
        if any(isinstance(v, ast.FormattedValue) for v in nodo.values):
            return False
        return any(_es_real(v) for v in nodo.values)
    if isinstance(nodo, ast.Call):
        f = nodo.func
        es_join = (isinstance(f, ast.Name) and f.id in ("join", "Path")) or (
            isinstance(f, ast.Attribute) and f.attr in ("join", "Path"))
        if es_join:
            return any(_es_real(a) for a in nodo.args)
        if isinstance(f, ast.Attribute):
            return _es_real(f.value)
        return False
    return False


def _objetivos_escritura(nodo):
    """Nodos objetivo que la llamada crea, escribe o borra (posiblemente varios)."""
    f = nodo.func
    if isinstance(f, ast.Attribute) and f.attr in _ESCRIBE_METODO:
        return [f.value]
    if isinstance(f, ast.Attribute) and f.attr == "rename":
        return [f.value] + list(nodo.args[:1])
    if isinstance(f, ast.Attribute) and f.attr in _BORRA_OS | _COPIA_OS:
        return list(nodo.args[:1]) if f.attr in _BORRA_OS else list(nodo.args[1:2])
    if isinstance(f, ast.Name) and f.id == "open" and len(nodo.args) >= 2:
        modo = nodo.args[1]
        if (isinstance(modo, ast.Constant) and isinstance(modo.value, str)
                and "w" in modo.value):
            return [nodo.args[0]]
    return []


def _viola_fuente(texto):
    """Lineas con escrituras/borrados bajo el scripts/ real en una fuente, o []."""
    try:
        arbol = ast.parse(texto)
    except SyntaxError:
        return []
    malas = []
    for nodo in ast.walk(arbol):
        if not isinstance(nodo, ast.Call):
            continue
        for objetivo in _objetivos_escritura(nodo):
            if _es_real(objetivo):
                malas.append(getattr(nodo, "lineno", 0))
                break
    return sorted(malas)


def _viola_archivo(ruta):
    with open(ruta, encoding="utf-8") as f:
        return _viola_fuente(f.read())


class DetectorTest(unittest.TestCase):
    def test_abre_scripts_real_para_escribir_viola(self):
        self.assertEqual(_viola_fuente("open('scripts/x.py', 'w')"), [1])

    def test_write_text_bajo_scripts_real_viola(self):
        self.assertEqual(_viola_fuente("Path(SCRIPTS, 'x.py').write_text('a')"), [1])

    def test_lectura_del_checkout_real_no_viola(self):
        self.assertEqual(_viola_fuente("Path(SCRIPTS, 'x.py').read_text()"), [])

    def test_escritura_en_fixture_no_viola(self):
        self.assertEqual(
            _viola_fuente("(self.project / 'scripts' / 'x.py').write_text('a')"), [])
        self.assertEqual(
            _viola_fuente("open(os.path.join(tmp, 'scripts', 'x.py'), 'w')"), [])

    def test_make_dirs_real_viola(self):
        self.assertEqual(_viola_fuente("os.makedirs(os.path.join(SCRIPTS, 'd'))"), [1])


class SinEscriturasEnScriptsTest(unittest.TestCase):
    def test_ningun_test_escribe_py_bajo_scripts_real(self):
        malas = []
        for ruta in sorted(os.listdir(AQUI)):
            if not ruta.startswith("test_") or not ruta.endswith(".py"):
                continue
            lineas = _viola_archivo(os.path.join(AQUI, ruta))
            if lineas:
                malas.append(f"{ruta}:{','.join(map(str, lineas))}")
        self.assertEqual(malas, [],
                         "tests que escriben bajo el scripts/ real (usa tempdir o fixture)")


if __name__ == "__main__":
    unittest.main()
