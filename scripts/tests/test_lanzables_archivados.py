"""ARCHIVADOS-CERRADOS: una dependencia que PODA-LANZAR movió a STATUS-archivo sigue cerrada.

Rojo sin el fix: el 2026-11-26 toda fila cuya dependencia ya estaba archivada salía
«dependencia abierta» y lanzables no ofrecía ninguna (RECIBOS-UNA-PASADA, DRENAR-SOLO-FONDO).
"""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import lanzables  # noqa: E402

CAB = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"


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


if __name__ == "__main__":
    unittest.main()
