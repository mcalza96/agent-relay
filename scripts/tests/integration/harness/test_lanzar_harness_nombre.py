"""LANZAR-HARNESS-NOMBRE: `inbox.py lanzar` rechaza un harness inválido al encolar.

Candados del ticket:
- Rojo sin el fix: `lanzar --harness adapters/opencode/harness.py` escribía
  un `.json`. Con el fix sale con error y no escribe nada.
- `lanzar --harness opencode` y `lanzar` sin `--harness` encolan como hoy.
- Una sola regla: `lanzar` y el despacho rechazan el mismo conjunto
  (`""`, una ruta, un nombre sin adapter) porque `lanzar` delega en
  `harness.cargar`, la misma función del despacho.
"""
import glob
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

# r2: el descubrimiento por ruta mete `scripts/tests/integration` en sys.path y
# deja los paquetes de tests `core`/`dist`/`harness` en sys.modules, tapando los
# de produccion. La cabecera ya no toca sys.path ni sys.modules a nivel de
# modulo: un helper quita SOLO esos dobles y carga `worktree_fixture` por ruta
# (su cabecera pone `scripts/tests` y `scripts` en el path, igual que bajo
# `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist", "harness"):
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

from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(__file__)
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree_fixture  # noqa: E402

ADAPTERS = os.path.normpath(os.path.join(HERE, "..", "..", "..", "..", "adapters"))
RUTA = "adapters/opencode/harness.py"
SIN_ADAPTER = "desconocido-x"
INVALIDOS = ("", RUTA, SIN_ADAPTER)


@salta_en_rapido
@lento('fixture git real: init y worktree de la skill por test')
class LanzarHarnessNombreTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root, exist_ok=True)
        worktree_fixture.registrar_pms(self.root, "PM-calidad")
        self.project = self.tmp.name
        worktree_fixture.init(self.project)

    def tearDown(self):
        worktree_fixture.cleanup(self.project)
        self.tmp.cleanup()

    def _prompt(self, text="TO: dev CAL-99\nhello"):
        p = os.path.join(self.tmp.name, "prompt.md")
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        return p

    def _encolados(self):
        return glob.glob(os.path.join(self.root, ".lanzar", "*.json"))

    def _lanzar(self, **kw):
        return inbox.lanzar(self.root, "PM-calidad", "CAL-99", self._prompt(),
                            project=self.project, **kw)

    def test_ruta_no_escribe_json_y_dice_que_espera(self):
        with self.assertRaises(ValueError) as ctx:
            self._lanzar(harness=RUTA)
        msg = str(ctx.exception)
        self.assertIn("opencode", msg)  # qué espera: el nombre del adapter
        self.assertIn("nada", msg)  # o nada para el del servicio
        self.assertEqual(self._encolados(), [])

    def test_harness_opencode_encola_como_hoy(self):
        qid = self._lanzar(harness="opencode")
        (ruta,) = self._encolados()
        self.assertIn(qid, os.path.basename(ruta))

    def test_sin_harness_encola_como_hoy(self):
        qid = self._lanzar()
        (ruta,) = self._encolados()
        self.assertIn(qid, os.path.basename(ruta))

    def test_una_sola_regla_mismo_rechazo_que_el_despacho(self):
        for valor in INVALIDOS:
            with self.subTest(harness=valor):
                for fn in (lambda v=valor: puerto.cargar(ADAPTERS, v),
                           lambda v=valor: self._lanzar(harness=v)):
                    with self.assertRaises((ValueError, LookupError)):
                        fn()
        self.assertEqual(self._encolados(), [])

    def test_lanzar_delega_en_harness_cargar(self):
        with mock.patch.object(puerto, "cargar",
                               side_effect=ValueError("harness invalido")) as cargar:
            with self.assertRaises(ValueError):
                self._lanzar(harness="opencode")
            cargar.assert_called_once()
        self.assertEqual(self._encolados(), [])


class DeudaTRepetidaTest(unittest.TestCase):
    """Sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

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
