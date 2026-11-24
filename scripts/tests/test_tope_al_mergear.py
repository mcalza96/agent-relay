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
import contextlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import inbox  # noqa: E402
import pr_watch  # noqa: E402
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


# R3 (M-770): `registrar-pr` baja los topes EN EL HEAD y registra ese head, sin
# que ningún dev toque el txt. Ningún test lanza procesos: `git`, `line`,
# `pr_watch` y las fases del registro se sustituyen por dobles; la línea y el
# recibo viven en un tempdir. El candado de abajo FALLA sobre la base (sin el
# flujo) porque el head registrado sigue siendo el de la entrega.
_VIEJO = "b" * 40
_NUEVO = "f" * 40
_MAIN_R3 = "c" * 40
_BLOB_VIEJO = "# cabecera\nscripts/chico.py:1180\nscripts/inbox.py:1660\n"


class AjusteDeTopesTest(unittest.TestCase):
    """Helpers puros del ajuste: bajar, sacar excepción, nunca subir, idempotente."""

    def test_baja_de_1180_a_1100(self):
        contenido, cambios = dw_registro._ajuste_topes(
            _BLOB_VIEJO, {"scripts/chico.py": 1100, "scripts/inbox.py": 1660})
        self.assertEqual(dw_registro._lineas_topes(contenido)["scripts/chico.py"], 1100)
        self.assertNotIn("1180", contenido)
        self.assertEqual(cambios, [("scripts/chico.py", 1180, 1100)])

    def test_saca_excepcion_que_ya_cabe_en_mil(self):
        contenido, cambios = dw_registro._ajuste_topes(
            _BLOB_VIEJO, {"scripts/chico.py": 999, "scripts/inbox.py": 1660})
        self.assertNotIn("scripts/chico.py", dw_registro._lineas_topes(contenido))
        self.assertEqual(cambios, [("scripts/chico.py", 1180, None)])

    def test_nunca_sube_tope(self):
        contenido, cambios = dw_registro._ajuste_topes(
            _BLOB_VIEJO, {"scripts/chico.py": 1200, "scripts/inbox.py": 1660})
        self.assertEqual(contenido, _BLOB_VIEJO)
        self.assertEqual(cambios, [])

    def test_idempotente_cuando_ya_esta_bajado(self):
        ajustado, _ = dw_registro._ajuste_topes(
            _BLOB_VIEJO, {"scripts/chico.py": 1100, "scripts/inbox.py": 1660})
        de_nuevo, cambios = dw_registro._ajuste_topes(
            ajustado, {"scripts/chico.py": 1100, "scripts/inbox.py": 1660})
        self.assertEqual(de_nuevo, ajustado)
        self.assertEqual(cambios, [])

    def test_ruta_que_desaparecio_no_se_borra(self):
        contenido, cambios = dw_registro._ajuste_topes(
            _BLOB_VIEJO, {"scripts/inbox.py": 1660})
        self.assertEqual(contenido, _BLOB_VIEJO)
        self.assertEqual(cambios, [])

    def test_tamanos_son_del_head_no_del_disco(self):
        def falso(project, *args):
            if args[:2] == ("ls-tree", "-r"):
                return "scripts/chico.py\nscripts/tests/test_x.py\nscripts/nota.md\n"
            if args[:1] == ("show",):
                return "\n".join(["x = 1"] * 1100)
            raise AssertionError(f"git inesperado: {args}")
        with mock.patch.object(dw_registro, "git", side_effect=falso):
            self.assertEqual(dw_registro._tamanos_en_head("/repo", _VIEJO),
                             {"scripts/chico.py": 1100})

    def test_subject_aceptado_por_el_guardia_de_linea(self):
        subject = dw_registro._subject_ajuste([("scripts/chico.py", 1180, 1100)])
        self.assertTrue(subject.startswith(dw_registro._AJUSTE_TOPE), subject)


class BajaTopeEnRegistroTest(unittest.TestCase):
    """Candado M-770: 1180→1100 termina registrada con tope 1100 sin tocar el txt."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = base / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        self.dir_linea = base / "linea-n"
        (self.dir_linea / "scripts").mkdir(parents=True)
        (self.dir_linea / "scripts" / "tope-nucleo.txt").write_text(
            _BLOB_VIEJO, encoding="utf-8")
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": "a" * 40,
                      "gestion": str(self.gestion), "directory": str(self.dir_linea),
                      "status": "open"}
        (self.root / ".lineas" / "n.json").write_text(json.dumps(self.linea), encoding="utf-8")
        self.entry = {"id": "T-N--PM-test--001", "project": self.project,
                      "branch": "dev/T-N", "base": "a" * 40, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_T-N",
                      "linea": "n", "ticket": "T-N", "pm": "PM-test"}
        self.observado = {"pr": 7, "pr_repo": "owner/app", "pr_branch": "pm/n",
                          "pr_head": _VIEJO}
        self.llamadas = []
        self.encolar = mock.Mock(return_value={"id": "G-R3"})
        self.sin_blob = False
        self.local_distinto = False

    def _git(self, project, *args):
        self.llamadas.append(args)
        if args[:1] == ("fetch",):
            return ""
        if args == ("rev-parse", "refs/remotes/origin/main"):
            return _MAIN_R3
        if args == ("rev-parse", "HEAD"):
            return "1" * 40 if self.local_distinto else _VIEJO
        if args == ("rev-parse", _VIEJO):
            return _VIEJO
        if args == ("show", f"{_VIEJO}:{dw_registro._TOPE_NUCLEO}"):
            if self.sin_blob:
                raise ValueError("path does not exist in head")
            return _BLOB_VIEJO
        if args == ("show", f"{_NUEVO}:{dw_registro._TOPE_NUCLEO}"):
            return (self.dir_linea / "scripts" / "tope-nucleo.txt").read_text(encoding="utf-8")
        if args[:2] == ("ls-tree", "-r"):
            return "scripts/chico.py\nscripts/inbox.py\n"
        if args[:1] == ("show",):
            n = 1100 if args[1].endswith("chico.py") else 1660
            return "\n".join(["x = 1"] * n)
        return ""

    def _registrar(self):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(status="delivered", commit="e" * 40, linea="n")
        inbox.write_request(str(dw_registro.receipt(str(self.root), self.entry["id"])), data)
        parches = [
            mock.patch.object(dw_registro, "_entry", return_value=self.entry),
            mock.patch.object(dw_registro, "_pedidos_de_pr", return_value=[]),
            mock.patch.object(dw_registro, "_pr_registration",
                              return_value=dict(self.observado)),
            mock.patch.object(dw_registro, "git", side_effect=self._git),
            mock.patch.object(dw_registro, "_traer_revision", return_value=None),
            mock.patch.object(dw_registro, "_exigir_linea_solo_codigo", return_value=None),
            mock.patch.object(dw_registro, "_exigir_adapters_en_files", return_value=False),
            mock.patch.object(dw_registro, "_rechazo_congela", return_value=None),
            mock.patch.object(dw_registro, "_exigir_files_en_diff_de_pr", return_value=None),
            mock.patch.object(dw_registro, "_ancestor", return_value=True),
            mock.patch.object(dw_registro, "_solapado_con_otro_pr", return_value=None),
            mock.patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
            mock.patch.object(dw_registro, "_gate_reutilizado", return_value=None),
            mock.patch("gate_cola.encolar", self.encolar),
            mock.patch("despliegue.cupo", return_value=1),
            mock.patch.object(pr_watch, "pull_identity",
                              return_value=dict(self.observado, pr_head=_NUEVO)),
            mock.patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()),
            mock.patch("despliegue.aviso", return_value=""),
            mock.patch.object(dw_registro, "_mover_fila_reported", return_value=None),
            mock.patch.object(dw_registro, "_avisar_pr_al_po", return_value=None),
        ]
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            return dw_registro.register_pr(str(self.root), self.entry["id"], 7, _VIEJO,
                                           via_linea=True)

    def test_archivo_baja_de_1180_a_1100_termina_registrado_con_tope_1100(self):
        """Candado M-770: en base FALLA (registra el head viejo); con el flujo, verde."""
        resultado = self._registrar()
        self.assertEqual(resultado["pr_head"], _NUEVO)
        self.assertIn(("push", "origin", "pm/n"), self.llamadas)
        commits = [a for a in self.llamadas if a[:1] == ("commit",)]
        self.assertEqual(len(commits), 1)
        self.assertEqual(commits[0][1:3], ("--only", dw_registro._TOPE_NUCLEO))
        self.assertTrue(commits[0][-1].startswith(dw_registro._AJUSTE_TOPE), commits[0])
        # Nadie tocó el txt a mano: lo reescribió el flujo desde el blob del head.
        ajustado = dw_registro._lineas_topes(
            (self.dir_linea / "scripts" / "tope-nucleo.txt").read_text(encoding="utf-8"))
        self.assertEqual(ajustado["scripts/chico.py"], 1100)
        self.assertEqual(ajustado["scripts/inbox.py"], 1660)

    def test_gate_se_encola_sobre_el_head_ajustado(self):
        self._registrar()
        self.encolar.assert_called_once()
        self.assertEqual(self.encolar.call_args.kwargs["sha"], _NUEVO)

    def test_sin_blob_de_topes_no_crea_commit(self):
        self.sin_blob = True
        resultado = self._registrar()
        self.assertEqual(resultado["pr_head"], _VIEJO)
        self.assertFalse([a for a in self.llamadas if a[:1] in (("commit",), ("push",))])

    def test_worktree_fuera_del_head_falla_cerrado(self):
        self.local_distinto = True
        with self.assertRaisesRegex(ValueError, "no está en el head"):
            self._registrar()


if __name__ == "__main__":
    unittest.main()
