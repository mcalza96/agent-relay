"""TMPDIR-AISLADO (M-1899): la suite no lee config del proyecto fuera de él.

Cuatro criterios: el bootstrap común fija el temp, `_raiz` no sale de la raíz
git (ni del proyecto temporal), un intruso en el temp no gana a la config propia
y el candado nombra el directorio intruso. `CANDADO_GLOBAL = True`: el gate
incremental corre siempre este módulo, así que el candado se ejecuta en cada
gate, no solo en la suite completa. Todo en proceso, con dobles: sin git real.
"""
import ast
import os
from pathlib import Path
import re
import sys
import tempfile
import unittest
from unittest import mock

CANDADO_GLOBAL = True

RAIZ = Path(__file__).resolve().parents[2]
SCRIPTS = RAIZ / "scripts"
for _ruta in (str(SCRIPTS), str(RAIZ / "adapters" / "gate")):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)

import python_parallel as nucleo  # noqa: E402
import python_unittest as adaptador  # noqa: E402
import roles  # noqa: E402
import tmpdir as tmpdir_adapter  # noqa: E402


def _config(buzon):
    return f'[roles.po]\nbuzon = "{buzon}"\n'


class BootstrapTest(unittest.TestCase):
    def test_fija_un_directorio_propio_y_vacio(self):
        anterior = tempfile.tempdir
        with mock.patch.dict(os.environ):
            os.environ.pop(tmpdir_adapter._MARCA, None)
            try:
                propio = tmpdir_adapter.fijar_tmpdir_propio()
                self.assertTrue(os.path.isdir(propio))
                self.assertEqual(os.listdir(propio), [])
                self.assertEqual(tempfile.gettempdir(), propio)
                self.assertEqual(os.environ["TMPDIR"], propio)
                self.assertEqual(os.environ[tmpdir_adapter._MARCA], propio)
                # Los hijos lo heredan: no se anida uno nuevo por worker.
                self.assertEqual(tmpdir_adapter.fijar_tmpdir_propio(), propio)
            finally:
                tempfile.tempdir = anterior

    def test_los_dos_adapters_llaman_a_la_misma_funcion(self):
        for fuente in (adaptador, nucleo):
            arbol = ast.parse(Path(fuente.__file__).read_text(encoding="utf-8"))
            llamadas = [n for n in ast.walk(arbol) if isinstance(n, ast.Call)
                        and ((isinstance(n.func, ast.Attribute)
                              and n.func.attr == "fijar_tmpdir_propio")
                             or (isinstance(n.func, ast.Name)
                                 and n.func.id == "fijar_tmpdir_propio"))]
            self.assertTrue(llamadas,
                            f"{fuente.__name__} no llama a fijar_tmpdir_propio()")
        definiciones = [n for n in ast.walk(ast.parse(
            Path(tmpdir_adapter.__file__).read_text(encoding="utf-8")))
            if isinstance(n, ast.FunctionDef)
            and n.name.endswith("fijar_tmpdir_propio")]
        self.assertEqual(len(definiciones), 1, "una sola función común")


class ResolucionTest(unittest.TestCase):
    def test_intruso_en_el_temp_no_gana_a_la_config_propia(self):
        with tempfile.TemporaryDirectory() as falso_temp:
            raiz_temp = Path(falso_temp)
            # Árbol falso del proyecto en la raíz del temp, sin git real.
            (raiz_temp / "scripts").mkdir()
            (raiz_temp / "scripts" / "roles.py").write_text("")
            (raiz_temp / ".scrum.toml").write_text(_config("intruso"))
            proyecto = raiz_temp / "proyecto"
            (proyecto / ".agent-relay").mkdir(parents=True)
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
            (base_tmp / ".scrum.toml").write_text(_config("intruso"))
            with mock.patch.object(tempfile, "gettempdir", return_value=str(neutral)):
                sin_config = roles._raiz(str(dentro))
                self.assertEqual(sin_config, str(dentro))
                (repo / ".agent-relay").mkdir()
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
            (intruso / ".scrum.toml").write_text(_config("intruso"))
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
