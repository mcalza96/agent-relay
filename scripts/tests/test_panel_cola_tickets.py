"""COLA-TICKETS-VISIBLE: columna `tickets` y sublíneas por ticket pendiente.

Candados (rojos sin el fix): (1) con 1 listo y 2 con dependencia abierta la
columna dice `1/2` y Enter muestra los 3 con el motivo exacto de `lanzables`;
(2) un doble que reemplaza la evaluación cambia el texto que pinta el panel;
(3) con el STATUS ilegible la columna dice `CIEGO:tickets`. Una sola evaluación
por pasada y sin reglas propias de lanzabilidad en el panel. Sin sesión ni capturas.
"""
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, ".."))
import estilo       # noqa: E402
import lanzables    # noqa: E402
import panel        # noqa: E402
import pulso        # noqa: E402
import teclado      # noqa: E402
from test_panel import AHORA  # noqa: E402
from test_panel_cola import RegistroVacio, pestanas  # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)


def ticket(t, pm, motivo):
    return {"ticket": t, "pm": pm, "motivo": motivo}


def valor_tickets(texto, nombre):
    cabecera = next(l for l in texto.splitlines() if l.startswith("proyecto"))
    fila = next(l for l in texto.splitlines()
                if nombre + " · " in l and not l.strip().startswith("proyecto"))
    fin = "cola" if "cola" in cabecera else "atascos"
    i, j = cabecera.index("tickets"), cabecera.index(fin)
    while i and cabecera[i - 1] == " ": i -= 1
    while j and cabecera[j - 1] == " ": j -= 1
    return fila[i:j].strip()


class ColaTicketsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        epic = os.path.join(self.gestion, "epic-x")
        os.makedirs(epic)
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        self.status = os.path.join(epic, "STATUS.md")

    def status_con(self, filas):
        lineas = ["| Ticket | Lane | Depends on | State | Agent | Report | Updated |",
                  "|---|---|---|---|---|---|---|"]
        for t, updated in filas.items():
            lineas.append(f"| {t} | PM-x | — | pending | — | — | {updated} |")
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def foto_de(self, evaluacion, lado=None):
        self.status_con({
            "T-LISTO": "2026-11-24", "T-DEP-1": "2026-11-22",
            "T-DEP-2": "2026-11-23", "T-NUEVO": "2026-11-24",
        })
        parche = {"side_effect": lado} if lado else {"return_value": evaluacion}
        with mock.patch.object(lanzables, "_evaluar_sin_cupo", **parche) as evaluar:
            foto = pulso.foto(self.gestion, ahora=AHORA)
        detalle = {"nombre": "A", "gestion": self.gestion, "foto": foto}
        global_foto = {"proyectos": [panel._resumen(detalle, tope=3)], "roles": []}
        return global_foto, evaluar.call_count

    @staticmethod
    def abierto(foto):
        estado = pestanas(foto)
        estado.cambiar(teclado.ENTER[0])
        return estilo.quitar_escapes(estado.dibujar(120))

    def test_1_columna_1_2_y_enter_muestra_los_tres_con_su_motivo(self):
        filas = [ticket("T-LISTO", "PM-x", None),
                 ticket("T-DEP-1", "PM-y", "dependencia abierta: T-OTRO"),
                 ticket("T-DEP-2", "PM-z", "dependencia abierta: T-OTRO")]
        foto, _ = self.foto_de(filas)
        texto = panel.render_global(foto, 120, PLANO)
        self.assertEqual(valor_tickets(texto, "A"), "1/2", texto)
        estado = pestanas(foto)
        estado.cambiar(teclado.ENTER[0])
        self.assertEqual(estado.abierta, 0)
        abierto = estilo.quitar_escapes(estado.dibujar(120))
        sub = [l for l in abierto.splitlines() if "T-LISTO" in l or "T-DEP-" in l]
        self.assertEqual([l.strip().split()[1] for l in sub],
                         ["T-LISTO", "T-DEP-1", "T-DEP-2"], sub)
        self.assertIn("PM-x", sub[0])
        self.assertIn("listo", sub[0])
        self.assertIn("PM-y", sub[1])
        self.assertIn("dependencia abierta: T-OTRO", sub[1])
        self.assertIn("dependencia abierta: T-OTRO", sub[2])
        self.assertIn("2 d", sub[1])
        self.assertIn("1 d", sub[2])

    def test_2_el_doble_reemplaza_la_evaluacion_y_el_panel_lo_refleja(self):
        uno, _ = self.foto_de([ticket("T-NUEVO", "PM-a", "sin PM dueño para la lane")])
        dos, _ = self.foto_de([ticket("T-NUEVO", "PM-b", "marca «NO lanzar»")])
        t1 = self.abierto(uno)
        t2 = self.abierto(dos)
        self.assertIn("sin PM dueño para la lane", t1)
        self.assertNotIn("marca «NO lanzar»", t1)
        self.assertIn("marca «NO lanzar»", t2)
        self.assertNotIn("sin PM dueño para la lane", t2)
        self.assertEqual(valor_tickets(t1, "A"), "0/1")
        self.assertEqual(valor_tickets(t2, "A"), "0/1")

    def test_3_status_ilegible_dice_ciego_y_no_inventa_sublineas(self):
        foto, _ = self.foto_de([], lado=OSError("STATUS ilegible"))
        texto = panel.render_global(foto, 120, PLANO)
        self.assertEqual(valor_tickets(texto, "A"), "CIEGO:tickets", texto)
        estado = pestanas(foto)
        estado.cambiar(teclado.ENTER[0])
        abierto = estilo.quitar_escapes(estado.dibujar(120))
        self.assertNotIn("T-LISTO", abierto)
        self.assertNotIn("dependencia abierta", abierto)

    def test_una_sola_evaluacion_por_pasada(self):
        filas = [ticket("T-LISTO", "PM-x", None)]
        self.status_con({"T-LISTO": "2026-11-24"})
        with mock.patch.object(lanzables, "_evaluar_sin_cupo",
                               return_value=filas) as evaluar:
            foto = pulso.foto(self.gestion, ahora=AHORA)
            self.assertEqual(evaluar.call_count, 1, evaluar.call_args_list)
            detalle = {"nombre": "A", "gestion": self.gestion, "foto": foto}
            global_foto = {"proyectos": [panel._resumen(detalle, 3)], "roles": []}
            panel.render_global(global_foto, 120, PLANO)
            estado = pestanas(global_foto)
            estado.cambiar(teclado.ENTER[0])
            estado.dibujar(120)
            self.assertEqual(evaluar.call_count, 1, evaluar.call_args_list)

    def test_sin_tickets_la_columna_no_aparece(self):
        foto, _ = self.foto_de([])
        texto = panel.render_global(foto, 120, PLANO)
        cabecera = next(l for l in texto.splitlines() if l.startswith("proyecto"))
        self.assertNotIn("tickets", cabecera, cabecera)


if __name__ == "__main__":
    unittest.main()
