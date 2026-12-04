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
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: F401,F403 — aísla el candado global y el turno de suite
import sweep.sweep as barrido  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
from gate import gate_status  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from sweep import machine_sweep  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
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

class MinutosDespiertoTest(ReposoBase):
    def test_doble_reposo_60_de_pared_55_dormidos_dan_5_y_no_aviso(self):
        """Criterio 1: dos tramos de reposo se descuentan una sola vez cada uno."""
        desde = HOY - datetime.timedelta(minutes=60)
        fuente = _fuente((desde.timestamp() + 5 * SEG, desde.timestamp() + 40 * SEG),
                         (desde.timestamp() + 40 * SEG, desde.timestamp() + 60 * SEG))
        self.assertEqual(reposo.minutos_despierto(desde, HOY, fuente), 5.0)

    def test_sin_fuente_es_el_reloj_de_pared_de_hoy(self):
        """Criterio 2: sin fuente el resultado es exactamente el de siempre."""
        desde = HOY - datetime.timedelta(minutes=60)
        self.assertEqual(reposo.minutos_despierto(desde, HOY), 60.0)
        self.assertEqual(reposo.minutos_despierto(desde.timestamp(), HOY.timestamp()), 60.0)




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

    def setUp(self):
        super().setUp()
        # `leer()` recorta con el reloj de pared real: sin inyectarlo, el log
        # fijo de noviembre queda fuera de la ventana de 48 h de hoy.
        reloj = patch.object(reposo_macos.time, "time", return_value=HOY.timestamp())
        reloj.start()
        self.addCleanup(reloj.stop)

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
