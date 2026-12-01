"""RELOJ-SIN-REPOSO: candados del despertar de la máquina y del adaptador macOS.

Unitarios puros: reloj inyectado, archivos en tempdirs y dobles de los lectores
de procesos. El guard de `scripts/tests/__init__.py` revienta si algo lanza un
proceso real o duerme. Sin fuente de reposo, los relojes siguen siendo los de
pared: ningún test existente cambia de resultado.
"""
import contextlib
import datetime
import io
import json
import os
import subprocess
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
from sweep import lineas_vivas  # noqa: E402
from sweep import machine_sweep  # noqa: E402
import pr_watch  # noqa: E402
import umbrales  # noqa: E402
from core import projects  # noqa: E402
from core import reposo  # noqa: E402
from messaging import reposo_macos  # noqa: E402

HOY = datetime.datetime(2026, 11, 30, 19, 0, tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
SEG = 60
STATUS_HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")
# Log fijo con el formato real de `pmset -g log`: 17:00→19:00, dos horas dormido.
LOG_MACOS = (
    "2026-11-30 17:00:00 -0300 Sleep               \t"
    "Entering Sleep state due to 'Clamshell Sleep':TCPKeepAlive=active 7200 secs\n"
    "2026-11-30 19:00:00 -0300 Wake                \t"
    "Wake from Deep Idle [CDNVA] : due to lid SMC.OutboxNotEmpty\n"
)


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
        self.addCleanup(setattr, reposo_macos, "_MEMO", reposo_macos._MEMO)
        self.addCleanup(setattr, reposo_macos, "_RUTA_CACHE", reposo_macos._RUTA_CACHE)
        reposo.FUENTE = None
        reposo_macos._MEMO = None

    def filas(self):
        return [("epic-Q", "QUIETO-1", ["QUIETO-1", "pm/q", "-", "STOP: sin mover",
                                       "-", "-", "2026-11-30"])]

    def _parches_diagnostico(self, enviados, conf=None):
        """Aísla `diagnostico` de todo lo que no es el reloj de quietud."""
        if conf is None:
            conf = dict(umbrales.leer(self.root))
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
            patch.object(inbox.umbrales, "leer", side_effect=lambda root: dict(conf)),
        )
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        return conf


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
        inbox.write_request(str(self.root / inbox.ESTADO_CHECK), estado)
        enviados = []
        conf = self._parches_diagnostico(enviados)
        conf.update(dp_stop_min=30)

        inbox.diagnostico(str(self.root), today=HOY)  # vía pública: primera pasada, muda
        lineas, flags = inbox.diagnostico(str(self.root), today=HOY)
        self.assertIn("quieto hace 5 min", "\n".join(lineas))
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
                patch.object(lineas_vivas, "launch_records", return_value=[]), \
                patch.object(barrido.inbox, "_linea_en_main", return_value=None), \
                patch.object(barrido.inbox, "devs_corriendo", return_value={}), \
                patch.object(barrido, "_dias_quieta", return_value=5.0):
            restos = barrido.restos_de_lineas(str(self.root), str(self.gestion))
        self.assertEqual(restos, [])


class ModuloLineasVivasTest(ReposoBase):
    def test_linea_viva_y_clave_estable_viven_en_el_modulo_propio(self):
        """R7: la extracción conserva conducta y deja bajo tope a `sweep.py`."""
        self.assertEqual(
            lineas_vivas.clave_resto("linea l-demo sin commits propios sobre main desde hace 5 dias"),
            "linea:l-demo")
        self.assertEqual(
            lineas_vivas.clave_resto("rama huerfana pm/x en /repo (sin registro de linea)"),
            "rama:pm/x")
        (self.root / ".lanzar" / "Q--PM-q--1.delivery").write_text(
            json.dumps({"id": "Q--PM-q--1", "ticket": "QUIETO-1", "linea": "l-demo",
                        "status": "en_gate"}), encoding="utf-8")
        with patch.object(lineas_vivas.inbox, "devs_corriendo", return_value={}), \
                patch.object(lineas_vivas, "launch_records", return_value=[]):
            self.assertTrue(lineas_vivas.linea_con_pedido_vivo(str(self.root), "l-demo"))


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


class AvisoUnicoTest(ReposoBase):
    def test_hecho_que_desaparece_y_vuelve_no_avisa_dos_veces(self):
        """R3 punto 3: `candidatas or avisados.get(...)` conserva el hecho."""
        desde = HOY - datetime.timedelta(minutes=40)
        estado = {"vigilancia": {"QUIETO-1": {"epic": "epic-Q", "hash": "|".join(self.filas()[0][2]),
                                              "visto": desde.timestamp(), "po": False, "tecnica": False}},
                   "avisados": {}}
        inbox.write_request(str(self.root / inbox.ESTADO_CHECK), estado)
        enviados = []
        conf = self._parches_diagnostico(enviados)
        conf.update(dp_stop_min=30, dp_po_tecnica_min=60, dp_enjambre_min=60)

        inbox.diagnostico(str(self.root), today=HOY)
        self.assertEqual(len(enviados), 1)
        conf.update(dp_stop_min=1000, dp_po_tecnica_min=1000)  # pasada sin candidatas
        inbox.diagnostico(str(self.root), today=HOY)
        self.assertEqual(len(enviados), 1)
        conf.update(dp_stop_min=30, dp_po_tecnica_min=60)  # el hecho vuelve
        inbox.diagnostico(str(self.root), today=HOY)
        self.assertEqual(len(enviados), 1)


class FuenteMacOSTest(ReposoBase):
    def test_reposo_de_dos_horas_no_cuenta_como_quietud(self):
        """R3 punto 1: sobre un log fijo, dos horas dormidas no son quietud."""
        desde = datetime.datetime(2026, 11, 30, 17, 30,
                                  tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
        hasta = desde + datetime.timedelta(minutes=60)
        def leer_fijo():
            return reposo_macos.intervalos_de_log(LOG_MACOS)

        with patch.object(reposo_macos, "leer", side_effect=leer_fijo) as corrida:
            reposo_macos.instalar()
            self.assertIs(reposo.FUENTE, reposo_macos.fuente)
            self.assertEqual(reposo.minutos_despierto(desde, hasta), 0.0)
            self.assertEqual(corrida.call_count, 1)  # memo por pasada
            self.assertEqual(reposo.minutos_despierto(desde, hasta), 0.0)
            self.assertEqual(corrida.call_count, 1)
            reposo_macos.instalar()  # pasada nueva: vuelve a leer el registro
            reposo.minutos_despierto(desde, hasta)
            self.assertEqual(corrida.call_count, 2)

    def test_check_sin_aviso_de_quietud_bajo_el_reposo(self):
        """El reloj del `check` tampoco avisa si todo el rato estuvo dormido."""
        desde = datetime.datetime(2026, 11, 30, 17, 30,
                                  tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
        hoy = desde + datetime.timedelta(minutes=60)
        estado = {"vigilancia": {"QUIETO-1": {"epic": "epic-Q", "hash": "|".join(self.filas()[0][2]),
                                              "visto": desde.timestamp(), "po": False, "tecnica": False}},
                   "avisados": {}}
        inbox.write_request(str(self.root / inbox.ESTADO_CHECK), estado)
        enviados = []
        conf = self._parches_diagnostico(enviados)
        conf.update(dp_stop_min=30, dp_po_tecnica_min=60, dp_enjambre_min=60)
        with patch.object(reposo_macos, "leer", side_effect=lambda: reposo_macos.intervalos_de_log(LOG_MACOS)):
            reposo_macos.instalar()
            inbox.diagnostico(str(self.root), today=hoy)  # primera pasada: muda
            lineas, flags = inbox.diagnostico(str(self.root), today=hoy)
        self.assertTrue(any("quieto hace 0 min" in l for l in lineas))
        self.assertFalse(any("quieto hace 60 min" in l for l in lineas))
        self.assertEqual(enviados, [])
        self.assertEqual(flags, [])


class InstalacionEnProduccionTest(ReposoBase):
    def test_check_instala_la_fuente(self):
        """R3 punto 1: el `check` instala el adaptador antes de medir."""
        with patch.object(reposo_macos, "instalar") as instalar, \
                patch.object(inbox, "check", return_value=[]), \
                patch.object(inbox, "diagnostico", return_value=([], [])), \
                contextlib.redirect_stdout(io.StringIO()):
            codigo = inbox.main(["check", str(self.root), "--sin-barrido"])
        self.assertEqual(codigo, 0)
        instalar.assert_called_once_with()

    def test_barrido_instala_la_fuente_al_arrancar(self):
        """R3 punto 1: el barrido instala el adaptador al arrancar."""
        with patch.object(reposo_macos, "instalar") as instalar, \
                patch.object(machine_sweep, "barrer_maquina", return_value=[]), \
                contextlib.redirect_stdout(io.StringIO()):
            codigo = barrido.main([str(self.gestion)])
        self.assertEqual(codigo, 0)
        instalar.assert_called_once_with()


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


class WaketimeCacheTest(ReposoBase):
    """R5: `sysctl kern.waketime` decide cuándo se vuelve a correr `pmset`."""

    WAKETIME = "{ sec = 1796074742, usec = 245094 } Mon Nov 30 18:39:02 2026\n"
    LOG_VIEJO = (
        "2026-11-01 10:00:00 -0300 Sleep               \t"
        "Entering Sleep state due to 'Clamshell Sleep':TCPKeepAlive=active 3600 secs\n"
        "2026-11-01 11:00:00 -0300 Wake                \t"
        "Wake from Deep Idle [CDNVA] : due to lid SMC.OutboxNotEmpty\n"
    )

    def _correr(self, llamadas, falla_sysctl=False):
        def correr(argv, **_kwargs):
            if argv[0] == "sysctl":
                llamadas["sysctl"] += 1
                if falla_sysctl:
                    raise OSError("sysctl no disponible")
                return subprocess.CompletedProcess(argv, 0, self.WAKETIME, b"")
            if argv[0] == "pmset":
                llamadas["pmset"] += 1
                return subprocess.CompletedProcess(
                    argv, 0, self.LOG_VIEJO + LOG_MACOS, b"")
            raise AssertionError(f"proceso inesperado: {argv}")
        return correr

    def _ventana(self):
        desde = datetime.datetime(
            2026, 11, 30, 17, 30, tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
        return desde, desde + datetime.timedelta(minutes=60)

    def test_dos_pasadas_sin_despertar_no_corre_pmset_en_la_segunda(self):
        """R5 punto 4: con el mismo waketime, la segunda pasada no llama a `pmset`."""
        llamadas = {"sysctl": 0, "pmset": 0}
        desde, hasta = self._ventana()
        with patch.object(projects, "gestiones", return_value=[str(self.gestion)]), \
                patch.object(reposo_macos.subprocess, "run",
                             side_effect=self._correr(llamadas)):
            reposo_macos.instalar()  # pasada 1: sin JSON, corre pmset y lo guarda
            self.assertEqual(reposo.minutos_despierto(desde, hasta), 0.0)
            self.assertEqual(llamadas, {"sysctl": 1, "pmset": 1})

            guardado = json.loads(
                (self.gestion / ".sesiones" / "reposo.json").read_text(encoding="utf-8"))
            self.assertEqual(guardado["waketime"], "1796074742")
            self.assertEqual(len(guardado["intervalos"]), 1)  # el de 11-01 quedó fuera

            reposo_macos.instalar()  # pasada 2: mismo waketime
            self.assertEqual(reposo.minutos_despierto(desde, hasta), 0.0)
            self.assertEqual(llamadas["pmset"], 1)  # cero pmset en la segunda
            self.assertEqual(llamadas["sysctl"], 2)

    def test_sin_sysctl_corre_pmset_como_antes(self):
        """R5 punto 3: si falla `sysctl`, se cae a `pmset` como en R3."""
        llamadas = {"sysctl": 0, "pmset": 0}
        desde, hasta = self._ventana()
        with patch.object(projects, "gestiones", return_value=[str(self.gestion)]), \
                patch.object(reposo_macos.subprocess, "run",
                             side_effect=self._correr(llamadas, falla_sysctl=True)):
            reposo_macos.instalar()
            self.assertEqual(reposo.minutos_despierto(desde, hasta), 0.0)
            self.assertEqual(llamadas, {"sysctl": 1, "pmset": 1})
            self.assertFalse((self.gestion / ".sesiones" / "reposo.json").exists())


if __name__ == "__main__":
    unittest.main()
