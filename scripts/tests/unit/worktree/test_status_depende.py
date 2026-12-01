"""STATUS-DEPENDE: las dependencias de una fila se corrigen con status.py, nunca a mano.

Candados:
1. `depende` cambia SOLO la celda «Depende»; las demás filas y el resto del
   archivo quedan byte a byte iguales (mismo candado y escritor que `marcar`).
2. Una dependencia inexistente se rechaza con su nombre y el archivo no cambia;
   el ciclo directo (A depende de A) también se rechaza sin tocar el STATUS.
3. El aviso de `inbox.py` propone primero `status.py depende <TICKET> <deps sin
   la descartada>` y `marcar … dropped` solo como segunda opción.
"""
import datetime
import io
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
import tests  # noqa: E402,F401 — aísla el candado global y el turno de suite
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
HOY = datetime.datetime(2026, 11, 26, 12, 0, tzinfo=datetime.timezone.utc)


class DependeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.root, ".lineas"))
        self.ruta = os.path.join(self.gestion, "epic-x", "STATUS.md")
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        commit = patch.object(status.gmod, "commitear", return_value="abc1234")
        self.commitear = commit.start()
        self.addCleanup(commit.stop)

    def tablero(self, filas):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + "".join(filas))

    def fila(self, ticket, depende, estado="pending 2026-11-26"):
        return (f"| {ticket} titulo | PM-tests | {depende} | {estado} | — "
                f"| epic-x/tickets/{ticket}.md | 2026-11-26 |\n")

    def contenido(self, ruta=None):
        with open(ruta or self.ruta, encoding="utf-8") as f:
            return f.read()

    def celdas_de(self, ticket):
        for _epic, t, celdas in inbox._filas_status(self.gestion):
            if t == ticket:
                return celdas
        self.fail(f"sin fila para {ticket}")

    # --- 1. solo la celda Depende cambia ---
    def test_cambia_solo_la_celda_y_deja_el_resto_byte_a_byte(self):
        rara = ("|  DEP-B  b  |  PM-otro  |  —  |  pending 2026-11-26  |  —  "
                "|  epic-x/tickets/DEP-B.md  |  2026-11-26  |\n")
        self.tablero([self.fila("DEP-A", "depende: VIEJA"), rara,
                      self.fila("DEP-C", "—", "dropped 2026-11-20 (porque)")])
        antes = self.contenido()
        status.depende(self.gestion, "DEP-A", "DEP-B,DEP-C")
        esperado = antes.replace("| DEP-A titulo | PM-tests | depende: VIEJA |",
                                 "| DEP-A titulo | PM-tests | DEP-B,DEP-C |")
        self.assertEqual(self.contenido(), esperado)
        self.assertEqual(self.contenido().split("\n")[3], rara.rstrip("\n"))
        self.assertEqual(inbox._deps_fila(self.celdas_de("DEP-A"), "DEP-A"),
                         ["DEP-B", "DEP-C"])
        self.assertEqual(self.commitear.call_count, 1)

    def test_guion_quita_todas_las_dependencias(self):
        self.tablero([self.fila("DEP-A", "depende: DEP-B,DEP-C"),
                      self.fila("DEP-B", "—"), self.fila("DEP-C", "—")])
        status.depende(self.gestion, "DEP-A", "—")
        self.assertIn("| DEP-A titulo | PM-tests | — |", self.contenido())
        self.assertEqual(inbox._deps_fila(self.celdas_de("DEP-A"), "DEP-A"), [])
        self.assertEqual(self.commitear.call_count, 1)

    # --- 2. validaciones: nada se escribe si la dependencia no sirve ---
    def test_dependencia_inexistente_se_rechaza_nombrandola_y_no_toca_el_archivo(self):
        self.tablero([self.fila("DEP-A", "depende: VIEJA"),
                      self.fila("DEP-B", "—")])
        antes = self.contenido()
        with self.assertRaisesRegex(ValueError, "DEP-FANTASMA"):
            status.depende(self.gestion, "DEP-A", "DEP-B,DEP-FANTASMA")
        self.assertEqual(self.contenido(), antes)
        self.assertEqual(self.commitear.call_count, 0)

    def test_ciclo_directo_se_rechaza_sin_tocar_el_archivo(self):
        self.tablero([self.fila("DEP-A", "—")])
        antes = self.contenido()
        with self.assertRaisesRegex(ValueError, "ciclo directo"):
            status.depende(self.gestion, "DEP-A", "DEP-B,DEP-A")
        self.assertEqual(self.contenido(), antes)
        self.assertEqual(self.commitear.call_count, 0)

    def test_sin_fila_o_cambio_concurrente_fallan_sin_commitear(self):
        self.tablero([])
        with self.assertRaisesRegex(ValueError, "sin fila"):
            status.depende(self.gestion, "DEP-A", "—")
        self.tablero([self.fila("DEP-A", "—")])
        with patch.object(status, "_escribir_atomico", return_value="cambio"):
            with self.assertRaisesRegex(ValueError, "otro proceso movió"):
                status.depende(self.gestion, "DEP-A", "—")
        self.assertEqual(self.commitear.call_count, 0)

    def test_cli_escribe_y_devuelve_2_en_error(self):
        self.tablero([self.fila("DEP-A", "—"), self.fila("DEP-B", "—")])
        self.assertEqual(status.main(["depende", self.gestion,
                                      "DEP-A", "DEP-B"]), 0)
        self.assertIn("| DEP-A titulo | PM-tests | DEP-B |", self.contenido())
        with patch("sys.stderr", new_callable=io.StringIO) as err:
            self.assertEqual(status.main(["depende", self.gestion,
                                          "DEP-A", "DEP-FANTASMA"]), 2)
        self.assertIn("DEP-FANTASMA", err.getvalue())

    # --- 3. el aviso de la dependencia descartada ---
    def _fila_av(self, ticket, depende, estado):
        return ("epic-x", ticket, [ticket, "PM-tests", depende, estado,
                                   "—", f"epic-x/tickets/{ticket}.md", "2026-11-26"])

    def test_aviso_propone_depende_primero_y_dropped_segundo(self):
        filas = [self._fila_av("DEP-HIJO", "depende: A-DESC, DEP-OTRA",
                               "pending 2026-11-26"),
                 self._fila_av("A-DESC", "—", "dropped 2026-11-20 (porque)"),
                 self._fila_av("DEP-OTRA", "—", "pending 2026-11-26")]
        lanz = [{"ticket": "DEP-HIJO", "pm": "PM-tests", "motivo": None,
                 "files": ["scripts/x.py"]}]
        with patch.object(pr_watch, "oportunidades_lineas_quietas", return_value=([], [])), \
                patch.object(inbox, "send", return_value="M-1"):
            lineas, _flags = inbox._oportunidades(self.root, self.gestion, HOY,
                                                   None, {}, filas, {}, lanz)
        traba = [ln for ln in lineas if "traba:" in ln]
        self.assertEqual(len(traba), 1)
        aviso = traba[0]
        self.assertIn("espera a A-DESC", aviso)
        depende = f"python3 scripts/relay.py status depende {self.gestion}"
        marcar = f"python3 scripts/relay.py status marcar {self.gestion}"
        self.assertIn(f"{depende} DEP-HIJO DEP-OTRA", aviso)
        self.assertIn(f"{marcar} DEP-HIJO dropped", aviso)
        self.assertLess(aviso.index(depende), aviso.index(marcar))

    def test_aviso_sin_deps_restantes_propone_guion(self):
        filas = [self._fila_av("DEP-HIJO", "depende: A-DESC",
                               "pending 2026-11-26"),
                 self._fila_av("A-DESC", "—", "dropped 2026-11-20 (porque)")]
        lanz = [{"ticket": "DEP-HIJO", "pm": "PM-tests", "motivo": None,
                 "files": ["scripts/x.py"]}]
        with patch.object(pr_watch, "oportunidades_lineas_quietas", return_value=([], [])), \
                patch.object(inbox, "send", return_value="M-1"):
            lineas, _flags = inbox._oportunidades(self.root, self.gestion, HOY,
                                                   None, {}, filas, {}, lanz)
        aviso = [ln for ln in lineas if "traba:" in ln][0]
        self.assertIn(f"python3 scripts/relay.py status depende {self.gestion} DEP-HIJO —", aviso)


if __name__ == "__main__":
    unittest.main()
