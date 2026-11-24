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
import inbox  # noqa: E402
import lanzar  # noqa: E402
import umbrales  # noqa: E402
import wake  # noqa: E402
import worktree_fixture

puerto_opencode = wake._puerto_mod()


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
        # reap debe avisar "terminó sin entregar" y no marcar como done
        out = wake.detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 1)
        self.assertIn("terminó sin entregar", inbox.messages(self.root, "PM-calidad")[0].text)

    # Dueño 2026-11-04 («ok, hagamos esto»): el PM no depende de que el dev le escriba.
    # Con la ruta común el núcleo calla si la entrega ya llegó (reported): no hay
    # abandono que escalar, el PM tiene el reporte. Sin shas en el aviso (el puerto
    # no trae commits): la evidencia vive en STATUS, no en el texto.
    def test_reportado_existente_no_repite_aviso(self):
        with open(os.path.join(self.project, "epic-calidad", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Estado |\n| CAL-91 | reported |\n")
        self.add_dev("ses_con_report", ticket="CAL-91")
        self.write_log("ses_con_report", ticket="CAL-91")
        out = wake.detectar_terminados(self.project, self.db_path)
        self.assertEqual(out, [])
        self.assertEqual(inbox.messages(self.root, "PM-calidad"), [])

    # Un artefacto (expected del log) también es entrega: con el dev idle el núcleo
    # calla (no abandono); la evidencia está en el archivo, no en un aviso.
    def test_artefacto_existente_no_repite_aviso(self):
        os.makedirs(os.path.join(self.project, "epic-calidad", "reports"), exist_ok=True)
        with open(os.path.join(self.project, "epic-calidad", "reports", "CAL-92.md"), "w", encoding="utf-8") as f:
            f.write("# CAL-92 reporte\n")
        self.add_dev("ses_con_file", ticket="CAL-92")
        self.write_log("ses_con_file", ticket="CAL-92", expected="epic-calidad/reports/CAL-92.md")
        self.assertEqual(wake.detectar_terminados(self.project, self.db_path), [])
        self.assertEqual(inbox.messages(self.root, "PM-calidad"), [])

    # El dev que sí le escribió a su PM no genera aviso (el PM ya despertó con su mensaje).
    def test_dev_que_avisa_a_su_pm_no_genera_aviso(self):
        self.add_dev("ses_avisa", ticket="CAL-96", with_send=True)
        self.write_log("ses_avisa", ticket="CAL-96")
        self.assertEqual(wake.detectar_terminados(self.project, self.db_path), [])
        self.assertEqual(inbox.messages(self.root, "PM-calidad"), [])

    # Leer un archivo que menciona `inbox.py send` no es avisar: cuenta solo el comando corrido
    # (aunque vaya a otro buzón: el puerto trae los comandos y cualquier `inbox send`
    # cuenta como entrega; el núcleo lo marca sin avisar). Caso real 2026-11-04.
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
        h = puerto_opencode.crear(self.root, db_path=self.db_path)
        shell = h.ultimo_turno("ses_lee")["shell"]
        self.assertIn("cat templates/PROMPT.md", shell)
        self.assertTrue(any("inbox.py send --to PO" in c for c in shell))
        # el send a otro buzón es evidencia: se marca sin avisar al PM
        self.assertEqual(wake.detectar_terminados(self.project, self.db_path), [])
        self.assertEqual(inbox.messages(self.root, "PM-calidad"), [])

    # Lo que terminó antes de la ventana (umbrales.recent_ms) no se avisa como novedad (evita el aluvión del deploy).
    def test_entrega_vieja_no_se_avisa(self):
        with open(os.path.join(self.project, "epic-calidad", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Estado |\n| CAL-98 | reported |\n")
        self.add_dev("ses_vieja", ticket="CAL-98", idle=int(time.time() * 1000) - umbrales.POR_DEFECTO["recent_ms"] - 60_000)
        self.write_log("ses_vieja", ticket="CAL-98")
        self.assertEqual(wake.detectar_terminados(self.project, self.db_path), [])
        self.assertEqual(wake.detectar_terminados(self.project, self.db_path), [])  # sigue fuera de ventana

    # CAL-29 candado 3: barrido no avisa por sesiones fuera de ventana
    def test_barrido_no_avisa_fuera_ventana(self):
        old_idle = int(time.time()*1000) - 25*3600*1000  # 25h atrás
        self.add_dev("ses_old", ticket="CAL-93", idle=old_idle)
        self.write_log("ses_old", ticket="CAL-93")
        out = wake.detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out), 0, "sesión fuera de ventana 24h no debe avisar")
        self.assertEqual(len(inbox.messages(self.root, "PM-calidad")), 0)

    # CAL-29 candado 3: barrido no avisa por sesiones fuera de lanzar/log
    def test_barrido_no_avisa_fuera_log(self):
        self.add_dev("ses_fuera_log", ticket="CAL-94")
        # no escribo log para este sid — está fuera de lanzar/log
        # escribo otro log para que exista log no vacío
        self.write_log("ses_otro", ticket="CAL-99")
        out = wake.detectar_terminados(self.project, self.db_path)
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
        out1 = wake.detectar_terminados(self.project, self.db_path)
        out2 = wake.detectar_terminados(self.project, self.db_path)
        self.assertEqual(len(out1), 1)
        self.assertEqual(len(out2), 0)
        aviso = os.path.join(self.root, ".lanzar", ".aviso-dev")
        with open(aviso, encoding="utf-8") as f:
            lines = [l.strip() for l in f if l.strip()]
        self.assertEqual(lines.count("ses_dedup"), 1)

    # E1 M-70 retirado: el puerto no trae commits y el aviso común no los cita
    # (interfaz aprobada en WAKE-PUERTO). La evidencia que el puerto sí trae
    # (comandos del turno, reported, artefacto) la cubren test_entrego_sin_avisar,
    # test_artefacto_sin_avisar y test_ultimo_turno_shell_cuenta_forma_relay.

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
            out1.extend(wake.detectar_terminados(self.project, self.db_path))

        def run2():
            barrier.wait()
            out2.extend(wake.detectar_terminados(self.project, self.db_path))

        t1 = threading.Thread(target=run1)
        t2 = threading.Thread(target=run2)
        t1.start()
        t2.start()
        t1.join(timeout=5)
        t2.join(timeout=5)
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
