#!/usr/bin/env python3
"""TESTS-SIN-HOME-REAL: bajo suite el registro nunca es el `~/.agent-relay` real.

Seis candados, sin `import tests`: `discover -s scripts/tests` no importa el
`__init__` del directorio inicial y estos deben correr igual que en el gate.
El HOME del usuario se parchea solo para LEER la ruta; los archivos reales se
comparan por mtime y sha, nunca se escriben desde el test.
"""
import hashlib
import io
import os
import pwd
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import sweep.sweep as barrido  # noqa: E402
import core.config as gestion  # noqa: E402
import core.projects as proyectos  # noqa: E402
import core.thresholds as umbrales  # noqa: E402


def _real_registro() -> str:
    """Registro del usuario real: pwd, no el HOME que la suite parchea."""
    return os.path.join(pwd.getpwuid(os.getuid()).pw_dir, ".agent-relay")


REAL = _real_registro()


def _firma(ruta: str):
    """(mtime_ns, sha256) de un archivo real, o None si no existe."""
    if not os.path.exists(ruta):
        return None
    with open(ruta, "rb") as f:
        datos = f.read()
    return os.stat(ruta).st_mtime_ns, hashlib.sha256(datos).hexdigest()


class _HomeReal(unittest.TestCase):
    """HOME apunta al usuario real solo para leer; sin AGENT_RELAY_DIR."""

    def setUp(self):
        entorno = mock.patch.dict(os.environ, {"HOME": os.path.dirname(REAL),
                                               proyectos.DIR_ENV: ""})
        entorno.start()
        self.addCleanup(entorno.stop)


class BaseSinHomeRealTest(_HomeReal):
    def test_sin_override_devuelve_un_temporal_no_el_registro_real(self):
        base = proyectos.base()
        self.assertNotEqual(os.path.realpath(base), os.path.realpath(REAL))
        temporal = os.path.realpath(tempfile.gettempdir())
        self.assertEqual(os.path.commonpath([os.path.realpath(base), temporal]),
                         temporal)

    def test_casa_real_y_variable_real_fallan_cerrado(self):
        with self.assertRaises(RuntimeError):
            proyectos.base(REAL)
        with mock.patch.dict(os.environ, {proyectos.DIR_ENV: REAL}):
            with self.assertRaises(RuntimeError):
                proyectos.base()

    def test_escrituras_del_fondo_no_tocan_el_registro_real(self):
        estado_real = os.path.join(REAL, proyectos.ESTADO)
        registro_real = os.path.join(REAL, proyectos.REGISTRO)
        antes = (_firma(estado_real), _firma(registro_real))
        casa = proyectos.base()  # temporal del proceso bajo suite
        with tempfile.TemporaryDirectory() as repo:
            barrido.marcar_barrido("/repo")
            proyectos.registrar(repo)
            self.assertIn("/repo", proyectos._leer_estado(casa)["proyectos"])
            self.assertIn(os.path.realpath(repo), proyectos.leer(casa))
        self.assertEqual((_firma(estado_real), _firma(registro_real)), antes)

    def test_ruta_config_usa_el_mismo_resolvedor(self):
        self.assertEqual(umbrales.ruta_config(),
                         os.path.join(proyectos.base(), "config.toml"))
        self.assertNotEqual(umbrales.ruta_config(),
                            os.path.join(REAL, "config.toml"))
        casa = os.path.join(tempfile.gettempdir(), "casa-config-de-prueba")
        with mock.patch.dict(os.environ, {proyectos.DIR_ENV: casa}):
            self.assertEqual(umbrales.ruta_config(),
                             os.path.join(proyectos.base(), "config.toml"))


class HomeTemporalRespetadoTest(unittest.TestCase):
    def test_home_parcheado_sigue_siendo_el_registro_simulado(self):
        with tempfile.TemporaryDirectory() as home:
            with mock.patch.dict(os.environ, {"HOME": home,
                                              proyectos.DIR_ENV: ""}):
                self.assertEqual(proyectos.base(),
                                 os.path.join(home, ".agent-relay"))


class SinTemporalesTest(unittest.TestCase):
    def test_las_clases_con_tmp_no_dejan_directorios(self):
        from integration.cli import test_buzon_huerfano
        from unit.gate import test_candados_en_entrega
        from unit.core import test_focus
        from unit.worktree import test_idle_puerto

        clases = (test_candados_en_entrega.CandadosEnEntregaTest,
                  test_focus.ClaimTest,
                  test_buzon_huerfano.BuzonHuerfanoTest,
                  test_buzon_huerfano.GestionEnRepoHermanoTest,
                  test_idle_puerto.IdlePuertoTest,
                  test_idle_puerto.IdleAdaptersRealesTest)
        proyectos.base()  # el temporal del proceso se crea fuera del vigilado
        vigilado = tempfile.mkdtemp(prefix="sin-temporales-")
        self.addCleanup(shutil.rmtree, vigilado, True)
        with mock.patch.object(tempfile, "tempdir", vigilado):
            for clase in clases:
                resultado = unittest.TextTestRunner(stream=io.StringIO()).run(
                    unittest.TestLoader().loadTestsFromTestCase(clase))
                self.assertTrue(resultado.wasSuccessful(),
                                (clase.__name__, resultado.failures, resultado.errors))
        self.assertEqual(os.listdir(vigilado), [])


if __name__ == "__main__":
    unittest.main()
