"""TMPDIR-AISLADO (M-1967, enmienda 1): el núcleo aísla, el adapter solo traduce.

Cinco criterios: el allowlist del gate no hereda TMPDIR/TMP/TEMP y `_correr_en_temporal`
fija las tres a un temp propio por corrida; el adapter reparte un subdirectorio por
worker sobre una base corta por corrida; no queda carga de `tmpdir.py` ni módulo
que aislar; `_raiz()` no sale de la raíz git; y el candado nombra el directorio
intruso. `CANDADO_GLOBAL = True` hace que
el gate incremental corra siempre este módulo. Sin git real nuevo: dobles y AST.
"""
from __future__ import annotations

import ast
import os
from pathlib import Path
import re
import tempfile
import unittest
from unittest import mock

import core.roles as roles  # noqa: E402 -- el bootstrap del gate ya pone scripts/ en sys.path
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True

RAIZ = Path(__file__).resolve().parents[2]
SCRIPTS = RAIZ / "scripts"
ADAPTERS = RAIZ / "adapters" / "gate"
GATE = SCRIPTS / "gate/runner.py"
PARALELO = ADAPTERS / "python_parallel.py"
SERIAL = ADAPTERS / "python_unittest.py"
TMPDIR_ADAPTER = ADAPTERS / "tmpdir.py"


def _arbol(ruta: Path) -> ast.AST:
    return ast.parse(ruta.read_text(encoding="utf-8"), filename=str(ruta))


def _asignacion(arbol: ast.AST, nombre: str) -> ast.AST:
    return next(n for n in arbol.body if isinstance(n, (ast.Assign, ast.AnnAssign))
                and any(isinstance(t, ast.Name) and t.id == nombre
                        for t in ([n.target] if isinstance(n, ast.AnnAssign) else n.targets)))


def _config(buzon):
    return f'[roles.po]\nbuzon = "{buzon}"\n'


class NucleoTest(unittest.TestCase):
    def test_el_allowlist_no_hereda_el_temp_de_la_maquina(self):
        permitido = _asignacion(_arbol(GATE), "ENTORNO_SUITE")
        nombres = {e.value for e in permitido.value.elts}
        self.assertFalse(nombres & {"TMPDIR", "TMP", "TEMP"})
        # M-1967 punto 4: HOME se hereda (los tests hacen git commit).
        self.assertIn("HOME", nombres)
        self.assertIn("PATH", nombres)

    def test_correr_en_temporal_crea_temp_y_fija_las_tres_del_hijo(self):
        funcion = next(n for n in ast.walk(_arbol(GATE))
                       if isinstance(n, ast.FunctionDef) and n.name == "_correr_en_temporal")
        texto = ast.get_source_segment(GATE.read_text(encoding="utf-8"), funcion)
        self.assertIn('os.path.join(base, "tmp")', texto)
        self.assertIn("os.makedirs(tmp_suite, exist_ok=True)", texto)
        self.assertIn('" ".join(f"{k}={shlex.quote(tmp_suite)}" for k in ("TMPDIR", "TMP", "TEMP"))', texto)
        self.assertIn('["sh", "-c", f"{prefijo} {p}"]', texto)
        self.assertLess(texto.index("tmp_suite ="), texto.index("correr_fases("))


class AdapterTest(unittest.TestCase):
    def test_cada_worker_recibe_un_subdirectorio_de_base_corta(self):
        arbol = _arbol(PARALELO)
        asignadas = [n for n in ast.walk(arbol) if isinstance(n, ast.Assign)
                     and any(isinstance(t, ast.Subscript) and isinstance(t.slice, ast.Constant)
                             and t.slice.value == "TMPDIR" for t in n.targets)]
        self.assertEqual(len(asignadas), 1, "una sola traducción de TMPDIR en el adapter")
        destino = ast.get_source_segment(PARALELO.read_text(encoding="utf-8"), asignadas[0])
        self.assertIn('os.path.join(base_corta, f"w{indice}")', destino)
        self.assertNotIn('os.environ.get("TMPDIR"', destino)
        texto = PARALELO.read_text(encoding="utf-8")
        self.assertIn('tempfile.mkdtemp(prefix="dw-w-", dir="/tmp")', texto)
        self.assertIn("os.makedirs(entorno[\"TMPDIR\"], exist_ok=True)", texto)
        self.assertIn("shutil.rmtree(base_corta, ignore_errors=True)", texto)

    def test_no_queda_carga_de_tmpdir_ni_llamada_al_bootstrap_viejo(self):
        for ruta in (PARALELO, SERIAL):
            texto = ruta.read_text(encoding="utf-8")
            self.assertNotIn("spec_from_file_location", texto, str(ruta))
            self.assertNotIn("fijar_tmpdir_propio", texto, str(ruta))
            self.assertNotIn("SCRUM_SUITE_TMPDIR_PROPIO", texto, str(ruta))
        self.assertNotIn("fijar_tmpdir_propio", GATE.read_text(encoding="utf-8"))
        self.assertFalse(TMPDIR_ADAPTER.exists(), "adapters/gate/tmpdir.py debe estar borrado")


class ResolucionTest(unittest.TestCase):
    def test_intruso_en_el_temp_no_gana_a_la_config_propia(self):
        with tempfile.TemporaryDirectory() as falso_temp:
            raiz_temp = Path(falso_temp)
            # Árbol falso del proyecto en la raíz del temp, sin git real.
            (raiz_temp / "scripts").mkdir()
            (raiz_temp / "scripts" / "roles.py").write_text("")
            config_local(raiz_temp).write_text(_config("intruso"))
            proyecto = raiz_temp / "proyecto"
            (proyecto / ".agent-relay").mkdir(parents=True, exist_ok=True)
            (proyecto / ".agent-relay" / "proyecto.toml").write_text(_config("propio"))
            (proyecto / "inbox").mkdir()
            with mock.patch.object(tempfile, "gettempdir", return_value=str(raiz_temp)):
                self.assertEqual(roles._raiz(str(proyecto)), str(proyecto))
                self.assertEqual(roles._raiz(str(proyecto / "inbox")), str(proyecto))
                self.assertEqual(roles.po(str(proyecto)), "propio")
                self.assertEqual(roles.po(str(proyecto / "inbox")), "propio")

    def test_base_dentro_de_repo_nunca_devuelve_fuera(self):
        with tempfile.TemporaryDirectory() as neutral_tmp, \
                tempfile.TemporaryDirectory() as tmp:
            neutral, base_tmp = Path(neutral_tmp), Path(tmp)
            repo = base_tmp / "repo"
            (repo / ".git").mkdir(parents=True)  # doble de la raíz git
            dentro = repo / "scripts" / "tests"
            dentro.mkdir(parents=True)
            config_local(base_tmp).write_text(_config("intruso"))
            with mock.patch.object(tempfile, "gettempdir", return_value=str(neutral)):
                sin_config = roles._raiz(str(dentro))
                self.assertEqual(sin_config, str(dentro))
                (repo / ".agent-relay").mkdir(exist_ok=True)
                (repo / ".agent-relay" / "proyecto.toml").write_text(_config("del-repo"))
                con_config = roles._raiz(str(dentro))
                inyectado = roles._raiz(str(dentro), tope=str(repo))
                self.assertEqual(con_config, str(repo))
                self.assertEqual(inyectado, str(repo))
            for obtenido in (sin_config, con_config, inyectado):
                self.assertEqual(os.path.commonpath((str(repo), obtenido)), str(repo))


class CandadoTest(unittest.TestCase):
    def test_candado_con_el_temp_real_limpio(self):
        # Con el TMPDIR real limpio pasa. Plantado un árbol del proyecto en su
        # raíz, este es el único test que falla, con el mensaje del intruso.
        self.assertIsNone(roles.candado_tmpdir())

    def test_candado_nombra_el_directorio_intruso(self):
        with tempfile.TemporaryDirectory() as falso_temp:
            intruso = Path(falso_temp) / "intruso"
            (intruso / "scripts").mkdir(parents=True)
            config_local(intruso).write_text(_config("intruso"))
            hijo = intruso / "hijo"
            hijo.mkdir()
            patron = re.escape(str(intruso))
            with mock.patch.object(tempfile, "gettempdir", return_value=str(intruso)):
                with self.assertRaisesRegex(ValueError, patron):
                    roles.candado_tmpdir()
            # Un padre del directorio temporal también cuenta.
            with mock.patch.object(tempfile, "gettempdir", return_value=str(hijo)):
                with self.assertRaisesRegex(ValueError, patron):
                    roles.candado_tmpdir()


if __name__ == "__main__":
    unittest.main()
