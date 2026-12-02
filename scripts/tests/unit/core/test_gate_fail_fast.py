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



class FasesGateTest(unittest.TestCase):
    """Punto 12: una lista de comandos son fases cronometradas con corte en rojo."""

    def test_gate_de_texto_es_una_sola_fase(self):
        from core import phases as fases
        self.assertEqual(fases.comandos("echo a && echo b"), ["echo a && echo b"])
        self.assertEqual(fases.comandos(["a", "b"]), ["a", "b"])

    def test_rojo_corta_la_lista_de_fases(self):
        from core import phases as fases
        vistos = []
        codigo, salida = fases.correr_fases(
            ["fase1", "fase2"],
            lambda paso: (vistos.append(paso) or 1, f"{paso}: rojo\n"), {})
        self.assertEqual(codigo, 1)
        self.assertEqual(vistos, ["fase1"])
        self.assertIn("fase1: rojo", salida)
        self.assertNotIn("fase2", salida)

    def test_verde_corre_cada_fase_una_sola_vez(self):
        from core import phases as fases
        vistos = []
        medido = {}
        codigo, salida = fases.correr_fases(
            ["fase1", "fase2"],
            lambda paso: (vistos.append(paso) or 0, f"{paso}: ok\n"), medido)
        self.assertEqual(codigo, 0)
        self.assertEqual(vistos, ["fase1", "fase2"])
        self.assertEqual(list(medido), ["fase1", "fase2"])
        self.assertEqual(len(medido), 2)

    def test_rojo_en_ultima_fase_conserva_sus_fallos(self):
        from core import phases as fases
        vistos = []

        def correr(paso):
            vistos.append(paso)
            return (1, "FAIL: test_afectado\n") if paso == "fase2" else (0, "")

        codigo, salida = fases.correr_fases(["fase1", "fase2"], correr, {})
        self.assertEqual(codigo, 1)
        self.assertEqual(vistos, ["fase1", "fase2"])
        self.assertIn("FAIL: test_afectado", salida)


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
