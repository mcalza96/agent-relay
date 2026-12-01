"""QUIETO-DESDE-MEDIANOCHE: la quietud se mide desde la hora real de Updated.

Cuatro candados: `alta` escribe fecha y hora (y no cuenta como quieta antes del
cupo), una fecha de hoy sin hora no tiene edad, una fecha de ayer se mide desde
las 23:59, y una fecha-hora exacta se mide al minuto. Sin reescribir STATUS.
"""
import datetime
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import board.status as status  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core import reposo  # noqa: E402
from messaging import opportunities, watch  # noqa: E402
from messaging.store import FMT  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 30, 19, 54, tzinfo=TZ)
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
CUPO = 10


class QuietoDesdeMedianocheTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        # El reloj de pared, no el reposo real de la máquina: tras un despertar
        # (o a medianoche) la fuente instalada cambiaba el resultado del test.
        self.addCleanup(setattr, reposo, "FUENTE", reposo.FUENTE)
        reposo.FUENTE = None
        self.gestion = Path(tmp.name) / "gestion"
        (self.gestion / "inbox" / ".lanzar").mkdir(parents=True)
        self.epica = self.gestion / "epic-Q"
        (self.epica / "tickets").mkdir(parents=True)
        self.ruta = self.epica / "STATUS.md"
        self.ruta.write_text("# STATUS Q\n\n" + CABECERA, encoding="utf-8")
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)})
        env.start()
        self.addCleanup(env.stop)
        commit = mock.patch.object(status.gmod, "commitear", return_value="abc1234")
        commit.start()
        self.addCleanup(commit.stop)

    def ticket(self, nombre="T-1"):
        (self.epica / "tickets" / f"{nombre}.md").write_text(f"# {nombre}\n", encoding="utf-8")

    def fila(self, ticket, updated, estado="pending 2026-11-30"):
        with self.ruta.open("a", encoding="utf-8") as f:
            f.write(f"| {ticket} algo | q | — | {estado} | — | epic-Q/tickets/{ticket}.md | {updated} |\n")

    def celdas(self, ticket):
        for linea in self.ruta.read_text(encoding="utf-8").splitlines():
            c = [x.strip() for x in linea.strip().strip("|").split("|")]
            if c and c[0].startswith(ticket + " "):
                return c
        raise AssertionError(f"sin fila {ticket}")

    def cupo(self, hoy, ticket="T-1"):
        filas = [(str(self.ruta), ticket, self.celdas(ticket))]
        lanz = [{"ticket": ticket, "pm": "PM-q", "files": ["a.py"], "motivo": None}]
        with mock.patch.object(umbrales, "leer", return_value={"cupo_ocioso_min": CUPO}):
            return watch._cupo_ocioso(str(self.gestion / "inbox"), str(self.gestion),
                                      hoy, {}, lanz, filas)

    def test_alta_escribe_fecha_y_hora_y_no_es_queta_antes_del_cupo(self):
        self.ticket()
        with mock.patch.object(status, "_ahora", return_value=HOY.strftime(FMT)):
            status.alta(str(self.gestion), "T-1", "Algo", "PM-q")
        celdas = self.celdas("T-1")
        self.assertEqual(celdas[6], HOY.strftime(FMT))
        self.assertEqual(celdas[3], "pending 2026-11-30")
        self.assertLess(opportunities.edad_fila(celdas, HOY + datetime.timedelta(minutes=9)), CUPO)
        self.assertIn("ninguno", self.cupo(HOY + datetime.timedelta(minutes=9))[0][0])
        self.assertIn("T-1", self.cupo(HOY + datetime.timedelta(minutes=11))[2])

    def test_fecha_de_hoy_sin_hora_no_tiene_edad_ni_entra_al_cupo(self):
        self.fila("T-1", "2026-11-30")
        self.assertIsNone(opportunities.edad_fila(self.celdas("T-1"), HOY))
        self.assertIn("ninguno", self.cupo(HOY)[0][0])

    def test_fecha_de_ayer_se_mide_desde_las_2359(self):
        self.fila("T-1", "2026-11-29")
        edad = opportunities.edad_fila(self.celdas("T-1"), HOY)
        self.assertAlmostEqual(edad, 1195.0)
        self.assertLess(edad, 1200.0)  # no la cota superior de la medianoche

    def test_fecha_hora_exacta_se_mide_al_minuto(self):
        self.fila("T-1", (HOY - datetime.timedelta(minutes=10)).strftime(FMT))
        self.assertAlmostEqual(opportunities.edad_fila(self.celdas("T-1"), HOY), 10.0)
        self.assertIn("ninguno", self.cupo(HOY)[0][0])  # 10 no pasa el umbral estricto
        self.assertIn("T-1", self.cupo(HOY + datetime.timedelta(minutes=1))[2])


if __name__ == "__main__":
    unittest.main()
