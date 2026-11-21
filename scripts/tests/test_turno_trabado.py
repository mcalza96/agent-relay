"""TURNO-TRABADO (urgencias PM-urgencias, 2026-11-20).

(a) El guard SIN-QUESTION no bloqueó `question` para un PM: rolPregunta solo
miraba AGENT_RELAY_BUZON, que la sesión PM-ejecutable no tenía fijado. El
chokepoint (hook `question` de guard.js) ahora recupera la identidad por
`inbox relevada` (registro + título + lecturas, la comparación vive en
Python; el guard nunca lee el registro).
Candado: `question` de un PM queda bloqueado aunque no tenga el env.

(c) Un busy de más de 30 min con cualquier tool NO se aborta: se avisa a PO
y a claude por buzón con el tool y el tiempo. Nada de session.abort.
Candado: el busy largo genera el aviso sin abortar (la sesión sigue busy).

(b) queda PENDIENTE OK DUEÑO y no se implementa ni se prueba aquí.
"""
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
from integracion import integracion  # noqa: E402
import firmas  # noqa: E402
import inbox  # noqa: E402
import wake  # noqa: E402
import wake_nucleo

GUARD = os.path.abspath(os.path.join(HERE, "../../adapters/opencode/guard.js"))


class BusyLargoTest(unittest.TestCase):
    """Candado (c): busy >30 min con tool en running avisa a PO y claude sin abortar."""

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
        self.ahora = 1795217600000  # ms fijos: el aviso no depende del reloj real

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def busy(self, sid, tool="question", hace_min=40, busy=True, parent=None,
             title="PM-ejecutable", estado_tool="running"):
        ahora = self.ahora
        b, i = (ahora, ahora - 1) if busy else (1, 2)
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?)",
                        (sid, parent, title, self.project, None, b, i))
        inicio = ahora - int(hace_min * 60 * 1000)
        content = ([{"type": "tool", "tool": tool,
                     "state": {"status": estado_tool, "input": {}}}]
                   if estado_tool else [{"type": "text", "text": "pensando"}])
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "assistant", inicio, json.dumps({"content": content})))
        self.db.commit()
        return inicio

    def avisos(self, box):
        return [m.text for m in inbox.messages(self.root, box) if m.unread]

    def test_busy_largo_con_question_avisa_a_po_y_claude_sin_abortar(self):
        self.busy("ses_trabada", tool="question", hace_min=40)
        lines = wake.avisar_busy_largo(self.project, wake.DB, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("question", lines[0])
        self.assertIn("40 min", lines[0])
        self.assertIn("sin abortar", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            self.assertIn("[bloqueo]", avisos[0])
            self.assertIn("ses_trabada", avisos[0])
            self.assertIn("question", avisos[0])
            self.assertIn("40 min", avisos[0])
        # Sin abortar: la sesión sigue busy y no se tocó nada más.
        fila = self.db.execute("select time_busy, time_idle from session_v2"
                               " where id = 'ses_trabada'").fetchone()
        self.assertGreater(fila[0], fila[1])
        self.assertFalse(os.path.exists(
            os.path.join(self.root, wake_nucleo.VIGILANTE_LOG)))

    def test_busy_corto_o_sin_tool_en_running_no_avisa(self):
        self.busy("ses_corta", tool="question", hace_min=10)
        self.busy("ses_texto", hace_min=50, estado_tool=None)
        self.busy("ses_fin", tool="shell", hace_min=50,
                 estado_tool="completed")
        self.busy("ses_idle", tool="question", hace_min=50, busy=False)
        self.assertEqual(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora), [])

    def test_segunda_corrida_no_duplica_el_aviso(self):
        self.busy("ses_trabada", tool="question", hace_min=40)
        self.assertEqual(len(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora)), 1)
        self.assertEqual(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora), [])
        self.assertEqual(len(self.avisos("PO")), 1)
        self.assertEqual(len(self.avisos("claude")), 1)

    def test_en_seco_anuncia_sin_escribir_ni_avis(self):
        self.busy("ses_trabada", tool="question", hace_min=40)
        lines = wake.avisar_busy_largo(
            self.project, wake.DB, en_seco=True, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin abortar", lines[0])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])
        self.assertFalse(os.path.exists(
            os.path.join(self.root, wake.BUSY_LARGO_MARCA)))

    def test_en_seco_con_clave_podable_no_toca_el_archivo(self):
        self.busy("ses_trabada", tool="question", hace_min=40)
        marca = os.path.join(self.root, wake.BUSY_LARGO_MARCA)
        with open(marca, "w", encoding="utf-8") as f:
            f.write("ses_zeta question 1795215200000\n"
                    "ses_fantasma question 1795215100000\n")
        with open(marca, "rb") as f:
            antes = f.read()
        lines = wake.avisar_busy_largo(
            self.project, wake.DB, en_seco=True, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])
        with open(marca, "rb") as f:
            self.assertEqual(f.read(), antes)

    def test_sesion_que_deja_busy_pierde_su_clave_en_la_misma_pasada(self):
        self.busy("ses_trabada", tool="question", hace_min=40)
        self.assertEqual(len(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora)), 1)
        marca = os.path.join(self.root, wake.BUSY_LARGO_MARCA)
        with open(marca, encoding="utf-8") as f:
            self.assertEqual(len([l for l in f if l.strip()]), 1)
        # La sesión deja busy: queda idle sin tocar sus mensajes.
        self.db.execute("update session_v2 set time_busy = 1, time_idle = 2"
                        " where id = 'ses_trabada'")
        self.db.commit()
        self.assertEqual(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora), [])
        with open(marca, encoding="utf-8") as f:
            self.assertEqual([l.strip() for l in f if l.strip()], [])

    def test_sesion_que_desaparece_pierde_su_clave_y_la_otra_sigue(self):
        self.busy("ses_vieja", tool="question", hace_min=40)
        self.busy("ses_nueva", tool="shell", hace_min=35)
        self.assertEqual(len(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora)), 2)
        marca = os.path.join(self.root, wake.BUSY_LARGO_MARCA)
        # La sesión vieja desaparece de la base: su clave se poda, la otra queda.
        self.db.execute("delete from session_v2 where id = 'ses_vieja'")
        self.db.execute("delete from session_message where session_id = 'ses_vieja'")
        self.db.commit()
        self.assertEqual(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora), [])
        with open(marca, encoding="utf-8") as f:
            resto = [l.strip() for l in f if l.strip()]
        self.assertEqual(len(resto), 1, resto)
        self.assertTrue(resto[0].startswith("ses_nueva "), resto)

    def test_sesion_aun_busy_mismo_cuelgue_conserva_marca_y_no_reavisa(self):
        self.busy("ses_trabada", tool="question", hace_min=40)
        self.assertEqual(len(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora)), 1)
        marca = os.path.join(self.root, wake.BUSY_LARGO_MARCA)
        with open(marca, encoding="utf-8") as f:
            antes = [l.strip() for l in f if l.strip()]
        self.assertEqual(len(antes), 1)
        # Mismo cuelgue, sigue busy: no re-avisa y la marca sigue valiendo.
        self.assertEqual(wake.avisar_busy_largo(
            self.project, wake.DB, ahora_ms=self.ahora), [])
        with open(marca, encoding="utf-8") as f:
            despues = [l.strip() for l in f if l.strip()]
        self.assertEqual(antes, despues)

    def test_otro_tool_tambien_avisa_y_otro_cuelgue_rearma(self):
        self.busy("ses_shell", tool="shell", hace_min=35)
        lines = wake.avisar_busy_largo(self.project, wake.DB, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("shell", lines[0])
        self.assertEqual(len(self.avisos("PO")), 1)
        # Un cuelgue nuevo (otro inicio) rearma el aviso.
        self.db.execute("delete from session_message where session_id = 'ses_shell'")
        self.db.commit()
        self.busy("ses_shell", tool="shell", hace_min=31)
        lines = wake.avisar_busy_largo(self.project, wake.DB, ahora_ms=self.ahora)
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(len(self.avisos("PO")), 2)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
class QuestionPmTest(unittest.TestCase):
    """Candado (a): `question` de un PM queda bloqueado sin AGENT_RELAY_BUZON."""

    HOOK = (f"const {{createGuard}}=await import({json.dumps(GUARD)});"
            "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out=[];for(const [tool,sid] of JSON.parse(process.argv[2])){"
            "try{await before({tool,input:{},sessionID:sid});out.push('permitido');}"
            "catch(e){out.push(e.message);}}console.log(JSON.stringify(out));")

    def _env(self, db):
        env = {k: v for k, v in os.environ.items()
               if k not in ("SCRUM_GESTION", "GESTION", "AGENT_RELAY_BUZON")}
        env["OPENCODE_DB"] = db
        return env

    def _pm_project(self, temp):
        project = os.path.join(temp, "principal")
        os.makedirs(project)
        gestion = os.path.join(temp, "gestion")
        inbox_dir = os.path.join(gestion, "inbox")
        os.makedirs(inbox_dir)
        with open(os.path.join(project, ".scrum.toml"), "w") as f:
            f.write(f'[project]\ngestion = "{gestion}"\n')
        with open(os.path.join(inbox_dir, ".pm-sessions.json"), "w") as f:
            json.dump({"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"},
                       "PO": {"harness": "opencode", "id": "ses_PO"}}, f)
        for box in ("PM-ejecutable", "PO"):
            with open(os.path.join(inbox_dir, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        db = os.path.join(temp, "opencode.db")
        con = sqlite3.connect(db)
        con.executescript(
            "create table session_v2 (id text primary key, parent_id text, directory text,"
            " time_archived int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        con.execute("insert into session_v2 values ('ses_NEW',null,?,null,'PM-ejecutable')",
                    (project,))
        con.execute("insert into session_v2 values ('ses_PO',null,?,null,'PO')", (project,))
        # La vieja reclama el mismo buzón por título y por lectura: relevada.
        con.execute("insert into session_v2 values ('ses_OLD',null,?,null,'PM-ejecutable (relevo)')",
                    (project,))
        tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {inbox_dir} PM-ejecutable"}},
                "content": [{"type": "text", "text": "ok"}]}
        con.execute("insert into session_message values ('ses_OLD','assistant',1,?)",
                    (json.dumps({"content": [tool]}),))
        con.execute("insert into session_v2 values ('ses_X',null,?,null,'sesión suelta')",
                    (project,))
        con.commit()
        con.close()
        return project, inbox_dir, db

    def _corre(self, project, casos, env):
        out = subprocess.run(["node", "--input-type=module", "-e", self.HOOK, project,
                              json.dumps(casos)],
                             capture_output=True, text=True, timeout=120, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    @integracion
    def test_rolPregunta_no_ve_pm_sin_buzon_en_env(self):
        # Causa del hueco (M-61): sin AGENT_RELAY_BUZON la sesión PM es ajena.
        script = (f"const g = await import({json.dumps(GUARD)});"
                  "console.log(JSON.stringify(g.rolPregunta('ses_NEW', process.argv[1], process.argv[2])));")
        with tempfile.TemporaryDirectory() as temp:
            project, inbox_dir, _ = self._pm_project(temp)
            out = subprocess.run(["node", "--input-type=module", "-e", script, project, inbox_dir],
                                 capture_output=True, text=True, timeout=30,
                                 env=self._env(os.path.join(temp, "opencode.db")))
            self.assertEqual(out.returncode, 0, out.stderr)
            self.assertEqual(json.loads(out.stdout), {"rol": None, "detalle": None})

    @integracion
    def test_pm_vigente_sin_env_bloqueado_po_y_ajena_pasan(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox_dir, db = self._pm_project(temp)
            env = self._env(db)
            res = self._corre(project, [["question", "ses_NEW"],
                                        ["question", "ses_OLD"],
                                        ["question", "ses_PO"],
                                        ["question", "ses_X"]], env)
            # Vigente y relevada del buzón PM: bloqueadas por el relevo.
            self.assertTrue(res[0].startswith("bloqueado: question (pm, vigente:PM-ejecutable)"), res)
            self.assertTrue(res[1].startswith("bloqueado: question (pm, relevada:PM-ejecutable)"), res)
            self.assertIn("--to PO --from", res[0])
            self.assertIn("inbox send", res[1])
            # PO vigente y sesión ajena (dueño fuera de relay): pasan.
            self.assertEqual(res[2:], ["permitido", "permitido"], res)
            with open(os.path.join(inbox_dir, ".bloqueos.log"), encoding="utf-8") as f:
                lineas = f.read().strip().split("\n")
            self.assertEqual(len(lineas), 2, lineas)
            vistos = [firmas._linea_bloqueo(linea) for linea in lineas]
            self.assertEqual([(sid, cmd, regla) for sid, cmd, regla in vistos],
                             [("ses_NEW", "question", "question"),
                              ("ses_OLD", "question", "question")])


if __name__ == "__main__":
    unittest.main()
