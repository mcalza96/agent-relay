"""RUTEO-DEDUP-TECNICO: toda clase se deduplica por (clase, objeto, head).

Los tres criterios del ticket sobre `ruteo.enviar`, con `inbox.send` doblado:
no se crea ningún buzón real, solo el índice `.hechos.jsonl` en un directorio
temporal. El cuarto candado fija que un head nuevo reemplaza la fila anterior.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(HERE)
sys.path.insert(0, SCRIPTS)

import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402


class DeduplicacionPorHecho(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.enviados = []

        def falso_send(root, to, sender, texto):
            mid = f"M-{len(self.enviados) + 1}"
            self.enviados.append((to, sender, texto, mid))
            return mid

        parche = mock.patch.object(inbox, "send", side_effect=falso_send)
        self.send = parche.start()
        self.addCleanup(parche.stop)

    def hechos(self):
        ruta = Path(self.root, ".hechos.jsonl")
        if not ruta.is_file():
            return []
        return [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()
                if linea.strip()]

    def test_tecnico_repetido_tres_veces_escribe_una_sola_fila(self):
        ids = [ruteo.enviar(self.root, "tecnico", "check", "[aviso] gate rojo T-1",
                            pm="PM-x", objeto="T-1", head="a" * 40) for _ in range(3)]
        self.assertEqual(len(self.enviados), 1, self.enviados)
        self.assertEqual(len(self.hechos()), 1)
        self.assertEqual(ids, [self.enviados[0][3]] * 3)
        self.assertIn("{clase:tecnico}", self.enviados[0][2])

    def test_tecnico_y_resultado_sobre_el_mismo_objeto_escriben_dos_filas(self):
        primero = ruteo.enviar(self.root, "tecnico", "check", "[aviso] gate rojo T-1",
                               pm="PM-x", objeto="T-1", head="a" * 40)
        segundo = ruteo.enviar(self.root, "resultado", "gate-cola", "[aviso] entrega T-1",
                               pm="PM-x", objeto="T-1", head="a" * 40)
        self.assertEqual(len(self.enviados), 2, self.enviados)
        self.assertEqual([h["clase"] for h in self.hechos()], ["tecnico", "resultado"])
        self.assertEqual((primero, segundo), (self.enviados[0][3], self.enviados[1][3]))
        self.assertNotEqual(primero, segundo)

    def test_autorizacion_repetida_tres_veces_escribe_una_sola_fila(self):
        ids = [ruteo.enviar(self.root, "autorizacion", "mergear",
                            "[encargo] candados sin justificar PR #3",
                            pm="PM-x", objeto="PR#3", head="b" * 40) for _ in range(3)]
        self.assertEqual(len(self.enviados), 1, self.enviados)
        self.assertEqual(len(self.hechos()), 1)
        self.assertEqual(ids, [self.enviados[0][3]] * 3)
        self.assertIn("{clase:autorizacion}", self.enviados[0][2])

    def test_head_nuevo_reemplaza_la_fila_anterior(self):
        ruteo.enviar(self.root, "tecnico", "check", "[aviso] gate rojo T-1",
                     pm="PM-x", objeto="T-1", head="a" * 40)
        ruteo.enviar(self.root, "tecnico", "check", "[aviso] gate rojo T-1",
                     pm="PM-x", objeto="T-1", head="c" * 40)
        self.assertEqual(len(self.enviados), 2, self.enviados)
        self.assertEqual([h["head"] for h in self.hechos()], ["c" * 40])

    def test_no_queda_lista_paralela_de_claves(self):
        fuente = Path(SCRIPTS, "messaging/routing.py").read_text(encoding="utf-8")
        self.assertNotIn("_CON_CLAVE", fuente)


if __name__ == "__main__":
    unittest.main()
