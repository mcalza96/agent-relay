"""ARCHIVADOS-CERRADOS: una dependencia que PODA-LANZAR movió a STATUS-archivo sigue cerrada.

Rojo sin el fix: el 2026-11-26 toda fila cuya dependencia ya estaba archivada salía
«dependencia abierta» y lanzables no ofrecía ninguna (RECIBOS-UNA-PASADA, DRENAR-SOLO-FONDO).
"""
import os
import sys
import tempfile
import unittest

import board.launchable as lanzables  # noqa: E402
from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


CAB = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"


@integracion
@worktree_fixture.lento("binario `relay lanzables` real (dependencias archivadas)")
class ArchivadosCerradosTest(unittest.TestCase):
    def test_un_ticket_archivado_cuenta_como_cerrado_y_la_fila_viva_gana(self):
        with tempfile.TemporaryDirectory() as g:
            epic = os.path.join(g, "epic-x")
            os.makedirs(epic)
            os.makedirs(os.path.join(g, "inbox"))
            with open(os.path.join(epic, "STATUS-archivo.md"), "w") as f:
                f.write(CAB + "| VIEJO-A hecho | PM-a | — | closed 2026-11-25 | — | — | 2026-11-25 |\n"
                        "| VIVO-B reabierto | PM-a | — | closed 2026-11-25 | — | — | 2026-11-25 |\n")
            filas = [("epic-x", "VIVO-B", ["VIVO-B", "PM-a", "—", "pending", "—", "—", "x"])]
            _, cerrados = lanzables._lanzables_y_oportunidades_datos(filas, os.path.join(g, "inbox"))
        self.assertIn("VIEJO-A", cerrados)
        self.assertNotIn("VIVO-B", cerrados)


    def test_el_lanzador_no_llama_inexistente_a_una_dependencia_archivada(self):
        """Rojo sin el fix: TOPE-HUERFANO rechazado con «dependencia inexistente
        RECIBOS-UNA-PASADA» aunque estaba closed en STATUS-archivo (2026-11-26)."""
        from worktree import delivery as entrega
        with tempfile.TemporaryDirectory() as g:
            epic = os.path.join(g, "epic-x")
            os.makedirs(epic)
            os.makedirs(os.path.join(g, "inbox"))
            with open(os.path.join(epic, "STATUS-archivo.md"), "w") as f:
                f.write(CAB + "| VIEJO-A hecho | PM-a | — | closed 2026-11-25 | — | — | 2026-11-25 |\n")
            with open(os.path.join(epic, "STATUS.md"), "w") as f:
                f.write(CAB + "| HIJO-B nuevo | PM-a | depende: VIEJO-A | pending 2026-11-26 | — | — | 2026-11-26 |\n")
            self.assertIsNone(entrega._exigir_predecesores_cerrados(g, {"id": "HIJO-B--PM-a--1", "ticket": "HIJO-B"}))


if __name__ == "__main__":
    unittest.main()
