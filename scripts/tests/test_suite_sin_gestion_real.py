"""SUITE-SIN-GESTION-REAL: la suite nunca lee la config de la gestión real.

Candados del ticket:

- El chokepoint está en `scripts/tests/__init__.py`: al importar el paquete
  `tests`, `gestion.raiz_gestion` del checkout bajo prueba devuelve siempre
  un directorio temporal vacío, sin importar SCRUM_GESTION, `.scrum.toml` ni
  la metadata del worktree. Los repos temporales de cada test no se tocan.
- Regresión: un proceso que trae SCRUM_GESTION apuntando a una gestión
  simulada con `[roles.po] buzon = "otro"` obtiene el valor por defecto
  porque importa el paquete `tests` antes de `roles.po()`.
- Un test que necesita config la escribe en su propio temporal y la apunta
  con patch.dict: ese sigue leyendo su config, no la de la máquina.

Sin sesión ni red: el subproceso es `python3 -c` con dobles de filesystem.
"""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))

from integracion import salta_en_rapido  # noqa: E402

# Ejecuta el chokepoint también con discovery por -p de este módulo (sin
# test_00_aisla_candado.py, `scripts/tests/__init__.py` no se importaría).
import tests  # noqa: E402,F401
import gestion  # noqa: E402
import roles  # noqa: E402


@salta_en_rapido
class SuiteSinGestionRealTest(unittest.TestCase):
    def test_gestion_de_la_suite_es_temporal_vacia_y_distinta_de_la_real(self):
        repo = str(HERE.parent.parent)  # raíz del checkout bajo prueba
        usada = gestion.raiz_gestion(repo)
        self.assertTrue(os.path.isdir(usada), usada)
        self.assertEqual(os.listdir(usada), [], usada)
        self.assertTrue(os.path.basename(usada).startswith("gestion-tests-"), usada)

        # Sin env, el repo resolvería lo que declara (.scrum.toml o metadata
        # del worktree), que no puede ser la gestión que usa la suite.
        mitad = {k: v for k, v in os.environ.items()
                 if k not in ("SCRUM_GESTION", "GESTION")}
        with mock.patch.dict(os.environ, mitad, clear=True):
            declarada = gestion.declarada(repo)
            real = os.path.normpath(os.path.join(repo, declarada or "."))
        self.assertNotEqual(os.path.realpath(usada), os.path.realpath(real))

        # Sin config en la gestión temporal rige el buzón histórico.
        self.assertEqual(roles.po(), "PO")

    def test_config_en_temporal_propia_si_se_lee(self):
        """Los tests que necesitan config la escriben en su temporal (1:1)."""
        with tempfile.TemporaryDirectory() as propio:
            conf = Path(propio) / ".agent-relay"
            conf.mkdir()
            (conf / "config.toml").write_text('[roles.po]\nbuzon = "claude"\n')
            with mock.patch.dict(os.environ, {"SCRUM_GESTION": propio}):
                self.assertEqual(roles.po(), "claude")

    def test_config_en_gestion_simulada_no_gana_dentro_de_la_suite(self):
        """Regresión: env ajeno con config no vence al chokepoint del paquete."""
        with tempfile.TemporaryDirectory() as simulada:
            conf = Path(simulada) / ".agent-relay"
            conf.mkdir()
            (conf / "config.toml").write_text('[roles.po]\nbuzon = "otro"\n')

            entorno = os.environ.copy()
            entorno["SCRUM_GESTION"] = simulada
            entorno["GESTION"] = simulada
            codigo = (
                "import sys; "
                "sys.path.insert(0, %r); sys.path.insert(0, %r); "
                "import tests, roles; print(roles.po())"
                % (str(HERE.parent), str(HERE))
            )
            corrida = subprocess.run([sys.executable, "-c", codigo], env=entorno,
                                     capture_output=True, text=True, check=True)
            self.assertEqual(corrida.stdout.splitlines()[0], "PO", corrida.stderr)


if __name__ == "__main__":
    unittest.main()
