"""Causa 6: `alias` resuelve el destino por el stem del `__file__` del puente.

`spec_from_file_location` permite cargar un puente bajo un nombre sintético
(`_frontera_del_head`), que no está en `core.layout.MODULES`. Antes, `alias`
caía con `KeyError`; ahora usa el stem del archivo que lo llamó.
"""
import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core import bridge

TABLA = {"juguete": ("core", "paths")}
PUENTE = "from core.bridge import alias; alias(__name__)\n"


class BridgeNombreSinteticoTest(unittest.TestCase):
    def test_alias_entrega_el_modulo_nuevo_con_nombre_sintetico(self):
        with tempfile.TemporaryDirectory() as temporal:
            archivo = Path(temporal) / "juguete.py"
            archivo.write_text(PUENTE, encoding="utf-8")
            nombre = "_juguete_del_head"
            spec = importlib.util.spec_from_file_location(nombre, archivo)
            modulo = importlib.util.module_from_spec(spec)
            previos = {n: sys.modules.get(n) for n in (nombre, "juguete")}
            self.addCleanup(self._restaura, previos)
            try:
                with mock.patch.object(bridge, "MODULES", TABLA):
                    spec.loader.exec_module(modulo)
            except (KeyError, ModuleNotFoundError) as exc:
                self.fail(f"base sin resolución por stem del puente: "
                          f"{type(exc).__name__}: {exc}")
            import core.paths as destino
            self.assertIs(sys.modules["juguete"], destino)

    def test_sin_coincidencia_falla_nombrando_el_archivo(self):
        with tempfile.TemporaryDirectory() as temporal:
            archivo = Path(temporal) / "no_en_tabla.py"
            archivo.write_text(PUENTE, encoding="utf-8")
            spec = importlib.util.spec_from_file_location("_sintetico", archivo)
            modulo = importlib.util.module_from_spec(spec)
            try:
                with mock.patch.object(bridge, "MODULES", TABLA):
                    with self.assertRaises(ValueError) as capturado:
                        spec.loader.exec_module(modulo)
            except (KeyError, ModuleNotFoundError) as exc:
                self.fail(f"base sin mensaje de puente desconocido: "
                          f"{type(exc).__name__}: {exc}")
            self.assertIn(str(archivo), str(capturado.exception))

    @staticmethod
    def _restaura(previos):
        for nombre, modulo in previos.items():
            if modulo is None:
                sys.modules.pop(nombre, None)
            else:
                sys.modules[nombre] = modulo


if __name__ == "__main__":
    unittest.main()
