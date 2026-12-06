"""Candados de GATE-FAIL-FAST enmienda 2: gate como lista y contrato.

Tests unitarios con dobles: ninguno lanza un proceso real. La selección se
comprueba contra la implementación mudada al adapter con `git` doble.
"""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from config_fixture import config_local  # CONFIG-FIXTURES: helper único





class ContratoFailFastTest(unittest.TestCase):
    """Puntos 10 y 11: lectura del contrato sin valor por defecto oculto."""

    def _config(self, texto):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        config_local(Path(temporal.name)).write_text(texto, encoding="utf-8")
        return temporal.name

    def test_gate_entrega_se_lee_del_contrato(self):
        from core import receipt_contract as contrato
        proyecto = self._config('gate_entrega = "sh sel.sh"\n')
        self.assertEqual(contrato.gate_entrega(proyecto), "sh sel.sh")

    def test_sin_gate_entrega_no_hay_valor_oculto(self):
        from core import receipt_contract as contrato
        self.assertIsNone(contrato.gate_entrega(self._config('gate = "sh correr.sh"\n')))

    def test_compartidos_sin_clave_es_vacio(self):
        from core import receipt_contract as contrato
        self.assertEqual(contrato.compartidos(self._config('gate = "sh correr.sh"\n')), set())

    def test_compartidos_lee_la_lista_declarada(self):
        from core import receipt_contract as contrato
        proyecto = self._config('compartidos = ["config.txt", "scripts/*.py"]\n')
        self.assertEqual(contrato.compartidos(proyecto), {"config.txt", "scripts/*.py"})


class SeleccionMudadaTest(unittest.TestCase):
    """Punto 9: la lógica mudada elige lo mismo, con `git` doble."""

    def test_seleccion_no_cambia_al_mudarla(self):
        import python_unittest as adapter
        arbol = {"scripts/tests/test_a.py": "import mod\n",
                 "scripts/tests/test_b.py": "import otro\n",
                 "scripts/mod.py": "", "scripts/otro.py": ""}

        def falso_git(project, *args):
            if args[:3] == ("diff", "--name-only", "--no-renames"):
                return "scripts/mod.py\n"
            if args[:3] == ("ls-tree", "-r", "--name-only"):
                return "\n".join(arbol)
            if args[0] == "show":
                return arbol[args[1].split(":", 1)[1]]
            raise AssertionError(args)

        with patch.object(adapter, "_git", side_effect=falso_git), \
             patch.object(adapter, "_compartidos", return_value=set()):
            elegidos, motivo = adapter._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        self.assertEqual(elegidos, ["test_a"])
