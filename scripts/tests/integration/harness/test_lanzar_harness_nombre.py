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
import sys
import tempfile
import unittest
from unittest import mock

from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, "..", ".."))
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import worktree_fixture  # noqa: E402

ADAPTERS = os.path.normpath(os.path.join(HERE, "..", "..", "..", "..", "adapters"))
RUTA = "adapters/opencode/harness.py"
SIN_ADAPTER = "desconocido-x"
INVALIDOS = ("", RUTA, SIN_ADAPTER)


@salta_en_rapido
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


if __name__ == "__main__":
    unittest.main()
