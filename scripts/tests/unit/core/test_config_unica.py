"""ESTRUCTURA-CONFIG-UNICA tramo 1: migrador y compatibilidad con `.scrum.toml`.

- Migrar un proyecto con `.scrum.toml` deja la misma `gestion` y el mismo
  `gate`, con respaldo del original y sin pisar valores ya declarados.
- Un proyecto sin migrar se sigue leyendo y avisa por stderr con la ruta a
  `relay config migrar`.
"""
import contextlib
import io
import os
import tempfile
import unittest

import cli.relay as relay  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402

LEGACY = (
    'gestion = "/tmp/gestion-falsa"\n'
    'gate = "python3 -m unittest discover -s tests"\n'
    'junit = "reports/junit.xml"\n'
    'ui = false\n'
    'rojo = "python3 -m unittest rojo {tests}"\n'
    'tests_glob = "scripts/tests/test_*.py"\n'
    'compartidos = ["scripts/tests/__init__.py"]\n'
)


class MigrarConfigTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.raiz = tmp.name
        self.vieja = os.path.join(self.raiz, ".scrum.toml")
        with open(self.vieja, "w", encoding="utf-8") as f:
            f.write(LEGACY)
        self.local = os.path.join(self.raiz, ".agent-relay", "local.toml")
        self.proyecto = os.path.join(self.raiz, ".agent-relay", "proyecto.toml")

    def _migrar(self):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = relay.migrar_config(self.raiz)
        self.assertEqual(rc, 0)
        return salida.getvalue()

    def test_migrar_deja_misma_gestion_y_gate_con_respaldo(self):
        self._migrar()
        # La vieja se retira y queda respaldo con el contenido original.
        self.assertFalse(os.path.exists(self.vieja))
        with open(self.vieja + ".bak", encoding="utf-8") as f:
            self.assertEqual(f.read(), LEGACY)
        # Instalación a local.toml, proyecto a proyecto.toml, nada cruzado.
        with open(self.local, encoding="utf-8") as f:
            local = f.read()
        self.assertIn('gestion = "/tmp/gestion-falsa"', local)
        self.assertNotIn("gate", local)
        with open(self.proyecto, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("gate =", texto)
        self.assertNotIn("gestion", texto)
        self.assertNotIn("[project]", texto)
        # Y el lector ve lo mismo que veía antes de migrar.
        datos = contrato.leer(self.raiz)
        self.assertEqual(datos["gestion"], "/tmp/gestion-falsa")
        self.assertEqual(datos["gate"], "python3 -m unittest discover -s tests")
        self.assertEqual(datos["ui"], False)

    def test_migrar_aplana_tabla_project_sin_duplicarla(self):
        with open(self.vieja, "w", encoding="utf-8") as f:
            f.write('gestion = "g"\n[project]\ngate = "x"\n')
        self._migrar()
        with open(self.proyecto, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn('gate = "x"', texto)
        self.assertNotIn("[project]", texto)
        self.assertEqual(contrato.leer(self.raiz)["gate"], "x")

    def test_migrar_no_pisa_valores_declarados(self):
        os.makedirs(os.path.join(self.raiz, ".agent-relay"), exist_ok=True)
        with open(self.proyecto, "w", encoding="utf-8") as f:
            f.write('gate = "comando del proyecto"\n')
        with open(self.local, "w", encoding="utf-8") as f:
            f.write('gestion = "gestion del equipo"\n')
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self._migrar()
        self.assertIn("no se pisa", err.getvalue())
        # Lo declarado gana; lo que faltaba se agrega.
        datos = contrato.leer(self.raiz)
        self.assertEqual(datos["gate"], "comando del proyecto")
        self.assertEqual(datos["gestion"], "gestion del equipo")
        self.assertEqual(datos["ui"], False)
        # El respaldo guarda lo que traía la config vieja.
        with open(self.vieja + ".bak", encoding="utf-8") as f:
            self.assertEqual(f.read(), LEGACY)

    def test_sin_legacy_no_hace_nada(self):
        os.remove(self.vieja)
        self.assertEqual(relay.migrar_config(self.raiz), 0)
        self.assertFalse(os.path.exists(os.path.join(self.raiz, ".agent-relay")))


class CompatLegacyTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.raiz = tmp.name

    def _legacy(self, texto=LEGACY):
        with open(os.path.join(self.raiz, ".scrum.toml"), "w", encoding="utf-8") as f:
            f.write(texto)

    def test_sin_migrar_se_lee_y_avisa(self):
        self._legacy()
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            datos = contrato.leer(self.raiz)
        self.assertEqual(datos["gestion"], "/tmp/gestion-falsa")
        self.assertEqual(datos["gate"], "python3 -m unittest discover -s tests")
        self.assertIn("migra con relay config migrar", err.getvalue())

    def test_proyecto_manda_y_legacy_rellena_en_silencio(self):
        self._legacy()
        os.makedirs(os.path.join(self.raiz, ".agent-relay"), exist_ok=True)
        with open(os.path.join(self.raiz, ".agent-relay", "proyecto.toml"),
                  "w", encoding="utf-8") as f:
            f.write('gate = "comando nuevo"\n')
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            datos = contrato.leer(self.raiz)
        self.assertEqual(datos["gate"], "comando nuevo")
        # El legacy sin migrar sigue rellenando lo que el proyecto no declara,
        # pero sin avisar: el proyecto ya empezó la migración.
        self.assertEqual(datos["gestion"], "/tmp/gestion-falsa")
        self.assertEqual(err.getvalue(), "")


if __name__ == "__main__":
    unittest.main()
