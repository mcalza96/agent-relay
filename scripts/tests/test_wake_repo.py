"""Split de test_wake.py por módulo de producción: tests movidos con texto idéntico."""
import datetime
import fcntl
import io
import json
import os
import plistlib
import sqlite3
import sys
import tempfile
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
from unittest import mock
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import sweep.sweep as barrido  # noqa: E402
import core.projects as proyectos  # noqa: E402
import types  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import cli.wake as wake  # noqa: E402
import wakeup.wake_loop as wake_nucleo
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

# El modulo puerto opencode (R2 M-432): plist vive ahi. Se obtiene por el
# loader cacheado de wake: un solo objeto en el proceso.
puerto_opencode = wake._puerto_mod()


@salta_en_rapido

@salta_en_rapido
class RepoTest(unittest.TestCase):
    """The CLI takes the repo and finds the mailbox; the repo of a moved mailbox is still the repo."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox"))

    def tearDown(self):
        self.tmp.cleanup()

    def test_mailbox_and_repo_follow_scrum_toml(self):
        # 2026-11-05: ORDEN-4 movió inbox/ a gestion/ y el barrido de launchd, con la ruta vieja,
        # recreó inbox/ en la raíz: nadie despertó y sus alarmas no las leyó nadie.
        with open(str(config_local(self.repo)), "w") as f:
            f.write('gestion = "gestion"\n')
        box = os.path.join(self.repo, "gestion", "inbox")
        self.assertEqual(wake_nucleo.mailbox_root(self.repo), box)
        self.assertEqual(wake_nucleo.mailbox_root(box), box)        # a mailbox path still works
        with self.assertRaises(SystemExit):
            wake_nucleo.repo_arg(box)                                # --sweep/--reap: only the repo
        self.assertEqual(wake_nucleo.repo_arg(self.repo), self.repo)

    def test_activos_counts_only_recent_sessions_of_the_repo(self):
        db_path = os.path.join(self.tmp.name, "oc.db")
        db = sqlite3.connect(db_path)
        db.execute("create table session_v2 (id text, title text, directory text, time_updated int,"
                   " time_busy int, time_idle int)")
        at = 1_000_000.0
        rows = [("s1", "dev en subcarpeta", os.path.join(self.repo, "gestion"), at - 60, 2, 1),
                ("s2", "PO", self.repo, at - 300, 1, 2),
                ("s3", "viejo", self.repo, at - 3600, 1, 2),
                ("s4", "otro proyecto", self.repo + "-otro", at - 10, 1, 2)]
        db.executemany("insert into session_v2 values (?,?,?,?,?,?)",
                       [(i, t, d, u * 1000, b, idle) for i, t, d, u, b, idle in rows])
        db.commit()
        db.close()
        lines = wake._activos(self.repo, 10, db_path=db_path, at=at)
        self.assertEqual([l.split()[-1] for l in lines], ["s1", "s2"])
        self.assertIn("busy", lines[0])
        self.assertIn("idle", lines[1])
        # 2026-11-05 13:06: the PO passed the gestion repo and read «nadie» as «the dev is idle».
        # A path where no session ever ran is an error, never an empty answer.
        with self.assertRaises(SystemExit):
            wake._activos(self.repo + "-gestion", 10, db_path=db_path, at=at)
        self.assertEqual(wake._activos(self.repo, 0.01, db_path=db_path, at=at), [])  # nobody now: ok
