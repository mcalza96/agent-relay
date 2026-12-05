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

# El modulo puerto opencode (R2 M-432): plist vive ahi. Se obtiene por el
# loader cacheado de wake: un solo objeto en el proceso.
puerto_opencode = wake._puerto_mod()


class ReapJobTest(unittest.TestCase):
    """EJEC-0G: --reap no avisa con un job en segundo plano pendiente; con el job colgado
    más allá del tope sí (con el motivo en el aviso); el dev terminado de verdad avisa igual."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
            " time_busy int, time_idle int, time_created int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.now = int(time.time() * 1000)

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def dev(self, sid, idle_ms_ago=30_000, outcome="succeeded", pm="PM-ejecutable", ticket="EJEC-0G"):
        self.db.execute("insert into session_v2 (id, parent_id, directory, time_archived,"
                        " time_busy, time_idle, time_created, title) values (?,?,?,null,?,?,?,?)",
                        (sid, "ses_pm", self.project, 1, self.now - idle_ms_ago,
                         self.now, f"dev {ticket}"))
        self.db.execute("insert into session_message values (?,'user',?,?)",
                        (sid, self.now - 3_600_000, json.dumps({"text": f"TO: dev {ticket}. Haz el fix."})))
        self.db.execute("insert into session_message values (?,'idle',?,?)",
                        (sid, self.now - idle_ms_ago, json.dumps({"outcome": outcome})))
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")
        self.db.commit()

    def launch(self, sid, job, ms_ago):
        tool = {"type": "tool", "name": "shell",
                "state": {"status": "running",
                          "input": {"command": "python3 -m unittest discover -s scripts/tests"},
                          "metadata": {"shellID": job, "pid": 123},
                          "content": [{"type": "text",
                                       "text": f"Command moved to the background (shell ID: {job})."}]}}
        self.db.execute("insert into session_message values (?,'assistant',?,?)",
                        (sid, self.now - ms_ago, json.dumps({"content": [tool]})))
        self.db.commit()

    def close(self, sid, job, ms_ago, state="completed"):
        self.db.execute("insert into session_message values (?,'synthetic',?,?)",
                        (sid, self.now - ms_ago,
                         json.dumps({"metadata": {"source": "shell", "shellID": job, "jobID": job,
                                                  "state": state}})))
        self.db.commit()

    def avisos(self, pm="PM-ejecutable"):
        return [m.text for m in inbox.messages(self.root, pm)]

    def marcado(self):
        try:
            with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), encoding="utf-8") as f:
                return {line.strip() for line in f if line.strip()}
        except FileNotFoundError:
            return set()

    def reap(self):
        # db_path se liga en el def de detectar_terminados a la base real: pasar la del test.
        # Ruta común: el sweep como respaldo corre el mismo paso del núcleo que el --reap.
        return wake._detectar_terminados(self.project, wake.DB)

    def test_job_pendiente_fresco_no_avisa_ni_marca(self):
        self.dev("ses_dev")
        self.launch("ses_dev", "sh_aaa", 60_000)
        self.assertEqual(self.reap(), [])
        self.assertEqual(self.avisos(), [])
        self.assertNotIn("ses_dev", self.marcado())

    def test_job_cerrado_si_avisa(self):
        self.dev("ses_dev")
        self.launch("ses_dev", "sh_aaa", 120_000)
        self.close("ses_dev", "sh_aaa", 60_000)
        self.assertEqual(len(self.reap()), 1)
        self.assertIn("EJEC-0G terminó sin entregar", self.avisos()[0])
        self.assertNotIn("colgado", self.avisos()[0])

    def test_job_colgado_mas_alla_del_tope_si_avisa_con_motivo(self):
        self.dev("ses_dev")
        self.launch("ses_dev", "sh_aaa", 31 * 60_000)
        self.assertEqual(len(self.reap()), 1)
        self.assertIn("sh_aaa", self.avisos()[0])
        self.assertIn("colgado", self.avisos()[0])

    def test_dev_terminado_de_verdad_sigue_avisando(self):
        self.dev("ses_dev")
        self.assertEqual(len(self.reap()), 1)
        self.assertIn("EJEC-0G terminó sin entregar", self.avisos()[0])

    def test_reap_filtra_ventana_y_registro_antes_de_consultar_outcome(self):
        self.dev("ses_reciente")
        self.dev("ses_vieja", idle_ms_ago=31 * 60_000)
        # Sesión reciente de otro repo: existe en SQLite, pero no en el log de este inbox.
        self.db.execute("insert into session_v2 values ('ses_otro_repo','ses_pm','/otro',null,1,?,?,'dev EJEC-0G')",
                        (self.now - 30_000, self.now))
        self.db.execute("insert into session_message values ('ses_otro_repo','idle',?,?)",
                        (self.now - 30_000, json.dumps({"outcome": "succeeded"})))
        self.db.commit()

        # Filtros del adapter antes de consultar evidencia por sesion: la ruta
        # comun solo trae metadata y registro; el espionaje cae en el punto de
        # consulta por sesion del adapter (trabajo pendiente por sid).
        puerto_mod = wake._puerto_mod()
        with mock.patch.object(puerto_mod.Opencode, "trabajo_pendiente",
                               wraps=puerto_mod.Opencode.trabajo_pendiente) as pendiente:
            self.assertEqual(len(self.reap()), 1)
            consultados = [call.args[0] for call in pendiente.call_args_list]
            # Solo la reciente: vieja y ajena se filtran por ventana y registro
            # antes de consultar historial. El núcleo la vuelve a leer para el
            # motivo colgado del aviso.
            self.assertEqual(set(consultados), {"ses_reciente"}, consultados)
        self.assertIn("EJEC-0G terminó sin entregar", self.avisos()[0])

    def test_reap_sin_registro_no_consulta_outcome_ni_adivina_pertenencia(self):
        self.db.execute("insert into session_v2 values ('ses_sin_registro','ses_pm',?,null,1,?,?,'dev EJEC-0G')",
                        (self.project, self.now - 30_000, self.now))
        self.db.execute("insert into session_message values ('ses_sin_registro','idle',?,?)",
                        (self.now - 30_000, json.dumps({"outcome": "succeeded"})))
        self.db.commit()

        puerto_mod = wake._puerto_mod()
        with mock.patch.object(puerto_mod.Opencode, "trabajo_pendiente",
                               wraps=puerto_mod.Opencode.trabajo_pendiente) as pendiente:
            self.assertEqual(self.reap(), [])
            pendiente.assert_not_called()
        self.assertEqual(self.avisos(), [])

    def test_reap_repetido_no_duplica_aviso(self):
        self.dev("ses_dev")
        self.assertEqual(len(self.reap()), 1)
        self.assertEqual(self.reap(), [])
        self.assertEqual(len(self.avisos()), 1)


# --- absorbido desde test_cal27_reap.py (tests y asserts intactos) ---

import json
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
import time

# skill paths
SKILL_SCRIPTS = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
SKILL_ADAPTER = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../adapters/opencode"))
sys.path.insert(0, SKILL_SCRIPTS)
sys.path.insert(0, SKILL_ADAPTER)
import messaging.mailbox as inbox  # noqa: E402
import cli.wake as wake  # noqa: E402


@salta_en_rapido
class ReapFinishedTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root, exist_ok=True)
        os.makedirs(os.path.join(self.project, "epic-calidad"), exist_ok=True)
        # dummy STATUS with one reported line for CAL-77
        self.status_path = os.path.join(self.project, "epic-calidad", "STATUS.md")
        with open(self.status_path, "w", encoding="utf-8") as f:
            f.write("| Ticket | State |\n|---|---|\n| CAL-77 | reported |\n")
        # another epic
        os.makedirs(os.path.join(self.project, "epic-grupos"), exist_ok=True)
        with open(os.path.join(self.project, "epic-grupos", "STATUS-FASE2.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | State |\n|---|---|\n")
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        wake.DB = self.db_path
        self.db = sqlite3.connect(self.db_path)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text, time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);"
        )
        self.db.commit()

    def tearDown(self):
        try:
            self.db.close()
        except Exception:
            pass
        self.tmp.cleanup()

    def add_session(self, sid, title="dev CAL-27", parent="ses_parent", busy=None, idle=None, to="PM-calidad", outcome="succeeded", with_commit=True, with_send=False, lanzado=True):
        # session_v2 row: a dev that just finished (real epoch ms, so RECENT_MS applies)
        if lanzado:  # lanzar.py anota cada dev en el log de su buzón; sin esa línea no es de este proyecto
            os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
            with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
                f.write(json.dumps({"session": sid, "pm": "PM-calidad", "project": self.project}) + "\n")
        idle = int(time.time() * 1000) if idle is None else idle
        busy = idle - 60_000 if busy is None else busy
        self.db.execute(
            "insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
            (sid, parent, title, self.project, None, busy, idle, int(time.time()*1000)),
        )
        # first user prompt
        if to:
            self.db.execute(
                "insert into session_message values (?,?,?,?)",
                (sid, "user", 1, json.dumps({"text": f"TO: dev {title.split()[-1] if 'dev' in title.lower() else 'CAL-27'} prompt"})),
            )
            # ensure TO: dev <ticket> for ticket fallback if needed
            # also add explicit TO: PM-calidad? not needed
        # idle outcome
        self.db.execute(
            "insert into session_message values (?,?,?,?)",
            (sid, "idle", 10, json.dumps({"outcome": outcome})),
        )
        if with_commit:
            tool = {"type": "tool", "state": {"input": {"command": "git commit -m 'fix'"}, "content": [{"type": "text", "text": "commit abc1234 done"}]}}
            self.db.execute(
                "insert into session_message values (?,?,?,?)",
                (sid, "assistant", 5, json.dumps({"content": [tool]})),
            )
            # also add a message containing sha 47f66777
            self.db.execute(
                "insert into session_message values (?,?,?,?)",
                (sid, "assistant", 6, json.dumps({"content": [{"type": "tool", "state": {"input": {"command": "git commit -m 'x'"}, "content": [{"type": "text", "text": " [main 47f66777] foo"}]}}]})),
            )
        if with_send:
            tool2 = {"type": "tool", "state": {"input": {"command": "inbox.py send --to PM-calidad --from dev inbox 'reporte'"}}}
            self.db.execute(
                "insert into session_message values (?,?,?,?)",
                (sid, "assistant", 7, json.dumps({"content": [tool2]})),
            )
        self.db.commit()

    def test_sesion_succeeded_sin_aviso_genera_uno(self):
        self.add_session("ses_dev1", title="dev CAL-27", parent="ses_parent")
        # ensure parent has addressee PM-calidad for pm resolution
        self.db.execute("insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
                        ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, 1))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        self.db.commit()
        before = inbox.messages(self.root, "PM-calidad")
        self.assertEqual(len(before), 0)
        out = wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 1)
        msgs = inbox.messages(self.root, "PM-calidad")
        # should have one aviso from lanzador
        self.assertEqual(len([m for m in msgs if m.sender == "lanzador"]), 1)
        txt = msgs[0].text
        self.assertIn("CAL-27", txt)
        self.assertIn("ses_dev1", txt)
        self.assertIn("47f66777", txt)
        self.assertIn("reported", txt.lower())

    def test_segunda_llamada_no_duplica(self):
        self.add_session("ses_dev_dup", title="dev CAL-28", parent="ses_parent")
        self.db.execute("insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
                        ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, 1))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        self.db.commit()
        wake._detectar_terminados(self.project, self.db_path)
        wake._detectar_terminados(self.project, self.db_path)
        msgs = inbox.messages(self.root, "PM-calidad")
        self.assertEqual(len([m for m in msgs if "ses_dev_dup" in m.text]), 1)
        aviso = os.path.join(self.root, ".lanzar", ".aviso-dev")
        with open(aviso, encoding="utf-8") as f:
            lines = [l.strip() for l in f if l.strip()]
        self.assertEqual(lines.count("ses_dev_dup"), 1)

    def test_no_edita_status_mtime(self):
        self.add_session("ses_dev_mtime", title="dev CAL-27", parent="ses_parent")
        self.db.execute("insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
                        ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, 1))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        self.db.commit()
        mt_before = os.path.getmtime(self.status_path)
        time.sleep(0.01)
        wake._detectar_terminados(self.project, self.db_path)
        mt_after = os.path.getmtime(self.status_path)
        self.assertEqual(mt_before, mt_after)
        # also STATUS-FASE2
        p2 = os.path.join(self.project, "epic-grupos", "STATUS-FASE2.md")
        mt2_before = os.path.getmtime(p2)
        wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(mt2_before, os.path.getmtime(p2))

    def test_con_send_previo_no_avisa(self):
        self.add_session("ses_dev_send", title="dev CAL-27", parent="ses_parent", with_send=True)
        self.db.execute("insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
                        ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, 1))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        self.db.commit()
        out = wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 0)
        msgs = inbox.messages(self.root, "PM-calidad")
        self.assertEqual(len(msgs), 0)

    def test_sweep_no_cuenta_para_cap_y_respeta_existente(self):
        # also verify sweep calls detectar_terminados
        self.add_session("ses_dev_sweep", title="dev CAL-29", parent="ses_parent")
        self.db.execute("insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
                        ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, 1))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        # need a PM session for sweep nudging? not needed for this test
        self.db.execute("insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
                        ("ses_pm", None, "PM-calidad", self.project, None, 1, 2, int(time.time()*1000 - 30*60*1000)))
        cmd = f"inbox.py read {self.root} PM-calidad"
        tool_pm = {"type": "tool", "state": {"input": {"command": cmd}, "content": [{"type": "text", "text": "ok"}]}}
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_pm", "assistant", 1, json.dumps({"content": [tool_pm]})))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_pm", "user", 0, json.dumps({"text": "TO: PM-calidad"})))
        self.db.commit()
        # inbox PM has a file so mailboxes includes it
        inbox.send(self.root, "PM-calidad", "PO", '[aviso] hola')
        done = wake._sweep(self.project, now=time.time(), send=lambda sid, text: None)
        # reap should be in done
        self.assertTrue(any("ses_dev_sweep" in d for d in done))
        # sweep nudge may have happened but reap is separate
        msgs = inbox.messages(self.root, "PM-calidad")
        # one from lanzador plus one from PO
        self.assertTrue(any(m.sender == "lanzador" and "ses_dev_sweep" in m.text for m in msgs))

    def test_sin_log_propio_no_reclama_devs_de_otro_proyecto(self):
        # 2026-11-18: agent-relay recién creado (sin .lanzar/log) avisó por dos devs de costos.
        self.add_session("ses_ajeno", lanzado=False)
        self.assertEqual(wake._detectar_terminados(self.project, self.db_path), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, ".lanzar", ".aviso-dev")))


if __name__ == "__main__":
    unittest.main()


# --- absorbido desde test_cal29_done.py (tests y asserts intactos) ---

import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import messaging.mailbox as inbox  # noqa: E402
from worktree.state import lanzar_modulo  # noqa: E402
lanzar = lanzar_modulo()  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import cli.wake as wake  # noqa: E402
import worktree_fixture
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


@salta_en_rapido
class Cal29VerificaDoneTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root, exist_ok=True)
        worktree_fixture.registrar_pms(self.root, 'PM-calidad', 'PM-test', 'PM-a')
        os.makedirs(os.path.join(self.project, "epic-calidad"), exist_ok=True)
        worktree_fixture.init_desde_plantilla(self.project)
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        wake.DB = self.db_path
        lanzar.DB = self.db_path
        self.db = sqlite3.connect(self.db_path)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text, time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);"
        )
        self.db.commit()
        # helper to add parent PM session for resolve
        self.db.execute(
            "insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
            ("ses_parent", None, "PM-calidad", self.project, None, 1, 2, int(time.time()*1000)),
        )
        self.db.execute(
            "insert into session_message values (?,?,?,?)",
            ("ses_parent", "user", 0, json.dumps({"text": "TO: PM-calidad"})),
        )
        self.db.commit()

    def tearDown(self):
        try:
            self.db.close()
        except Exception:
            pass
        worktree_fixture.cleanup(self.project)
        self.tmp.cleanup()

    def add_dev(self, sid, ticket="CAL-29", parent="ses_parent", outcome="succeeded", with_send=False, busy=1, idle=None, title=None):
        if idle is None:
            idle = int(time.time()*1000)
        if title is None:
            title = f"dev {ticket}"
        self.db.execute(
            "insert into session_v2 (id, parent_id, title, directory, time_archived, time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
            (sid, parent, title, self.project, None, busy, idle, int(time.time()*1000)),
        )
        self.db.execute(
            "insert into session_message values (?,?,?,?)",
            (sid, "user", 1, json.dumps({"text": f"TO: dev {ticket} prompt"})),
        )
        self.db.execute(
            "insert into session_message values (?,?,?,?)",
            (sid, "idle", 10, json.dumps({"outcome": outcome})),
        )
        if with_send:
            tool = {"type": "tool", "state": {"input": {"command": "inbox.py send --to PM-calidad --from dev inbox 'reporte'"}}}
            self.db.execute(
                "insert into session_message values (?,?,?,?)",
                (sid, "assistant", 5, json.dumps({"content": [tool]})),
            )
        self.db.commit()

    def write_log(self, sid, ticket="CAL-29", pm="PM-calidad", expected=None):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        lp = os.path.join(self.root, ".lanzar", "log")
        entry = {"ts": "2026-11-03T19:00:00-03:00", "pm": pm, "ticket": ticket, "session": sid, "prompt": "/tmp/prompt.md", "from": pm, "id": f"{ticket}--{pm}--x"}
        if expected:
            entry["expected"] = expected
        with open(lp, "a", encoding="utf-8") as f:
            f.write(json.dumps(entry, ensure_ascii=False) + "\n")

    def test_reap_en_seco_no_avisa_ni_escribe_aunque_haya_dev_terminado(self):
        self.add_dev("ses_done", ticket="CAL-90")
        self.write_log("ses_done", ticket="CAL-90")
        script = os.path.join(HERE, "../../adapters/opencode/wake.py")
        result = subprocess.run([sys.executable, script, "--reap", self.project, "--en-seco"],
                                env={**os.environ, "OPENCODE_DB": self.db_path},
                                capture_output=True, text=True, check=True)
        self.assertIn("reap en seco", result.stdout)
        self.assertEqual(inbox.messages(self.root, "PM-calidad"), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, ".lanzar", ".aviso-dev")))
        self.assertFalse(os.path.exists(os.path.join(self.root, ".wakes.log")))

    # CAL-29 candado 1: succeeded sin reporte ni artefacto no cierra fila (no cuenta)
    def test_succeeded_sin_evidencia_no_cierra_fila(self):
        self.add_dev("ses_no_evid", ticket="CAL-90")
        self.write_log("ses_no_evid", ticket="CAL-90")
        # sin reported, sin archivo, sin send -> no evidencia
        has = wake._has_delivery_evidence(self.db, "ses_no_evid", "CAL-90", self.project, self.root)
        self.assertFalse(has, "sin evidencia no debe contar como éxito (CAL-29)")
        # reap debe avisar "terminó sin entregar" y no marcar como done
        out = wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 1)
        self.assertIn("terminó sin entregar", inbox.messages(self.root, "PM-calidad")[0].text)

    # Dueño 2026-11-04 («ok, hagamos esto»): el PM no depende de que el dev le escriba. Un dev
    # que entregó (fila en reported) sin avisarle genera un [encargo] al PM, distinto de
    # «terminó sin entregar». Antes (CAL-29) este caso no avisaba y el PM no se enteraba.
    def test_entrego_sin_avisar_le_avisa_al_pm(self):
        with open(os.path.join(self.project, "epic-calidad", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Estado |\n| CAL-91 | reported |\n")
        self.add_dev("ses_con_report", ticket="CAL-91")
        self.write_log("ses_con_report", ticket="CAL-91")
        self.assertTrue(wake._has_delivery_evidence(self.db, "ses_con_report", "CAL-91", self.project, self.root))
        out = wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 1)
        text = inbox.messages(self.root, "PM-calidad")[0].text
        self.assertTrue(text.startswith("[encargo] CAL-91 terminó y entregó sin avisarte"), text)
        self.assertIn("reported: sí", text)

    # Un artefacto (expected del log) también es entrega: aviso «entregó sin avisarte».
    def test_artefacto_sin_avisar_le_avisa_al_pm(self):
        os.makedirs(os.path.join(self.project, "epic-calidad", "reports"), exist_ok=True)
        with open(os.path.join(self.project, "epic-calidad", "reports", "CAL-92.md"), "w", encoding="utf-8") as f:
            f.write("# CAL-92 reporte\n")
        self.add_dev("ses_con_file", ticket="CAL-92")
        self.write_log("ses_con_file", ticket="CAL-92", expected="epic-calidad/reports/CAL-92.md")
        self.assertTrue(wake._has_delivery_evidence(self.db, "ses_con_file", "CAL-92", self.project, self.root))
        self.assertEqual(len(wake._detectar_terminados(self.project, self.db_path)), 1)
        self.assertIn("entregó sin avisarte", inbox.messages(self.root, "PM-calidad")[0].text)

    # El dev que sí le escribió a su PM no genera aviso (el PM ya despertó con su mensaje).
    def test_dev_que_avisa_a_su_pm_no_genera_aviso(self):
        self.add_dev("ses_avisa", ticket="CAL-96", with_send=True)
        self.write_log("ses_avisa", ticket="CAL-96")
        self.assertEqual(wake._detectar_terminados(self.project, self.db_path), [])
        self.assertEqual(inbox.messages(self.root, "PM-calidad"), [])

    # Leer un archivo que menciona `inbox.py send` no es avisar: cuenta solo el comando corrido,
    # y dirigido al PM. Caso real 2026-11-04: GATE-PM-auditoria y SIM-102 contaban como avisados.
    def test_mencionar_inbox_send_no_es_avisar(self):
        self.add_dev("ses_lee", ticket="CAL-97")
        self.write_log("ses_lee", ticket="CAL-97")
        lee = {"type": "tool", "state": {"input": {"command": "cat templates/PROMPT.md"},
               "content": [{"type": "text", "text": "inbox.py send --to <PM> --from dev-<ID>"}]}}
        otro = {"type": "tool", "state": {"input": {"command": "inbox.py send --to PO --from dev x 'y'"}}}
        for i, part in enumerate((lee, otro)):
            self.db.execute("insert into session_message values (?,?,?,?)",
                            ("ses_lee", "assistant", 20 + i, json.dumps({"content": [part]})))
        self.db.commit()
        self.assertTrue(wake._has_inbox_send(self.db, "ses_lee"))
        self.assertFalse(wake._has_inbox_send(self.db, "ses_lee", "PM-calidad"))
        self.assertEqual(len(wake._detectar_terminados(self.project, self.db_path)), 1)

    # Lo que terminó antes de la ventana (umbrales.recent_ms) no se avisa como novedad (evita el aluvión del deploy).
    def test_entrega_vieja_no_se_avisa(self):
        with open(os.path.join(self.project, "epic-calidad", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Estado |\n| CAL-98 | reported |\n")
        self.add_dev("ses_vieja", ticket="CAL-98", idle=int(time.time() * 1000) - umbrales.POR_DEFECTO["recent_ms"] - 60_000)
        self.write_log("ses_vieja", ticket="CAL-98")
        self.assertEqual(wake._detectar_terminados(self.project, self.db_path), [])
        self.assertEqual(wake._detectar_terminados(self.project, self.db_path), [])  # sigue fuera de ventana

    # CAL-29 candado 3: barrido no avisa por sesiones fuera de ventana
    def test_barrido_no_avisa_fuera_ventana(self):
        old_idle = int(time.time()*1000) - 25*3600*1000  # 25h atrás
        self.add_dev("ses_old", ticket="CAL-93", idle=old_idle)
        self.write_log("ses_old", ticket="CAL-93")
        out = wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 0, "sesión fuera de ventana 24h no debe avisar")
        self.assertEqual(len(inbox.messages(self.root, "PM-calidad")), 0)

    # CAL-29 candado 3: barrido no avisa por sesiones fuera de lanzar/log
    def test_barrido_no_avisa_fuera_log(self):
        self.add_dev("ses_fuera_log", ticket="CAL-94")
        # no escribo log para este sid — está fuera de lanzar/log
        # escribo otro log para que exista log no vacío
        self.write_log("ses_otro", ticket="CAL-99")
        out = wake._detectar_terminados(self.project, self.db_path)
        # solo ses_otro no existe como dev, entonces nada
        self.assertEqual(len(out), 0)
        self.assertEqual(len(inbox.messages(self.root, "PM-calidad")), 0)

    # CAL-29 candado: lanzar registra entrega esperada sin bloquear
    def test_lanzar_registra_expected(self):
        os.makedirs(os.path.join(self.project, "epic-calidad", "prompts"), exist_ok=True)
        prompt = os.path.join(self.project, "epic-calidad", "prompts", "CAL-95.md")
        with open(prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev CAL-95\ntarea")
        qid = inbox.lanzar(self.root, "PM-calidad", "CAL-95", prompt, project=self.project)
        # verifica que el json en cola tiene expected
        import glob
        qfiles = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        self.assertEqual(len(qfiles), 1)
        with open(qfiles[0], encoding="utf-8") as f:
            data = json.load(f)
        self.assertIn("expected", data)
        self.assertIn("CAL-95", data["expected"])
        # try_launch debe crear log con expected y no bloquear
        def runner(cmd, text):
            return json.dumps({"sessionID": "ses_lanz95"}) + "\n", "", 0
        sid = lanzar.try_launch_one(self.root, opencode_bin="/fake/opencode", runner=runner, db_path=self.db_path)
        self.assertEqual(sid, "ses_lanz95")
        with open(os.path.join(self.root, ".lanzar", "log"), encoding="utf-8") as f:
            log = [json.loads(l) for l in f]
        self.assertTrue(any(e.get("expected") and "CAL-95" in e["expected"] for e in log))

    # Candado 2026-11-04: sin epic-* en la ruta del prompt no se inventa epic-calidad.
    def test_expected_no_inventa_epic(self):
        self.assertIsNone(inbox._infer_expected("X-1", os.path.join(self.tmp.name, "p.md")))
        self.assertEqual(inbox._infer_expected("X-1", "/r/epic-ui/prompts/X-1.md"), "epic-ui/reports/X-1.md")

    # dedup con flock y un solo aviso
    def test_un_solo_aviso_con_flock(self):
        self.add_dev("ses_dedup", ticket="CAL-96")
        self.write_log("ses_dedup", ticket="CAL-96")
        out1 = wake._detectar_terminados(self.project, self.db_path)
        out2 = wake._detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out1), 1)
        self.assertEqual(len(out2), 0)
        aviso = os.path.join(self.root, ".lanzar", ".aviso-dev")
        with open(aviso, encoding="utf-8") as f:
            lines = [l.strip() for l in f if l.strip()]
        self.assertEqual(lines.count("ses_dedup"), 1)

    # E1 M-70, reescrito 2026-11-04: un sha sale solo de la salida de `git commit` ("[rama sha]"),
    # nunca de números sueltos del JSON ni de la salida de `git log` (en SIM-102 daba 12 shas basura).
    def test_commits_of_solo_lee_salida_de_git_commit(self):
        self.add_dev("ses_e1", ticket="CAL-29")
        partes = [
            {"type": "tool", "state": {"input": {"command": "git commit --only a.py -m 'x'"},
             "content": [{"type": "text", "text": "[main abc1234] x\n 1 file changed"}]}},
            {"type": "tool", "state": {"input": {"command": "git log --oneline -3"},
             "content": [{"type": "text", "text": "deadbee otro\nfeedfac otro"}]}},
            {"type": "tool", "state": {"input": {"command": "git -C /repo commit -m y"},
             "content": [{"type": "text", "text": "[epic/x 9f8e7d6c] y"}]}},
        ]
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_e1", "assistant", 6, json.dumps({"content": partes, "ts": 1793725787505})))
        self.db.commit()
        self.assertEqual(wake._commits_of(self.db, "ses_e1"), ["abc1234", "9f8e7d6c"])

    # E2 M-41/M-42: carrera dedup .aviso-dev — dos detectar_terminados concurrentes misma sid
    def test_carrera_dedup_concurrente_m41_m42(self):
        # usa datos reales de lanzar/log + session_v2 dentro de ventana 24h
        self.add_dev("ses_m41", ticket="M-41")
        self.write_log("ses_m41", ticket="M-41")
        # segunda entrada no necesaria — ambos reap sobre misma sid
        barrier = threading.Barrier(2)
        out1: list[str] = []
        out2: list[str] = []

        def run1():
            barrier.wait()
            out1.extend(wake._detectar_terminados(self.project, self.db_path))

        def run2():
            barrier.wait()
            out2.extend(wake._detectar_terminados(self.project, self.db_path))

        t1 = threading.Thread(target=run1)
        t2 = threading.Thread(target=run2)
        t1.start()
        t2.start()
        # Under gate load a 5 s join returned before either reap ran (0+0): wait long, then
        # fail loudly if a thread is still stuck instead of reading empty lists.
        t1.join(timeout=60)
        t2.join(timeout=60)
        self.assertFalse(t1.is_alive() or t2.is_alive(), "detectar_terminados concurrente no terminó en 60 s")
        self.assertEqual(len(out1) + len(out2), 1, f"M-41+M-42 concurrentes deben generar un solo aviso, got {len(out1)}+{len(out2)}")
        aviso_path = os.path.join(self.root, ".lanzar", ".aviso-dev")
        with open(aviso_path, encoding="utf-8") as f:
            lines = [l.strip() for l in f if l.strip()]
        self.assertEqual(lines.count("ses_m41"), 1, "una sola linea en .aviso-dev para sid concurrente")
        # además solo un mensaje en buzón del PM
        msgs = inbox.messages(self.root, "PM-calidad")
        self.assertEqual(len([m for m in msgs if "ses_m41" in m.text]), 1)


if __name__ == "__main__":
    unittest.main()
