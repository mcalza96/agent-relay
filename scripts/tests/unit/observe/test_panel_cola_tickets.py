"""COLA-TICKETS-FUERA: la columna L/E y sus sublíneas ya no se dibujan.

El dueño (2026-11-30) pidió quitar la columna del panel: el cálculo de
`lanzables` ya no corre en el refresco. Estos candados comprueban que, aunque
el dato `tickets` llegue en la foto, ni la columna ni las sublíneas aparecen
en Global ni al abrir el detalle de un proyecto. Sin sesión ni capturas.
"""
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import observe.keys as teclado      # noqa: E402
from unit.observe.test_panel import AHORA  # noqa: E402
from unit.observe.test_panel_cola import pestanas  # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `pulse` llega al binario vía lanzables


@integracion
@worktree_fixture.lento("binario `relay lanzables` real vía `pulse`")
class ColaFueraTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        epic = os.path.join(self.gestion, "epic-x")
        os.makedirs(os.path.join(epic, "tickets"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        with open(os.path.join(epic, "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n"
                    "| T-LISTO | PM-x | — | pending | — | — | 2026-11-30 |\n")

    def global_foto(self):
        foto = pulso.foto(self.gestion, ahora=AHORA)
        foto["ahora"]["carga"]["gates"]["tickets"] = {
            "celda": "1/1", "filas": ["T-LISTO · listo"]}
        resumen = panel._resumen({"nombre": "A", "gestion": self.gestion,
                                  "foto": foto}, tope=3)
        return {"proyectos": [resumen], "roles": []}

    def test_la_columna_tickets_no_aparece_en_la_cabecera(self):
        texto = panel.render_global(self.global_foto(), 120, PLANO)
        cabecera = next(l for l in texto.splitlines() if l.startswith("proyecto"))
        self.assertNotIn("tickets", cabecera, cabecera)

    def test_el_resumen_no_lleva_el_dato_de_lanzables(self):
        self.assertNotIn("tickets", self.global_foto()["proyectos"][0])

    def test_enter_no_inventa_sublineas_de_tickets(self):
        estado = pestanas(self.global_foto())
        estado.cambiar(teclado.ENTER[0])
        abierto = estilo.quitar_escapes(estado.dibujar(120, PLANO))
        self.assertNotIn("T-LISTO", abierto, abierto)
        self.assertNotIn("dependencia abierta", abierto, abierto)

    def test_pintar_no_dispara_una_evaluacion_de_lanzables(self):
        import board.launchable as lanzables
        with mock.patch.object(lanzables, "lanzables", return_value=[]) as evaluar:
            foto = self.global_foto()
            panel.render_global(foto, 120, PLANO)
            estado = pestanas(foto)
            estado.cambiar(teclado.ENTER[0])
            estado.dibujar(120, PLANO)
        self.assertEqual(evaluar.call_count, 0, evaluar.call_args_list)


if __name__ == "__main__":
    unittest.main()
