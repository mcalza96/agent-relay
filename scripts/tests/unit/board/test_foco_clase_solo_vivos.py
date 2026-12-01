"""FOCO-CLASE-SOLO-VIVOS: `clase:` solo se valida en tickets con fila viva.

Cada caso arma una gestión temporal con tickets mal formados y dobla
`focus.estados_tablero` (único lector de `epic-*/STATUS.md`). Ningún test
escribe la gestión real ni corre la suite completa.
"""
import os
import tempfile
import unittest
from unittest import mock

import tests  # noqa: F401, E402 -- aísla la gestión de la máquina en los tests
import board.focus as focus  # noqa: E402

MAL = "# Ticket\n\nclase: texto libre\n\nCuerpo.\n"


class FocoClaseSoloVivosTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.foco = os.path.join(self.gestion, "focus")
        os.makedirs(os.path.join(self.foco, "lines"))
        with open(os.path.join(self.foco, "PROJECT.md"), "w", encoding="utf-8") as f:
            f.write("# Focus\n\n**Level:** project\n**State:** active\n")
        ticketeros = os.path.join(self.gestion, "epic-X", "tickets")
        os.makedirs(ticketeros)
        self.tickets = {}
        for nombre in ("VIVO-1", "CERRADO-1", "SIN-1"):
            ruta = os.path.join(ticketeros, nombre + ".md")
            with open(ruta, "w", encoding="utf-8") as f:
                f.write(MAL)
            self.tickets[nombre] = ruta

    def flags(self, estados):
        """Flags de clase con el tablero doblado; comprueba que se reutilizó."""
        with mock.patch.object(focus, "estados_tablero", return_value=estados) as lector:
            flags = focus.check_dir(self.foco, 60)
        lector.assert_any_call(self.foco)
        return [f for f in flags if "cabecera clase" in f]

    def test_solo_el_ticket_con_fila_viva_produce_flag(self):
        estados = {"VIVO-1": "pending",
                   "CERRADO-1": "closed (auto: abc123 en origin/main)"}
        flags = self.flags(estados)
        self.assertEqual(len(flags), 1, flags)
        self.assertIn(self.tickets["VIVO-1"] + ": ", flags[0])
        for nombre in ("CERRADO-1", "SIN-1"):  # sin fila tampoco se valida
            self.assertFalse(any(nombre in f for f in flags), flags)

    def test_estados_vivos_con_nota_tambien_validan(self):
        for estado in ("pending", "in progress (pedido vivo)", "reported (PR 1)",
                       "returned 2026-11-30", "deferred"):
            with self.subTest(estado=estado):
                flags = self.flags({"VIVO-1": estado})
                self.assertEqual(len(flags), 1, flags)
                self.assertIn("VIVO-1", flags[0])

    def test_estados_no_vivos_y_sin_fila_no_validan(self):
        for estados in ({"CERRADO-1": "closed"},
                        {"CERRADO-1": "dropped — fuera de alcance"},
                        {}):
            with self.subTest(estados=estados):
                self.assertEqual(self.flags(estados), [])

    def test_la_clave_es_el_nombre_del_archivo(self):
        # Una fila de otro ticket no habilita la validación del que no tiene fila.
        flags = self.flags({"OTRO-9": "pending"})
        self.assertEqual(flags, [])


if __name__ == "__main__":
    unittest.main()
