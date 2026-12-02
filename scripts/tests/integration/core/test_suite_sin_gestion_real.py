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
REPO = HERE.parent.parent.parent.parent  # raíz del checkout bajo prueba

# r3: el descubrimiento por ruta mete `scripts/tests/integration/core` en
# sys.path y deja los paquetes de tests `core`/`dist` en sys.modules, tapando
# los de produccion que `install` reexporta; ademas `scripts/tests` no esta en
# el path. La cabecera ya no toca sys.path ni sys.modules a nivel de modulo:
# un helper quita SOLO las entradas de paquetes de tests y carga
# `worktree_fixture` por ruta (su cabecera pone `scripts/tests` y `scripts`
# en el path, igual que bajo `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist"):
        _mod = sys.modules.get(_nombre)
        _archivo = getattr(_mod, "__file__", "") or ""
        if "/tests/integration/" in _archivo.replace(os.sep, "/"):
            sys.modules.pop(_nombre, None)
    for _ruta in list(sys.path):
        _norm = _ruta.replace(os.sep, "/")
        if "/tests/integration" in _norm or "/tests/unit" in _norm:
            sys.path.remove(_ruta)
    if "worktree_fixture" in sys.modules:
        return
    _raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    _spec = importlib.util.spec_from_file_location(
        "worktree_fixture", os.path.join(_raiz, "worktree_fixture.py"))
    _modulo = importlib.util.module_from_spec(_spec)
    sys.modules["worktree_fixture"] = _modulo
    _spec.loader.exec_module(_modulo)


_preparar_imports()

from integracion import salta_en_rapido
from worktree_fixture import lento

# Ejecuta el chokepoint también con discovery por -p de este módulo (sin
# test_00_aisla_candado.py, `scripts/tests/__init__.py` no se importaría).
import tests  # noqa: E402,F401
import core.config as gestion  # noqa: E402
import core.roles as roles  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


@salta_en_rapido
@lento('subprocesos python3 -c reales con la gestión aislada del chokepoint')
class SuiteSinGestionRealTest(unittest.TestCase):
    def _corre(self, codigo, entorno):
        """Subproceso del fixture, nunca en el cuerpo del test (T1)."""
        return subprocess.run([sys.executable, "-c", codigo], env=entorno,
                              capture_output=True, text=True, check=True)

    def test_gestion_de_la_suite_es_temporal_vacia_y_distinta_de_la_real(self):
        repo = str(HERE.parent.parent.parent.parent)  # raíz del checkout bajo prueba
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
            (conf / "proyecto.toml").write_text('[roles.po]\nbuzon = "claude"\n')
            with mock.patch.dict(os.environ, {"SCRUM_GESTION": propio}):
                self.assertEqual(roles.po(), "claude")

    def test_config_en_gestion_simulada_no_gana_dentro_de_la_suite(self):
        """Regresión: env ajeno con config no vence al chokepoint del paquete."""
        with tempfile.TemporaryDirectory() as simulada:
            conf = Path(simulada) / ".agent-relay"
            conf.mkdir()
            (conf / "proyecto.toml").write_text('[roles.po]\nbuzon = "otro"\n')

            entorno = os.environ.copy()
            entorno["SCRUM_GESTION"] = simulada
            entorno["GESTION"] = simulada
            codigo = (
                "import sys; "
                "sys.path.insert(0, %r); sys.path.insert(0, %r); "
                "import tests, roles; print(roles.po())"
                % (str(HERE.parent.parent.parent), str(HERE.parent.parent))
            )
            corrida = self._corre(codigo, entorno)
            self.assertEqual(corrida.stdout.splitlines()[0], "PO", corrida.stderr)

    def test_chokepoint_fija_aislamiento_para_los_subprocesos(self):
        """Las variables que lee `raiz_gestion` en los hijos salen del chokepoint."""
        self.assertEqual(os.environ.get(gestion.TEST_REPO_ENV), os.path.realpath(str(REPO)))
        aislada = os.environ.get(gestion.TEST_GESTION_ENV, "")
        self.assertTrue(os.path.basename(aislada).startswith("gestion-tests-"), aislada)

    def test_subproceso_sin_importar_tests_ve_la_gestion_aislada(self):
        """Un hijo que NO importa `tests` (como los `python3 scripts/*.py` del
        guard) hereda el aislamiento del repo bajo prueba. Sin el fix, el hijo
        resolvería la gestión real declarada en el .scrum.toml del checkout."""
        entorno = os.environ.copy()
        entorno.pop("SCRUM_GESTION", None)
        entorno.pop("GESTION", None)
        codigo = (
            "import sys; sys.path.insert(0, %r); "
            "from core import config as gestion; print(gestion.raiz_gestion(%r))"
            % (str(HERE.parent.parent.parent), str(REPO))
        )
        corrida = self._corre(codigo, entorno)
        usada = corrida.stdout.strip()
        self.assertEqual(os.path.realpath(usada),
                         os.path.realpath(os.environ[gestion.TEST_GESTION_ENV]),
                         corrida.stderr)
        self.assertTrue(os.path.basename(usada).startswith("gestion-tests-"), usada)

    def test_config_de_gestion_real_simulada_no_gana_en_subproceso(self):
        """Rojo sin el fix: un repo bajo prueba declara una gestión con
        `[roles.po] buzon = "claude"`; el hijo debe ver la gestión aislada,
        no la declarada. Aísla el mecanismo sin tocar la gestión instalada."""
        with tempfile.TemporaryDirectory() as base:
            repo = Path(base) / "repo"
            repo.mkdir()
            declarada = Path(base) / "gestion-real"
            conf = declarada / ".agent-relay"
            conf.mkdir(parents=True)
            (conf / "proyecto.toml").write_text('[roles.po]\nbuzon = "claude"\n')
            config_local(repo).write_text(f'gestion = "{declarada}"\n')
            aislada = Path(base) / "aislada"
            aislada.mkdir()

            entorno = os.environ.copy()
            entorno.pop("SCRUM_GESTION", None)
            entorno.pop("GESTION", None)
            entorno[gestion.TEST_REPO_ENV] = str(repo)
            entorno[gestion.TEST_GESTION_ENV] = str(aislada)
            codigo = (
                "import sys; sys.path.insert(0, %r); "
                "from core import config as gestion; print(gestion.raiz_gestion(%r))"
                % (str(HERE.parent.parent.parent), str(repo))
            )
            corrida = self._corre(codigo, entorno)
            self.assertEqual(os.path.realpath(corrida.stdout.strip()),
                             os.path.realpath(str(aislada)), corrida.stderr)


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )


if __name__ == "__main__":
    unittest.main()
