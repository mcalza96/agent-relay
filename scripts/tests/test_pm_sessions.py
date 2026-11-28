from contextlib import closing
import os
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import sqlite3
import sys
import tempfile
from threading import Barrier
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "adapters" / "opencode"))
import wake


class PmSessionsFixture:
    """Fixture compartido sin metodos test: las clases TestCase lo mezclan.

    Antes `CheckoutPrincipalTest` heredaba de `PmSessionsTest` y discovery
    volvia a recoger sus 4 casos con la misma preparacion. Ahora ambas
    clases mezclan este fixture sin heredar casos entre si.
    """

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": "", "GESTION": ""})
        env.start()
        self.addCleanup(env.stop)
        base = Path(self.temp.name)
        self.app = base / "app"
        self.gestion = base / "app-gestion"
        for repo in (self.app, self.gestion):
            (repo / ".git").mkdir(parents=True)
        (self.app / ".scrum.toml").write_text(f'gestion = "{self.gestion}"\n')
        (self.gestion / "inbox").mkdir()
        self.root = str(self.gestion / "inbox")
        self.db = os.path.join(self.temp.name, "opencode.db")
        with closing(sqlite3.connect(self.db)) as db, db:
            db.execute("create table session_v2 (id text primary key, parent_id text, "
                       "directory text, time_archived int)")
        self.creations = []

    def create(self, sid, pm, directory=None):
        self.creations.append(sid)
        with closing(sqlite3.connect(self.db)) as db, db:
            db.execute("insert into session_v2 values (?, null, ?, null)",
                       (sid, str(directory or self.app)))

    def configure(self, **kwargs):
        kwargs.setdefault("create", self.create)
        kwargs.setdefault("candidates", lambda *_: [])
        kwargs.setdefault("busy", lambda *_: False)
        with closing(sqlite3.connect(self.db)) as db, db:
            return wake._registro().configure(db, self.root, "PM-ranking", **kwargs)

class PmSessionsTest(PmSessionsFixture, unittest.TestCase):
    def test_simultaneous_alta_creates_one_session(self):
        both = Barrier(2)

        def alta():
            both.wait()
            return self.configure()

        with ThreadPoolExecutor(max_workers=2) as pool:
            results = [pool.submit(alta), pool.submit(alta)]
            ids = [result.result() for result in results]
        self.assertEqual(len(self.creations), 1)
        self.assertEqual(ids, [self.creations[0], self.creations[0]])

    def test_retry_after_interrupted_creation_recovers_the_reserved_id(self):
        def interrupted(sid, pm):
            self.create(sid, pm)
            raise RuntimeError("respuesta perdida después de crear")

        with self.assertRaisesRegex(RuntimeError, "respuesta perdida"):
            self.configure(create=interrupted)
        self.assertEqual(self.configure(), self.creations[0])
        self.assertEqual(len(self.creations), 1)

    def test_retry_after_interrupted_replacement_keeps_its_reserved_id(self):
        original = self.configure()

        def interrupted(sid, pm):
            self.create(sid, pm)
            raise RuntimeError("respuesta perdida después de crear")

        with self.assertRaisesRegex(RuntimeError, "respuesta perdida"):
            self.configure(replace=original, create=interrupted)
        self.assertEqual(self.configure(replace=original), self.creations[-1])
        self.assertEqual(len(self.creations), 2)

    def test_alta_requires_an_explicit_choice_if_readers_already_exist(self):
        self.create("ses_original", "PM-ranking")
        self.create("ses_duplicate", "PM-ranking")
        readers = lambda *_: ["ses_duplicate", "ses_original"]
        with self.assertRaisesRegex(ValueError, "hay sesiones existentes"):
            self.configure(candidates=readers)
        self.assertEqual(self.configure(adopt="ses_original", candidates=readers), "ses_original")
        with self.assertRaisesRegex(ValueError, "ya tiene ses_original"):
            self.configure(adopt="ses_duplicate", candidates=readers)
        with self.assertRaisesRegex(ValueError, "todavía está ocupada"):
            self.configure(adopt="ses_duplicate", replace="ses_original", candidates=readers,
                           busy=lambda *_: True)
        self.assertEqual(self.configure(adopt="ses_duplicate", replace="ses_original", candidates=readers),
                         "ses_duplicate")


class CheckoutPrincipalTest(PmSessionsFixture, unittest.TestCase):
    """Candado 2026-11-13: PM-nucleo vivía en portafolio-gestion y el dueño no lo veía."""

    def test_no_adopta_una_sesion_de_la_carpeta_de_gestion(self):
        self.create("ses_gestion", "PM-ranking", directory=self.gestion)
        readers = lambda *_: ["ses_gestion"]
        with self.assertRaisesRegex(ValueError, "checkout principal"):
            self.configure(adopt="ses_gestion", candidates=readers)

    def test_registrada_en_gestion_queda_bloqueada_y_se_releva(self):
        self.create("ses_gestion", "PM-ranking", directory=self.gestion)
        wake._registro().save(self.root, {"PM-ranking": {"id": "ses_gestion"}})
        with closing(sqlite3.connect(self.db)) as db:
            self.assertIsNone(wake._registro().current(db, self.root, "PM-ranking"))
        with self.assertRaisesRegex(ValueError, "checkout principal"):
            self.configure()
        nueva = self.configure(replace="ses_gestion")
        self.assertNotEqual(nueva, "ses_gestion")
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(wake._registro().current(db, self.root, "PM-ranking"), nueva)

    def test_lectoras_fuera_del_checkout_no_impiden_el_alta(self):
        self.create("ses_gestion", "PM-ranking", directory=self.gestion)
        sid = self.configure(candidates=lambda *_: ["ses_gestion"])
        self.assertIn(sid, self.creations[1:])

    def test_home_exige_checkout_que_declara_este_buzon(self):
        home = wake._registro().home
        self.assertTrue(home(str(self.app), self.root))
        self.assertFalse(home(str(self.gestion), self.root))  # no declara su gestión
        otro = Path(self.temp.name) / "otro"
        (otro / ".git").mkdir(parents=True)
        (otro / ".scrum.toml").write_text('gestion = "/en/otra/parte"\n')
        self.assertFalse(home(str(otro), self.root))
        self.assertFalse(home(None, self.root))


class RelevoDejaLineaTest(PmSessionsFixture, unittest.TestCase):
    """SESION-RELEVADA (2026-11-20): el relevo deja en `.wakes.log` el ID
    anterior y el nuevo."""

    def test_relevo_anota_anterior_y_nuevo_solo_al_reemplazar(self):
        original = self.configure()
        self.assertFalse(os.path.exists(os.path.join(self.root, ".wakes.log")))
        nueva = self.configure(replace=original)
        self.assertNotEqual(nueva, original)
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            lineas = f.read().strip().split("\n")
        self.assertEqual(len(lineas), 1, lineas)
        self.assertIn("relevo", lineas[0])
        self.assertIn(original, lineas[0])
        self.assertIn(nueva, lineas[0])


class SinInterruptorPorProyectoTest(unittest.TestCase):
    """El registro rige en todo inbox: actualizar la skill lo activa en todos los proyectos."""

    def test_no_hay_interruptor(self):
        self.assertFalse(hasattr(wake._registro(), "enabled"))
        guard = Path(__file__).resolve().parents[2] / "adapters" / "lib" / "shell_guard.js"
        self.assertNotIn(".pm-sessions.json", guard.read_text(encoding="utf-8"))
