"""Candado INTEGRAR-PUERTO: `_idle` pregunta el estado al adapter del harness de la entrada."""
import os
import shutil
import sqlite3
import sys
import tempfile
import types
import unittest
from contextlib import closing
from unittest.mock import patch

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import harness  # noqa: E402
from doble_ficticio import con_controles
from dw import nucleo  # noqa: E402


class IdlePuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        falso = con_controles(harness.cargar(nucleo.ADAPTERS, "ficticio")).crear(self.tmp)
        self.falso = falso
        self.sid = falso.lanzar({"buzon": "dev-T", "rol": "dev", "ticket": "T", "directorio": "/x", "prompt": "p"})
        modulo = types.SimpleNamespace(crear=lambda root: falso)
        patcher = patch.object(harness, "cargar", lambda _dir, nombre: modulo)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.entry = {"session": self.sid, "harness": "ficticio"}

    def test_ocupada_rechaza(self):
        self.falso._sesiones[self.sid]["ocupada"] = True
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            nucleo._idle(self.tmp, self.entry, "")

    def test_inactiva_y_muerta_pasan(self):
        self.assertIsNone(nucleo._idle(self.tmp, self.entry, ""))
        self.falso.terminar(self.sid)
        self.assertIsNone(nucleo._idle(self.tmp, self.entry, ""))

    def test_desconocida_solo_pasa_si_el_reap_la_proceso(self):
        entry = {"session": "otra", "harness": "ficticio"}
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            nucleo._idle(self.tmp, entry, "")
        os.makedirs(os.path.join(self.tmp, ".lanzar"))
        with open(os.path.join(self.tmp, ".lanzar", ".aviso-dev"), "w") as f:
            f.write("otra\n")
        nucleo._idle(self.tmp, entry, "")

    def test_adapter_sin_estado_nombra_el_harness(self):
        parcial = types.SimpleNamespace(crear=lambda root: harness.Harness(root, frozenset()))
        with patch.object(harness, "cargar", lambda _dir, nombre: parcial):
            with self.assertRaisesRegex(ValueError, "harness ficticio no informa"):
                nucleo._idle(self.tmp, self.entry, "")


class IdleAdaptersRealesTest(unittest.TestCase):
    def test_sid_codex_ausente_de_la_db_de_opencode_no_se_rechaza_por_eso(self):
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp, True)
        db = os.path.join(tmp, "o.db")
        with closing(sqlite3.connect(db)) as c, c:
            c.execute("create table session_v2(id text,time_busy int,time_idle int)")
        entry = {"session": "01a1feb2-d277-7870-8172-166b0dc35a09", "harness": "codex"}
        with patch.dict(os.environ, {"OPENCODE_DB": db, "CODEX_HOME": tmp}):
            self.assertIsNone(nucleo._idle(tmp, entry, db))  # codex: sin cola ni turno en curso -> inactiva
            with self.assertRaisesRegex(ValueError, "terminada/idle"):
                nucleo._idle(tmp, {"session": entry["session"]}, db)  # opencode: no la conoce


if __name__ == "__main__":
    unittest.main()
