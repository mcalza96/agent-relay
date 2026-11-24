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
directorio de tests (puro AST, sin procesos). Punto 2 (M-1302/M-2): los dos
guardias de `dw/registro.py` aceptan el commit de ajuste del flujo sin
aflojar nada: subject `Ajusta tope-nucleo` solo si toca el archivo de topes,
y `tope-nucleo.txt` exento del files-check solo si los blobs prueban que
baja topes y saca excepciones (nunca sube ni agrega).
"""
import ast
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_harness_tope as tope  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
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


# Punto 2 (M-1302, respuesta M-2 de claude): ninguno de estos tests lanza
# procesos reales; `git`, `line` y `_ancestor` se sustituyen por dobles.
_BASE_TOPE = ("# cabecera\n"
              "scripts/dream.py:1411\n"
              "scripts/inbox.py:1660\n"
              "scripts/x.py:900\n")  # excepción: cabe en 1.000
_AJUSTE_SHA = "a" * 40
_BASE_LINEA = "d" * 40
_HEAD_LINEA = "e" * 40
_MAIN = "c" * 40
_HEAD = "b" * 40


class AjusteTopeEnLineaTest(unittest.TestCase):
    """A) `_exigir_linea_solo_codigo`: allowlist de un subject, con candado."""

    def _git(self, archivos, subject="Ajusta tope-nucleo: baja dream 1411→1400"):
        def falso(project, *args):
            if args[:1] == ("rev-parse",):
                return _HEAD_LINEA
            if args[:1] == ("log",):
                return f"{_AJUSTE_SHA} {subject}\n"
            if args[:1] == ("diff-tree",):
                return "\n".join(archivos) + "\n"
            raise AssertionError(f"git inesperado: {args}")
        return falso

    def _exigir(self, archivos, subject=None):
        linea = {"project": "/repo", "base": _BASE_LINEA, "branch": "pm/x"}
        git_doble = self._git(archivos) if subject is None else self._git(archivos, subject)
        with mock.patch.object(dw_registro, "line", return_value=linea), \
             mock.patch.object(dw_registro, "_ancestor", return_value=True), \
             mock.patch.object(dw_registro, "git", side_effect=git_doble):
            return dw_registro._exigir_linea_solo_codigo("/inbox", "x")

    def test_acepta_el_subject_del_ajuste_si_solo_toca_el_tope(self):
        # Rojo sin el fix: base rechaza el commit directo por no ser Integra/
        # Reintegra/Sincroniza/Revierte; con el fix pasa.
        self.assertIsNone(self._exigir(["scripts/tope-nucleo.txt"]))

    def test_rechaza_el_ajuste_si_toca_otro_archivo(self):
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tope-nucleo.txt", "scripts/dw/gate.py"])
        texto = str(ctx.exception)
        self.assertIn("no puede mezclarse con código", texto)
        self.assertIn("scripts/tope-nucleo.txt", texto)

    def test_otro_subject_sigue_rechazado(self):
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tope-nucleo.txt"], subject="Baja el tope a mano")
        self.assertIn("commit directo", str(ctx.exception))

    def test_sin_diff_no_se_exime_y_falla_cerrado(self):
        def git_roto(project, *args):
            raise ValueError("git roto")
        with mock.patch.object(dw_registro, "git", side_effect=git_roto):
            self.assertFalse(dw_registro._toca_solo_tope_nucleo("/repo", _AJUSTE_SHA))


class SoloAchicaBlobTest(unittest.TestCase):
    """B) comparación pura de blobs: solo bajar topes y sacar excepciones."""

    def test_baja_tope_y_saca_excepcion_es_solo_achica(self):
        head = "# otra cabecera\nscripts/dream.py:1400\nscripts/inbox.py:1660\n"
        self.assertTrue(dw_registro._solo_achica_topes(_BASE_TOPE, head))

    def test_sube_tope_no_es_solo_achica(self):
        head = _BASE_TOPE.replace("scripts/dream.py:1411", "scripts/dream.py:1412")
        self.assertFalse(dw_registro._solo_achica_topes(_BASE_TOPE, head))

    def test_agrega_excepcion_no_es_solo_achica(self):
        head = _BASE_TOPE + "scripts/y.py:900\n"
        self.assertFalse(dw_registro._solo_achica_topes(_BASE_TOPE, head))

    def test_agrega_tope_alto_no_es_solo_achica(self):
        head = _BASE_TOPE + "scripts/y.py:1100\n"
        self.assertFalse(dw_registro._solo_achica_topes(_BASE_TOPE, head))

    def test_saca_tope_que_no_cabe_en_mil_no_es_solo_achica(self):
        head = _BASE_TOPE.replace("scripts/inbox.py:1660\n", "")
        self.assertFalse(dw_registro._solo_achica_topes(_BASE_TOPE, head))

    def test_solo_cambia_comentario_es_solo_achica(self):
        head = _BASE_TOPE.replace("# cabecera", "# cabecera nueva")
        self.assertTrue(dw_registro._solo_achica_topes(_BASE_TOPE, head))

    def test_blob_ilegible_no_exime(self):
        self.assertFalse(dw_registro._solo_achica_topes(_BASE_TOPE, "scripts/x.py:no-numero\n"))


class FilesEnDiffTopeTest(unittest.TestCase):
    """B) `_exigir_files_en_diff`: el tope solo-bajado no exige Files."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = base / "inbox"
        (self.root / "archivo").mkdir(parents=True)
        ticket = self.gestion / "epic-x" / "tickets" / "T-TOPE.md"
        ticket.parent.mkdir(parents=True)
        # Files NO declara tope-nucleo.txt: ningún dev lo toca.
        ticket.write_text("# T-TOPE\n\n## Files\n\n- `scripts/dw/registro.py`\n",
                          encoding="utf-8")
        self.entry = {"id": "T-TOPE--PM-test--001", "project": "/repo",
                      "ticket": "T-TOPE", "gestion": str(self.gestion)}

    def _exigir(self, cambios, antes, despues):
        def falso(project, *args):
            if args[:2] == ("diff", "--name-only"):
                return "\n".join(cambios)
            if args[:1] == ("show",) and ":" in args[1]:
                sha, _ruta = args[1].split(":", 1)
                if sha == _MAIN:
                    return antes
                if sha == _HEAD:
                    return despues
            raise AssertionError(f"git inesperado: {args}")
        with mock.patch.object(dw_registro, "git", side_effect=falso):
            return dw_registro._exigir_files_en_diff(
                [self.entry], str(self.root), "/repo", _MAIN, _HEAD)

    def test_tope_que_solo_baja_no_exige_files(self):
        # Rojo sin el fix: base ve el archivo fuera de Files y rechaza.
        head = "# otra cabecera\nscripts/dream.py:1400\nscripts/inbox.py:1660\n"
        self.assertIsNone(self._exigir(["scripts/tope-nucleo.txt"], _BASE_TOPE, head))

    def test_tope_que_sube_sigue_exigiendo_files(self):
        head = _BASE_TOPE.replace("scripts/dream.py:1411", "scripts/dream.py:1412")
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tope-nucleo.txt"], _BASE_TOPE, head)
        self.assertIn("scripts/tope-nucleo.txt", str(ctx.exception))

    def test_tope_que_agrega_excepcion_sigue_exigiendo_files(self):
        head = _BASE_TOPE + "scripts/y.py:900\n"
        with self.assertRaises(ValueError) as ctx:
            self._exigir(["scripts/tope-nucleo.txt"], _BASE_TOPE, head)
        self.assertIn("scripts/tope-nucleo.txt", str(ctx.exception))

    def test_sin_blobs_comparables_no_exime(self):
        def git_roto(project, *args):
            raise ValueError("git roto")
        with mock.patch.object(dw_registro, "git", side_effect=git_roto):
            self.assertFalse(dw_registro._tope_nucleo_solo_achica("/repo", _MAIN, _HEAD))


if __name__ == "__main__":
    unittest.main()
