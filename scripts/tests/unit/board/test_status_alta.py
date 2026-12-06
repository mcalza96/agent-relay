"""STATUS-ALTA: `status.py alta` da de alta una fila sin escribir el STATUS a mano.

Candados: rojo sin el fix (`alta` no existe), duplicada/sin archivo fallan sin
tocar el tablero, dos altas concurrentes no pierden filas, y la fila agregada la
lee `inbox._filas_status` con estado `pending`.
"""
import os
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.status as status
from tests.integracion import integracion  # noqa: E402 RUST-70: `status` decide en el binario real
import worktree_fixture  # noqa: E402 RUST-70: `status` decide en el binario real  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


@integracion  # RUST-70: llega al binario `relay status` (D-329)
@worktree_fixture.lento("binario `relay status` real (RUST-70)")
class AltaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        self.ruta = os.path.join(self.gestion, "epic-x", "STATUS.md")
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        commit = patch.object(status.gmod, "commitear", return_value="abc1234")
        self.commitear = commit.start()
        self.addCleanup(commit.stop)
        self.tablero()

    def tablero(self):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA)

    def ticket(self, ticket_id, epic="epic-x"):
        ruta = os.path.join(self.gestion, epic, "tickets", ticket_id + ".md")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(f"# {ticket_id}\n")

    def contenido(self, ruta=None):
        with open(ruta or self.ruta, encoding="utf-8") as f:
            return f.read()

    def filas(self):
        celdas = (cierre_auto._celdas(linea) for linea in self.contenido().splitlines())
        return [c for c in celdas if c and len(c) >= 4
                and c[0] not in ("Ticket", "") and not c[0].startswith("---")]

    def por_ticket(self):
        return dict((ticket, celdas) for _, ticket, celdas in inbox._filas_status(self.gestion))

    def test_alta_agrega_la_fila_del_tablero_y_la_lee_pending(self):
        self.ticket("ALTA-1")
        status.alta(self.gestion, "ALTA-1", "Mapeo de filas", "PM-tests", hoy="2026-11-25")
        self.assertEqual(self.filas(), [[
            "ALTA-1 Mapeo de filas", "PM-tests", "—", "pending 2026-11-25",
            "—", "epic-x/tickets/ALTA-1.md", "2026-11-25"]])
        self.assertEqual(status.estado_de(self.por_ticket()["ALTA-1"][3]), "pending")
        self.assertEqual(self.commitear.call_count, 1)

    def test_depende_y_pipe_escapado_viven_en_la_fila(self):
        self.ticket("ALTA-2")
        status.alta(self.gestion, "ALTA-2", "Duda \\| certeza", "PM-tests",
                    depende="ALTA-1", hoy="2026-11-25")
        self.assertEqual(self.filas()[0], [
            "ALTA-2 Duda \\| certeza", "PM-tests", "ALTA-1", "pending 2026-11-25",
            "—", "epic-x/tickets/ALTA-2.md", "2026-11-25"])
        self.assertEqual(status.estado_de(self.por_ticket()["ALTA-2"][3]), "pending")

    def test_id_duplicado_en_otra_epica_falla_sin_tocar_ni_un_status(self):
        self.ticket("ALTA-3")
        otra = os.path.join(self.gestion, "epic-y", "STATUS.md")
        os.makedirs(os.path.dirname(otra))
        with open(otra, "w", encoding="utf-8") as f:
            f.write(CABECERA + "| ALTA-3 vieja | epic-y | — | closed | — | — | 2026-11-01 |\n")
        antes, antes_otra = self.contenido(), self.contenido(otra)
        with self.assertRaisesRegex(ValueError, "ya tiene fila"):
            status.alta(self.gestion, "ALTA-3", "Nueva", "PM-tests", hoy="2026-11-25")
        self.assertEqual(self.contenido(), antes)
        self.assertEqual(self.contenido(otra), antes_otra)
        self.assertEqual(self.commitear.call_count, 0)

    def test_sin_archivo_de_ticket_falla_sin_tocar_el_status(self):
        antes = self.contenido()
        with self.assertRaisesRegex(ValueError, "sin archivo epic-.*/tickets/ALTA-4"):
            status.alta(self.gestion, "ALTA-4", "Sin ticket", "PM-tests", hoy="2026-11-25")
        self.assertEqual(self.contenido(), antes)
        self.assertEqual(self.commitear.call_count, 0)

    def test_pipe_sin_escapar_falla_sin_tocar_el_status(self):
        self.ticket("ALTA-5")
        antes = self.contenido()
        with self.assertRaisesRegex(ValueError, "sin escapar"):
            status.alta(self.gestion, "ALTA-5", "A | B", "PM-tests", hoy="2026-11-25")
        self.assertEqual(self.contenido(), antes)
        self.assertEqual(self.commitear.call_count, 0)

    def test_epica_nueva_sin_status_crea_el_tablero_con_cabecera(self):
        """Épica con `tickets/` y sin `STATUS.md`: el alta crea el tablero (antes:
        «no se pudo leer» y el guard no deja escribirlo a mano)."""
        ruta = os.path.join(self.gestion, "epic-nueva", "STATUS.md")
        self.ticket("NUE-1", epic="epic-nueva")
        status.alta(self.gestion, "NUE-1", "primer ticket", "PM-x", hoy="2026-12-01")
        texto = self.contenido(ruta)
        self.assertTrue(texto.startswith("# STATUS · epic-nueva\n\n" + CABECERA), texto)
        self.assertIn("| NUE-1 primer ticket | PM-x | — | pending 2026-12-01 ", texto)
        self.assertEqual(self.por_ticket()["NUE-1"][3].split()[0], "pending")

    def test_reasignar_cambia_solo_la_lane(self):
        """`status reasignar`: el PO pasa un ticket a otro PM sin editar el tablero a mano."""
        self.ticket("REA-1")
        status.alta(self.gestion, "REA-1", "a reasignar", "PM-x", depende="—", hoy="2026-12-01")
        antes = self.contenido()
        status.reasignar(self.gestion, "REA-1", "PM-rust")
        despues = self.contenido()
        self.assertIn("| REA-1 a reasignar | PM-rust | — | pending 2026-12-01 ", despues)
        self.assertEqual(antes.replace("| PM-x |", "| PM-rust |", 1), despues)
        with self.assertRaisesRegex(ValueError, "PM inválido"):
            status.reasignar(self.gestion, "REA-1", "rust")
        with self.assertRaisesRegex(ValueError, "sin fila"):
            status.reasignar(self.gestion, "NO-EXISTE", "PM-rust")

    def test_marcar_sigue_escribiendo_tras_depende_y_reasignar(self):
        """Regresión #987: la escritura por columna no debe tapar la de `marcar`."""
        self.ticket("MAR-1")
        status.alta(self.gestion, "MAR-1", "a diferir", "PM-x", depende="OTRO", hoy="2026-12-01")
        status.reasignar(self.gestion, "MAR-1", "PM-y")
        status.marcar(self.gestion, "MAR-1", "deferred", nota="lo hace el PO")
        self.assertRegex(self.contenido(), r"\| MAR-1 a diferir \| PM-y \| OTRO \| deferred ")

    def test_dos_altas_concurrentes_no_pierden_filas(self):
        self.ticket("ALTA-C1")
        self.ticket("ALTA-C2")
        original = status.cierre_auto._filas
        barrera = threading.Barrier(2)
        vistos = []

        def filas_sincronizadas(gr, ticket):
            if ticket in ("ALTA-C1", "ALTA-C2"):
                vistos.append(ticket)
                if len(vistos) <= 2:  # ambas ya leyeron el STATUS original
                    barrera.wait(timeout=10)
            return original(gr, ticket)

        errores = []

        def dar_de_alta(ticket):
            try:
                status.alta(self.gestion, ticket, "concurrente", "PM-tests", hoy="2026-11-25")
            except Exception as exc:
                errores.append(exc)
                self.fail(f"{ticket}: {exc}")

        with patch.object(status.cierre_auto, "_filas", filas_sincronizadas):
            hilos = [threading.Thread(target=dar_de_alta, args=(t,))
                     for t in ("ALTA-C1", "ALTA-C2")]
            for hilo in hilos:
                hilo.start()
            for hilo in hilos:
                hilo.join(timeout=20)
                self.assertFalse(hilo.is_alive())
        self.assertEqual(errores, [])
        ids = [celdas[0].split(" ", 1)[0] for celdas in self.filas()]
        self.assertEqual(ids.count("ALTA-C1"), 1)
        self.assertEqual(ids.count("ALTA-C2"), 1)
        por_ticket = self.por_ticket()
        self.assertEqual([status.estado_de(por_ticket[t][3])
                          for t in ("ALTA-C1", "ALTA-C2")], ["pending", "pending"])
        self.assertEqual(self.commitear.call_count, 2)


if __name__ == "__main__":
    unittest.main()
