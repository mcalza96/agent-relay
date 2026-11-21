"""TURNO-TRABADO-B (urgencias PM-urgencias, 2026-11-20).

(b, dueño M-1315 + dato M-93(2)): el barrido cancela con
`session.form.cancel` (DELETE /api/session/<sid>/form/<formID>) los forms
de metadata.kind == question con +5 min, listando POR SESIÓN
(GET /api/session/<sid>/form sobre cada sesión busy, sin filtrar por
directorio). Solo cancela el form (sin `session.interrupt`); después el
wake entrega los no leídos y avisa por buzón a PO y claude (sesión,
buzón, título, minutos). Solo dev o PM registrada: dueño/claude y rol
irresoluble no se cancelan y se avisan.

(M-94/M-95, dueño M-1333 corregida por M-1338): la alarma de busy largo
baja a busy_largo_min = 20 en umbrales.json, leída con umbrales.leer.

Candados unitarios con dobles, sin procesos reales (protocolo M-49).
"""
import json
import os
import sqlite3
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import inbox  # noqa: E402
import umbrales  # noqa: E402
import wake  # noqa: E402


class FormColgadoTest(unittest.TestCase):
    """Candados (b): el question colgado se cancela sin cortar el turno."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-ejecutable"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.ahora = 1795217600000  # ms fijos
        self.forms = {}
        self.canceladas = []
        self.entregas = []
        self.consultadas = []

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def busy(self, sid, titulo="dev TURNO-X", parent="ses_padre",
             hace_min_tool=6, tool="question", busy=True, directory=None):
        ahora = self.ahora
        b, i = (ahora, ahora - 1) if busy else (1, 2)
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?)",
                        (sid, parent, titulo, directory or self.project, None, b, i))
        inicio = ahora - int(hace_min_tool * 60 * 1000)
        content = [{"type": "tool", "tool": tool,
                    "state": {"status": "running", "input": {}}}]
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "assistant", inicio, json.dumps({"content": content})))
        self.db.commit()

    def form(self, sid, fid, kind="question", hace_min=6):
        self.forms.setdefault(sid, []).append(
            {"id": fid, "metadata": {"kind": kind},
             "time_created": self.ahora - int(hace_min * 60 * 1000)})

    def listar(self, sid):
        self.consultadas.append(sid)
        return self.forms.get(sid, [])

    def cancelar(self, sid, fid):
        self.canceladas.append((sid, fid))
        return {"canceled": True}

    def entregar(self, root, buzon):
        self.entregas.append((root, buzon))
        return f"{buzon} entregado"

    def corro(self, **kw):
        return wake.barrer_forms_colgados(
            self.project, wake.DB, ahora_ms=self.ahora,
            listar=kw.get("listar", self.listar),
            cancelar=kw.get("cancelar", self.cancelar),
            entregar=kw.get("entregar", self.entregar),
            en_seco=kw.get("en_seco", False))

    def avisos(self, box):
        return [m.text for m in inbox.messages(self.root, box) if m.unread]

    def registro_pm(self, buzon, sid):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w") as f:
            json.dump({buzon: {"harness": "opencode", "id": sid}}, f)

    def log_lanzar(self, sid, pm):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")

    def test_pm_question_6min_se_cancela_entrega_y_avisa(self):
        self.registro_pm("PM-ejecutable", "ses_pm")
        self.busy("ses_pm", titulo="turno PM-1", parent=None, directory=self.project)
        self.form("ses_pm", "f1", hace_min=6)
        inbox.send(self.root, "PM-ejecutable", "dev", "hola")
        lines = self.corro()
        self.assertEqual(self.canceladas, [("ses_pm", "f1")])
        self.assertEqual(self.entregas, [(self.root, "PM-ejecutable")])
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("cancelado", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            for parte in ("ses_pm", "PM-ejecutable", "turno PM-1", "6 min",
                           "sin interrumpir"):
                self.assertIn(parte, avisos[0])

    def test_question_4min_no_se_cancela(self):
        self.registro_pm("PM-ejecutable", "ses_pm")
        self.busy("ses_pm", titulo="turno PM-1", parent=None)
        self.form("ses_pm", "f1", hace_min=4)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])

    def test_otro_kind_no_se_cancela(self):
        self.registro_pm("PM-ejecutable", "ses_pm")
        self.busy("ses_pm", parent=None)
        self.form("ses_pm", "f1", kind="menu", hace_min=10)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    def test_dueno_no_se_cancela_y_avisa(self):
        self.busy("ses_dueno", titulo="mi sesión", parent=None)
        self.form("ses_dueno", "f1", hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin cancelar", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            self.assertIn("ses_dueno", avisos[0])
            self.assertIn("sin rol", avisos[0])
        # Segunda corrida: el aviso sin rol no se duplica.
        self.assertEqual(self.corro(), [])
        self.assertEqual(len(self.avisos("PO")), 1)

    def test_segunda_corrida_no_duplica_el_cancelado(self):
        self.registro_pm("PM-ejecutable", "ses_pm")
        self.busy("ses_pm", parent=None)
        self.form("ses_pm", "f1", hace_min=6)
        self.assertEqual(len(self.corro()), 1)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [("ses_pm", "f1")])
        self.assertEqual(len(self.avisos("PO")), 1)
        self.assertEqual(len(self.avisos("claude")), 1)

    def test_turno_nunca_interrumpido_y_sin_api_real(self):
        llamadas = []

        def boom(*a, **kw):
            llamadas.append((a, kw))
            raise AssertionError("no debe llamarse en el barrido con dobles")
        antes_interrupt, antes_api = wake.interrumpir_turno, wake.pm_sessions.api
        wake.interrumpir_turno = boom
        wake.pm_sessions.api = boom
        try:
            self.registro_pm("PM-ejecutable", "ses_pm")
            self.busy("ses_pm", parent=None)
            self.form("ses_pm", "f1", hace_min=6)
            lines = self.corro()
        finally:
            wake.interrumpir_turno = antes_interrupt
            wake.pm_sessions.api = antes_api
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(llamadas, [])
        self.assertEqual(self.canceladas, [("ses_pm", "f1")])

    def test_form_en_otro_directorio_tambien_se_cancela(self):
        # M-93(2): GET /api/form solo lista el directorio del llamante; el
        # barrido lista POR SESIÓN y no filtra por directorio.
        self.log_lanzar("ses_dev", "PM-ejecutable")
        self.busy("ses_dev", titulo="dev TURNO-X", parent="ses_padre",
                  directory="/otro/lado")
        self.form("ses_dev", "f9", hace_min=7)
        lines = self.corro()
        self.assertIn("ses_dev", self.consultadas)
        self.assertEqual(self.canceladas, [("ses_dev", "f9")])
        self.assertEqual(len(lines), 1, lines)

    def test_en_seco_anuncia_sin_cancelar_ni_entregar_ni_avis(self):
        self.registro_pm("PM-ejecutable", "ses_pm")
        self.busy("ses_pm", parent=None)
        self.form("ses_pm", "f1", hace_min=6)
        lines = self.corro(en_seco=True)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin interrumpir", lines[0])
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, wake.FORM_MARCA)))


class BusyLargoUmbralTest(unittest.TestCase):
    """Candados M-94/M-95: busy_largo_min = 20 en umbrales.json."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-ejecutable"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.ahora = 1795217600000

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def busy(self, sid, hace_min, tool="question"):
        ahora = self.ahora
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?)",
                        (sid, None, "PM-ejecutable", self.project, None, ahora, ahora - 1))
        inicio = ahora - int(hace_min * 60 * 1000)
        content = [{"type": "tool", "tool": tool,
                    "state": {"status": "running", "input": {}}}]
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "assistant", inicio, json.dumps({"content": content})))
        self.db.commit()

    def test_por_defecto_el_umbral_es_20(self):
        self.assertEqual(umbrales.leer(self.root)["busy_largo_min"], 20)

    def test_21_avisa_y_19_no(self):
        self.busy("ses_21", 21)
        self.busy("ses_19", 19)
        lines = wake.avisar_busy_largo(self.project, wake.DB, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("ses_21", lines[0])
        self.assertIn("21 min", lines[0])
        self.assertEqual(len([m for m in inbox.messages(self.root, "PO") if m.unread]), 1)
        self.assertEqual(len([m for m in inbox.messages(self.root, "claude") if m.unread]), 1)

    def test_honra_umbrales_json(self):
        with open(os.path.join(self.project, "umbrales.json"), "w") as f:
            json.dump({"busy_largo_min": 25}, f)
        self.busy("ses_21", 21)
        self.assertEqual(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora), [])
        self.busy("ses_26", 26)
        lines = wake.avisar_busy_largo(self.project, wake.DB, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("ses_26", lines[0])


if __name__ == "__main__":
    unittest.main()
