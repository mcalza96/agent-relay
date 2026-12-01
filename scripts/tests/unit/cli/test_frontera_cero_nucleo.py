"""Candados FRONTERA-CERO-NUCLEO: el núcleo no nombra harness ni arma rutas.

Rojos sin el fix:
(a) el pedido sin `harness` tomaba un `PROPIO` congelado al importar;
(b) `dev_worktree` y `pr_watch` armaban la ruta de la base desde `OPENCODE_DB`;
(c) `dw/registro.py` armaba la ruta del adapter con una regex.
"""
import os
from pathlib import Path
import re
import sys
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parents[2]

import cli.dev_worktree as dev_worktree  # noqa: E402
import harness as puerto  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import core.projects as proyectos  # noqa: E402
from worktree import close as cierre_mod  # noqa: E402
from worktree import state as nucleo_dw  # noqa: E402

NOMBRE_INVENTADO = "harness-imaginario-del-candado"
SHA = "b" * 40
FUENTES = (dev_worktree, pr_watch)


class FronteraCeroNucleoTest(unittest.TestCase):
    def test_a_pedido_sin_harness_usa_la_config_y_falla_cerrado(self):
        with mock.patch.object(lanzar.roles, "harness", return_value=NOMBRE_INVENTADO):
            self.assertEqual(lanzar.propio("/proyecto"), NOMBRE_INVENTADO)
            self.assertEqual(lanzar._dev_config("/proyecto")[0], NOMBRE_INVENTADO)
            puerto_falso = mock.Mock()
            puerto_falso.crear.return_value.estado.return_value = {"estado": "inactiva"}
            with mock.patch.object(puerto, "cargar", return_value=puerto_falso) as cargar:
                nucleo_dw._idle("/buzon", {"session": "ses-1", "project": "/proyecto"})
            cargar.assert_called_once()
            self.assertEqual(cargar.call_args.args[1], NOMBRE_INVENTADO)
        with mock.patch.object(lanzar.roles, "harness", return_value=None):
            with self.assertRaisesRegex(ValueError, "no declarado"):
                lanzar.propio("/proyecto")
        self.assertNotIn(NOMBRE_INVENTADO, Path(lanzar.__file__).read_text(encoding="utf-8"))
        self.assertNotIn('PROPIO = "', Path(lanzar.__file__).read_text(encoding="utf-8"))
        self.assertNotIn("PROPIO =", Path(lanzar.__file__).read_text(encoding="utf-8"))

    def test_b_cierra_sin_la_variable_del_harness_en_el_entorno(self):
        with mock.patch.dict(os.environ):
            os.environ.pop("OPENCODE_DB", None)
            with mock.patch.object(dev_worktree._cierre, "close", return_value={"id": "X"}) as close, \
                 mock.patch.object(dev_worktree._cierre, "descartar", return_value={"id": "X"}) as descartar, \
                 mock.patch.object(dev_worktree._aprobaciones, "aprobar", return_value={}) as aprobar, \
                 mock.patch.object(dev_worktree._registro, "register_pr", return_value={}) as registrar, \
                 mock.patch.object(dev_worktree._aprobaciones, "_mergear_encolado", return_value={}) as mergear, \
                 mock.patch.object(proyectos, "suelto"):
                self.assertEqual(dev_worktree.main(["cerrar", "/buzon", "--pedido", "X",
                                                    "--integrado", SHA]), 0)
                self.assertEqual(dev_worktree.main(["descartar", "/buzon", "--pedido", "X",
                                                    "--motivo", "ya no"]), 0)
                self.assertEqual(dev_worktree.main(["aprobar", "/buzon", "--pr", "1",
                                                    "--sha", SHA]), 0)
                self.assertEqual(dev_worktree.main(["registrar-pr", "/buzon", "--pedido", "X",
                                                    "--pr", "1", "--sha", SHA]), 0)
                self.assertEqual(dev_worktree.main(["mergear", "/buzon", "--pedido", "X"]), 0)
            for llamada in (close, descartar, aprobar, registrar, mergear):
                self.assertTrue(llamada.called)
            self.assertEqual(close.call_args.args[3], "")
            self.assertEqual(descartar.call_args.args[3], "")
            with mock.patch.object(cierre_mod, "close", return_value={}) as cerrar:
                self.assertEqual(pr_watch._cerrar_por_chokepoint(
                    Path("/buzon"), {"id": "X"}, {"number": 1}, SHA)[0], True)
            self.assertEqual(cerrar.call_args.args[3], "")
        for modulo in FUENTES:
            self.assertNotIn("OPENCODE_DB", Path(modulo.__file__).read_text(encoding="utf-8"))

    def test_c_la_pregunta_de_ruta_igual_a_la_regex_de_hoy(self):
        vieja = re.compile(r"adapters/[^/]+/harness\.py")

        def esperado(ruta):
            return ruta == "scripts/harness.py" or bool(vieja.fullmatch(ruta))

        tabla = ("scripts/harness.py", "scripts/launcher/launch.py", "adapters/opencode/harness.py",
                 "adapters/falso/harness.py", "adapters/lib/harness.py",
                 "adapters/opencode/wake.py", "adapters//harness.py",
                 "otro/adapters/opencode/harness.py", "adapters/opencode/harness.py/",
                 "adapters/opencode/sub/harness.py", "", "/adapters/opencode/harness.py")
        for ruta in tabla:
            with self.subTest(ruta=ruta):
                self.assertEqual(nucleo_dw.es_de_adapter(ruta), esperado(ruta))
        self.assertNotIn("adapters/[^/]+/", Path(lanzar.__file__).read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
