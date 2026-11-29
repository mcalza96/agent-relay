"""CONFIG-HUERFANA: una config que contrato no puede leer (huérfana o rota) es un error, no silencio.

2026-11-26: `.agent-relay/config.toml` ([roles.po] buzon = "claude") quedó sin
leer cuando la config pasó a `proyecto.toml`; `roles.po()` volvió a "PO" y ese
buzón juntó 39 mensajes sin lector.
"""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))))
from dw import contrato  # noqa: E402


class ConfigHuerfanaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.raiz = tmp.name
        os.mkdir(os.path.join(self.raiz, ".agent-relay"))

    def _escribir(self, nombre, texto):
        with open(os.path.join(self.raiz, ".agent-relay", nombre), "w", encoding="utf-8") as f:
            f.write(texto)

    def test_toml_desconocido_falla_con_su_nombre(self):
        self._escribir("config.toml", '[roles.po]\nbuzon = "claude"\n')
        with self.assertRaisesRegex(ValueError, r"config\.toml no se lee"):
            contrato.leer(self.raiz)

    def test_toml_roto_falla_en_vez_de_vaciar(self):
        self._escribir("proyecto.toml", '[roles.po\nbuzon = "claude"\n')
        with self.assertRaisesRegex(ValueError, r"proyecto\.toml: TOML roto"):
            contrato.leer(self.raiz)

    def test_solo_proyecto_toml_se_lee(self):
        self._escribir("proyecto.toml", '[roles.po]\nbuzon = "claude"\n')
        self._escribir("ORG.md", "no es toml\n")
        self.assertEqual(contrato.leer(self.raiz)["roles"]["po"]["buzon"], "claude")


if __name__ == "__main__":
    unittest.main()
