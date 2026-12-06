"""GATE-COMPARTIDOS-CONFIG absorbido por GATE-FAIL-FAST (enmienda 2, punto 11).

Cada proyecto declara en `.scrum.toml` qué globs fuerzan suite completa y
regate. Sin valor por defecto oculto: no declarar la clave significa no tener
compartidos. Cubre al lector del contrato y al chokepoint del regate.
"""
import tempfile
import unittest
from pathlib import Path
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]

COMPARTIDOS_DE_AGENT_RELAY = {
    "scripts/tests/__init__.py",
    "scripts/tests/integracion.py",
}


class CompartidosConfigTest(unittest.TestCase):
    def _proyecto(self, lineas):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        config_local(Path(temporal.name)).write_text("\n".join(lineas) + "\n", encoding="utf-8")
        return temporal.name

    def test_agente_relay_declara_su_lista_de_hoy(self):
        from core import receipt_contract as contrato
        real = contrato.compartidos(str(SCRIPTS.parent))
        self.assertEqual(real, COMPARTIDOS_DE_AGENT_RELAY)

    def test_sin_clave_no_hay_valor_oculto(self):
        from core import receipt_contract as contrato
        self.assertEqual(contrato.compartidos(self._proyecto([])), set())

    def test_acepta_globs(self):
        from core import receipt_contract as contrato
        proyecto = self._proyecto(['compartidos = ["config/*.txt", "scripts/*.py"]'])
        self.assertEqual(contrato.compartidos(proyecto), {"config/*.txt", "scripts/*.py"})

if __name__ == "__main__":
    unittest.main()
