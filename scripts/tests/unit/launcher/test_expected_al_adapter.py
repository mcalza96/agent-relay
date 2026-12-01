"""PATRULLA-SIN-EXPECTED: el pedido del lanzador lleva `expected` al adapter.

Dobles: ni CLI, ni base de sesiones, ni worktree. Se captura el dict que
`_launch_entry` entrega a `harness.lanzar` y se comprueba contra el adapter real
que la ruta de salida es la que levanta el perfil `solo_lectura`.
"""
import contextlib
import importlib.util
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import launcher.launch as lanzar  # núcleo del lanzador: tests/__init__.py lo fija antes del adapter
from launcher.launch import _launch_entry

_ADAPTER = Path(lanzar.__file__).resolve().parents[2] / "adapters" / "opencode" / "launcher/launch.py"


class PedidoAlAdapterTest(unittest.TestCase):
    def _pedido_que_llega_al_adapter(self, perfil=None, expected=None):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        root = Path(temporal.name)
        capturados = []
        doble = mock.Mock()
        doble.lanzar.side_effect = capturados.append
        entrada = {
            "_prompt_text": "TO: dev T-1\nhola\n",
            "_path": str(root / "T-1.claim"),
            "id": "ped-T-1", "ticket": "T-1", "pm": "PM-test", "title": "dev T-1",
            "project": str(root), "gestion": str(root), "directory": str(root),
            "branch": "dev/T-1", "base": "a04fcb0",
            "harness": "opencode", "perfil": perfil, "expected": expected,
        }
        parches = (
            mock.patch.object(lanzar, "_puerto", return_value=doble),
            mock.patch.object(lanzar, "_ensure_close_block", return_value="prompt"),
            mock.patch.object(lanzar, "abrir_pr", mock.Mock(reusar_rama=mock.Mock())),
            mock.patch.object(lanzar.entrega, "prepare", return_value={}),
            mock.patch.object(lanzar.inbox, "write_request", return_value=None),
            mock.patch.object(lanzar.inbox, "launch_lock", return_value=contextlib.nullcontext()),
            mock.patch.object(lanzar.nucleo, "lane", return_value=""),
            mock.patch.object(lanzar, "_dev_config", return_value=("opencode", None)),
            mock.patch.object(lanzar.gestion, "modelo", return_value=None),
            mock.patch.object(lanzar.puerto, "entorno_sin_sesiones", return_value={}),
            mock.patch.object(lanzar.drenador_dev, "Vigia", return_value=mock.Mock()),
        )
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            _launch_entry(str(root), entrada, None, None)
        self.assertEqual(len(capturados), 1)
        return capturados[0]

    def test_el_pedido_de_solo_lectura_lleva_perfil_y_expected(self):
        ruta = os.path.join(tempfile.gettempdir(), "patrulla-reporte.md")
        pedido = self._pedido_que_llega_al_adapter(lanzar.puerto.SOLO_LECTURA, ruta)

        self.assertEqual(pedido["perfil"], lanzar.puerto.SOLO_LECTURA)
        self.assertEqual(pedido["expected"], ruta)

    def test_un_lanzamiento_normal_no_inventa_expected(self):
        pedido = self._pedido_que_llega_al_adapter()

        self.assertIsNone(pedido.get("perfil"))
        self.assertIsNone(pedido.get("expected"))


class AdapterSoloLecturaTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        especificacion = importlib.util.spec_from_file_location("adapter_expected", str(_ADAPTER))
        cls.adapter = importlib.util.module_from_spec(especificacion)
        especificacion.loader.exec_module(cls.adapter)

    def _lanzar(self, pedido):
        doble = mock.Mock(capacidades={self.adapter.puerto.LANZAR}, verificar_perfil=mock.Mock())
        with mock.patch.object(self.adapter.puerto, "lanzar_proceso") as proceso:
            self.adapter.lanzar(doble, pedido, None, None)
        return proceso.call_args.args

    def test_sin_expected_el_adapter_sigue_rechazando(self):
        doble = mock.Mock(capacidades={self.adapter.puerto.LANZAR}, verificar_perfil=mock.Mock())
        pedido = {"perfil": self.adapter.puerto.SOLO_LECTURA, "titulo": "patrulla"}
        with mock.patch.object(self.adapter.puerto, "lanzar_proceso") as proceso:
            with self.assertRaisesRegex(ValueError,
                                        "perfil solo_lectura requiere la ruta expected de salida"):
                self.adapter.lanzar(doble, pedido, None, None)
        proceso.assert_not_called()

    def test_con_expected_el_adapter_usa_el_agente_de_solo_lectura(self):
        ruta = os.path.join(tempfile.gettempdir(), "patrulla-reporte.md")
        pedido = {"perfil": self.adapter.puerto.SOLO_LECTURA, "expected": ruta,
                  "titulo": "patrulla"}
        _pedido, cmd, _leer = self._lanzar(pedido)

        self.assertIn("--agent", cmd)
        self.assertIn(self.adapter._AGENTE, cmd)
        self.assertTrue(any(ruta in flag for flag in cmd if flag.startswith("OPENCODE_CONFIG_CONTENT=")))


if __name__ == "__main__":
    unittest.main()
