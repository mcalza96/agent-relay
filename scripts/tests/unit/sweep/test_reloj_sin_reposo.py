"""RELOJ-SIN-REPOSO: cinco candados del despertar de la máquina.

Unitarios puros: reloj inyectado, archivos en tempdirs y dobles de los lectores
de procesos. El guard de `scripts/tests/__init__.py` revienta si algo lanza un
proceso real o duerme. Sin fuente de reposo, los relojes siguen siendo los de
pared: ningún test existente cambia de resultado.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: F401,F403 — aísla el candado global y el turno de suite
import barrido  # noqa: E402
import gate_cola  # noqa: E402
from gate import gate_status  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402
import umbrales  # noqa: E402
from core import reposo  # noqa: E402

HOY = datetime.datetime(2026, 11, 30, 19, 0, tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
SEG = 60
STATUS_HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")


def _fuente(*intervalos):
    """Puerto falso: devuelve los pares pedidos, sin importar la ventana."""
    return lambda desde, hasta: list(intervalos)


class ReposoBase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        self.epic = self.gestion / "epic-Q"
        self.epic.mkdir()
        (self.epic / "STATUS.md").write_text(
            "# STATUS Q\n\n" + STATUS_HEAD
            + "| QUIETO-1 quieto | pm/q | - | STOP: sin mover | - | - | 2026-11-30 |\n",
            encoding="utf-8")
        self.addCleanup(setattr, reposo, "FUENTE", reposo.FUENTE)
        reposo.FUENTE = None

    def filas(self):
        return [("epic-Q", "QUIETO-1", ["QUIETO-1", "pm/q", "-", "STOP: sin mover",
                                       "-", "-", "2026-11-30"])]


class MinutosDespiertoTest(ReposoBase):
    def test_doble_reposo_60_de_pared_55_dormidos_dan_5_y_no_aviso(self):
        """Criterio 1: dos tramos de reposo se descuentan una sola vez cada uno."""
        desde = HOY - datetime.timedelta(minutes=60)
        fuente = _fuente((desde.timestamp() + 5 * SEG, desde.timestamp() + 40 * SEG),
                         (desde.timestamp() + 40 * SEG, desde.timestamp() + 60 * SEG))
        self.assertEqual(reposo.minutos_despierto(desde, HOY, fuente), 5.0)

        reposo.FUENTE = fuente
        estado = {"vigilancia": {"QUIETO-1": {"epic": "epic-Q", "hash": "|".join(self.filas()[0][2]),
                                             "visto": desde.timestamp(), "po": False, "tecnica": False}},
                  "avisados": {}}
        enviados = []
        real = umbrales.leer
        with patch.object(inbox, "quieto_en_linea", return_value=""), \
                patch.object(inbox.ruteo, "enviar", side_effect=lambda *a, **k: enviados.append(a)), \
                patch.object(inbox.umbrales, "leer", side_effect=lambda root: dict(real(root), dp_stop_min=30)):
            lineas, flags = inbox._vigilancia(str(self.root), str(self.gestion), HOY, estado, self.filas())
        self.assertIn("quieto hace 5 min", lineas[0])
        self.assertEqual(enviados, [])
        self.assertEqual(flags, [])

    def test_sin_fuente_es_el_reloj_de_pared_de_hoy(self):
        """Criterio 2: sin fuente el resultado es exactamente el de siempre."""
        desde = HOY - datetime.timedelta(minutes=60)
        self.assertEqual(reposo.minutos_despierto(desde, HOY), 60.0)
        self.assertEqual(reposo.minutos_despierto(desde.timestamp(), HOY.timestamp()), 60.0)


class LineaVivaTest(ReposoBase):
    def test_linea_con_recibo_en_gate_no_se_propone_para_descartar(self):
        """Criterio 3: pedido vivo en la línea, aunque el tip sea viejo."""
        nombre = "l-demo"
        (self.root / ".lineas" / f"{nombre}.json").write_text(
            json.dumps({"linea": nombre, "branch": f"pm/{nombre}", "status": "open"}),
            encoding="utf-8")
        antiguo = (HOY - datetime.timedelta(days=6)).timestamp()
        os.utime(self.root / ".lineas" / f"{nombre}.json", (antiguo, antiguo))
        (self.root / ".lanzar" / "Q--PM-q--1.delivery").write_text(
            json.dumps({"id": "Q--PM-q--1", "ticket": "QUIETO-1", "linea": nombre,
                        "status": "en_gate"}), encoding="utf-8")

        def git_falso(project, *args):
            if args[:1] == ("branch",):
                return f"pm/{nombre}\n"
            if args[:3] == ("log", "-1", "--format=%ct"):
                return str(antiguo)
            if args[:1] == ("log",):
                return ""  # sin commits propios sobre main
            return None

        with patch.object(barrido, "_proyectos_con_lineas", return_value=[str(self.gestion)]), \
                patch.object(barrido, "_git", side_effect=git_falso), \
                patch.object(barrido.refmain, "sha", return_value="a" * 40), \
                patch.object(barrido, "launch_records", return_value=[]), \
                patch.object(barrido.inbox, "_linea_en_main", return_value=None), \
                patch.object(barrido.inbox, "_devs_corriendo", return_value={}), \
                patch.object(barrido, "_dias_quieta", return_value=5.0):
            restos = barrido.restos_de_lineas(str(self.root), str(self.gestion))
        self.assertEqual(restos, [])


class PrimeraPasadaTest(ReposoBase):
    def test_primera_pasada_tras_despertar_es_muda_y_la_siguiente_mide(self):
        """Criterio 4: se calla al despertar; se re-mide en la pasada siguiente."""
        desde = HOY - datetime.timedelta(minutes=40)
        reposo.FUENTE = _fuente(((HOY - datetime.timedelta(hours=3)).timestamp(),
                                 (HOY - datetime.timedelta(hours=2)).timestamp()))
        estado = {"vigilancia": {"QUIETO-1": {"epic": "epic-Q", "hash": "|".join(self.filas()[0][2]),
                                             "visto": desde.timestamp(), "po": False, "tecnica": False}},
                  "avisados": {}}
        inbox.write_request(str(self.root / inbox.ESTADO_CHECK), estado)
        enviados = []
        real = umbrales.leer
        parches = (
            patch.object(inbox, "_diagnostico_buzon", return_value=("buzon: ok", None)),
            patch.object(inbox.al_dueno, "escala", return_value=([], [])),
            patch.object(inbox.al_dueno, "alarma", return_value=([], [])),
            patch.object(inbox, "_filas_status", side_effect=lambda gestion: self.filas()),
            patch.object(inbox, "lanzables", return_value=[]),
            patch.object(inbox, "_sin_barrido", return_value=[]),
            patch.object(inbox, "quieto_en_linea", return_value=""),
            patch.object(pr_watch, "oportunidades_lineas_quietas", return_value=([], [])),
            patch.object(gate_cola, "seccion_check", return_value=([], [])),
            patch.object(inbox.ruteo, "enviar", side_effect=lambda *a, **k: enviados.append(a)),
            patch.object(inbox.umbrales, "leer", side_effect=lambda root: dict(
                real(root), dp_stop_min=30, dp_po_tecnica_min=60, dp_enjambre_min=60)),
        )
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

        lineas, flags = inbox.diagnostico(str(self.root), today=HOY)
        self.assertFalse(any("quieto hace" in l for l in lineas))
        self.assertEqual(enviados, [])
        self.assertEqual(flags, [])

        lineas, flags = inbox.diagnostico(str(self.root), today=HOY)
        self.assertTrue(any("quieto hace 40 min" in l for l in lineas))
        self.assertTrue(any("QUIETO-1" in t for _to, _clase, _sender, t, *_ in enviados))
        guardado = json.loads((self.root / inbox.ESTADO_CHECK).read_text(encoding="utf-8"))
        self.assertEqual(guardado["reposo"]["visto"], reposo.despertar_entre(
            HOY.timestamp() - 86400, HOY.timestamp()))

        antes = len(enviados)
        inbox.diagnostico(str(self.root), today=HOY)  # mismo hecho, tercera pasada
        self.assertEqual(len(enviados), antes)  # criterio 5: un aviso por hecho


class RelojGateTest(ReposoBase):
    def test_corriendo_hace_descuenta_el_reposo(self):
        """El reloj del gate mide 5 s de corrida, no 60 de pared."""
        inicio = HOY.timestamp() - 60
        fuente = _fuente((inicio + 5, inicio + 60))
        pedido = {"id": "G-1", "tipo": "entrega", "estado": "corriendo",
                  "encolado_ts": inicio, "inicio_ts": inicio}
        with patch.object(gate_cola, "_leer", return_value=[pedido]), \
                patch.object(gate_status.time, "time", return_value=HOY.timestamp()), \
                patch.object(reposo, "FUENTE", fuente):
            texto = gate_status.linea_estado(str(self.gestion), pedido)
        self.assertIn("corriendo hace 5 s", texto)
        self.assertNotIn("corriendo hace 60 s", texto)


if __name__ == "__main__":
    unittest.main()
