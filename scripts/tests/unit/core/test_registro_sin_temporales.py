#!/usr/bin/env python3
"""REGISTRO-SIN-TEMPORALES: el registro real no acepta carpetas de tests.

`relay init` sobre un repo temporal (test_relay, test_dist_modo) registraba el
proyecto en `~/.agent-relay/proyectos.toml` cuando se corrian esos archivos
sueltos: discovery no importa `tests/__init__.py`, asi que HOME/AGENT_RELAY_DIR
no quedaban aislados. El candado es el byte a byte del registro real y que
`gestiones()` no devuelva rutas inexistentes.

Unitario: HOME apunta a un temporal propio; nunca se escribe en el registro
del dueño. Sin procesos reales (instalar_para recibe dobles).
"""
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../.."))
import proyectos  # noqa: E402

REGISTRO_INICIAL = (
    "# generado por relay init / fondo único\n"
    '[[proyecto]]\nrepo = "/opt/app"\ngestion = "/opt/gestion"\n')


class RegistroSinTemporalesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        # "Casa real" falsa: el registro que el test vigila byte a byte.
        casa = os.path.join(self.tmp.name, "home")
        self.dir_registro = os.path.join(casa, ".agent-relay")
        os.makedirs(self.dir_registro)
        self.registro = os.path.join(self.dir_registro, "proyectos.toml")
        with open(self.registro, "w", encoding="utf-8") as f:
            f.write(REGISTRO_INICIAL)
        self.inicial = self._bytes()
        entorno = mock.patch.dict(
            os.environ, {"HOME": casa, proyectos.DIR_ENV: ""})
        entorno.start()
        self.addCleanup(entorno.stop)

        self.repo_temp = os.path.realpath(os.path.join(self.tmp.name, "repo-test"))
        self.ges_temp = os.path.realpath(os.path.join(self.tmp.name, "ges-test"))
        os.makedirs(self.repo_temp)
        os.makedirs(self.ges_temp)

    def _bytes(self):
        with open(self.registro, "rb") as f:
            return f.read()

    def test_registrar_carpeta_de_tests_no_toca_el_registro_real(self):
        self.assertEqual(proyectos.registrar(self.repo_temp, self.ges_temp),
                         self.repo_temp)
        self.assertEqual(self._bytes(), self.inicial)
        self.assertNotIn(self.repo_temp, proyectos.leer())

    def test_instalar_para_de_relay_init_no_toca_el_registro_real(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        os.makedirs(agentes)
        proyectos.instalar_para(self.repo_temp, agentes=agentes,
                                ejecuta=lambda argv: None)
        self.assertEqual(self._bytes(), self.inicial)
        self.assertNotIn(self.repo_temp, proyectos.leer())

    def test_proyecto_no_temporal_si_entra_en_el_registro_real(self):
        repo = "/opt/proyecto-del-dueno"
        proyectos.registrar(repo, "/opt/gestion-del-dueno")
        self.assertIn(repo, proyectos.leer())
        self.assertNotEqual(self._bytes(), self.inicial)

    def test_casa_explicita_acepta_carpetas_temporales(self):
        casa = os.path.join(self.tmp.name, "casa-aislada")
        proyectos.registrar(self.repo_temp, self.ges_temp, casa=casa)
        self.assertIn(self.repo_temp, proyectos.leer(casa))
        self.assertEqual(self._bytes(), self.inicial)

    def test_gestiones_no_devuelve_rutas_inexistentes(self):
        casa = os.path.join(self.tmp.name, "casa-gestiones")
        os.makedirs(casa)
        viva = os.path.realpath(os.path.join(self.tmp.name, "ges-viva"))
        os.makedirs(viva)
        ida = os.path.realpath(os.path.join(self.tmp.name, "ges-ida"))
        with open(os.path.join(casa, "proyectos.toml"), "w",
                  encoding="utf-8") as f:
            f.write('[[proyecto]]\nrepo = "/r1"\ngestion = "%s"\n' % viva)
            f.write('[[proyecto]]\nrepo = "/r2"\ngestion = "%s"\n' % ida)
            f.write('[[proyecto]]\nrepo = "/r3"\ngestion = "%s"\n' % viva)
            f.write('[[proyecto]]\nrepo = "/r4"\ngestion = ""\n')
        self.assertEqual(proyectos.gestiones(casa), [viva])

    def test_gestiones_del_registro_real_salta_temporales_vivos(self):
        gestion = os.path.realpath(os.path.join(HERE, "../../.."))
        with open(self.registro, "w", encoding="utf-8") as f:
            f.write('[[proyecto]]\nrepo = "/opt/app"\ngestion = "%s"\n' % gestion)
            f.write('[[proyecto]]\nrepo = "%s"\ngestion = "%s"\n'
                    % (self.repo_temp, self.ges_temp))
        self.assertTrue(os.path.isdir(self.ges_temp))
        self.assertEqual(proyectos.gestiones(), [gestion])


if __name__ == "__main__":
    unittest.main()
