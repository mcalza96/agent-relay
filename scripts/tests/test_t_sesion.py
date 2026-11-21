"""T-SESION (2026-11-21): sesión reemplazada — registrar, wake --pm y candado E5.

Cubre lo que SESION-RELEVADA dejó fuera: `inbox.py registrar` y
`wake.py --pm` que registra responden `relevada` como send/ack/lanzar;
dev_worktree distingue lectura de mutación; el relevo deja su línea y el
guard nunca lee el registro. Unitario con dobles salvo las dos clases
marcadas (node real, como el resto del guard).
"""
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from contextlib import closing
from integracion import salta_en_rapido

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import archivar  # noqa: E402
import despertar_nucleo  # noqa: E402
import pm_sessions  # noqa: E402

SHELL = os.path.join(os.path.dirname(__file__), "../../adapters/lib/shell_guard.js")
GUARD = os.path.join(os.path.dirname(__file__), "../../adapters/opencode/guard.js")
DEV_WORKTREE = os.path.join(os.path.dirname(__file__), "../dev_worktree.py")


class RelevoLogTest(unittest.TestCase):
    """El relevo deja `relevo <anterior> -> <nuevo>` en `.wakes.log`:
    compatible con `archivar.wakes` e ignorada por `ids_anunciados`."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = self.temp.name
        self.app = os.path.join(base, "app")
        self.gestion = os.path.join(base, "gestion")
        os.makedirs(os.path.join(self.app, ".git"))
        os.makedirs(os.path.join(self.gestion, "inbox"))
        with open(os.path.join(self.app, ".scrum.toml"), "w") as f:
            f.write(f'gestion = "{self.gestion}"\n')
        self.root = os.path.join(self.gestion, "inbox")
        self.db = os.path.join(base, "opencode.db")
        with closing(sqlite3.connect(self.db)) as db, db:
            db.execute("create table session_v2 (id text primary key, parent_id text, "
                       "directory text, time_archived int)")
            for sid in ("ses_OLD", "ses_NEW"):
                db.execute("insert into session_v2 values (?, null, ?, null)", (sid, self.app))

    def _configure(self, **kwargs):
        kwargs.setdefault("create", lambda sid, pm: None)
        kwargs.setdefault("candidates", lambda *_: ["ses_OLD", "ses_NEW"])
        kwargs.setdefault("busy", lambda *_: False)
        with closing(sqlite3.connect(self.db)) as db, db:
            return pm_sessions.configure(db, self.root, "PM-ranking", **kwargs)

    def test_relevo_anota_anterior_y_nuevo_con_flecha(self):
        self._configure(adopt="ses_OLD")
        self._configure(adopt="ses_NEW", replace="ses_OLD")
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            lineas = f.read().strip().split("\n")
        self.assertEqual(len(lineas), 1, lineas)
        self.assertTrue(lineas[0].endswith("PM-ranking relevo ses_OLD -> ses_NEW"), lineas)

    def test_ids_anunciados_ignora_el_relevo(self):
        self._configure(adopt="ses_OLD")
        self._configure(adopt="ses_NEW", replace="ses_OLD")
        despertar_nucleo.registrar(self.root, "PM-ranking", "woke ses_NEW for 7 8")
        self.assertEqual(despertar_nucleo.ids_anunciados(self.root, "PM-ranking", "ses_NEW"),
                         {"7", "8"})

    def test_archivar_mueve_el_relevo_viejo_intacto(self):
        with open(os.path.join(self.root, ".wakes.log"), "w", encoding="utf-8") as f:
            f.write("2026-11-01 10:00 -0300 PM-ranking relevo ses_OLD -> ses_NEW\n")
            f.write("2026-11-21 10:00 -0300 PM-ranking woke ses_NEW 7\n")
        import datetime
        movidos = archivar.wakes(self.root,
                                 datetime.datetime(2026, 11, 21, 12, 0,
                                                   tzinfo=datetime.timezone(datetime.timedelta(hours=-3))),
                                 dry=False)
        self.assertEqual(movidos, [".wakes.log: 1 líneas a inbox/archivo/"], movidos)
        with open(os.path.join(self.root, "archivo", "wakes-2026-11.log"),
                   encoding="utf-8") as f:
            self.assertEqual(f.read(), "2026-11-01 10:00 -0300 PM-ranking relevo ses_OLD -> ses_NEW\n")
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            self.assertEqual(f.read(), "2026-11-21 10:00 -0300 PM-ranking woke ses_NEW 7\n")


class CorteCompletoTest(unittest.TestCase):
    """El corte lectura/mutación del guard cubre cada subcomando real.

    Si dev_worktree suma un subcomando, esto falla hasta clasificarlo."""

    def test_dev_worktree_muta_iguala_al_parser(self):
        with open(SHELL, encoding="utf-8") as f:
            js = f.read()
        m = re.search(r"DEV_WORKTREE_MUTA = new Set\(\[(.*?)\]\)", js, re.DOTALL)
        self.assertIsNotNone(m, "DEV_WORKTREE_MUTA")
        en_guard = set(re.findall(r'"([^"]+)"', m.group(1)))
        with open(DEV_WORKTREE, encoding="utf-8") as f:
            py = f.read()
        m = re.search(r'for action in \((.*?)\)', py, re.DOTALL)
        en_parser = set(re.findall(r'"([^"]+)"', m.group(1)))
        en_parser |= set(re.findall(r'sub\.add_parser\("([^"]+)"', py))
        self.assertEqual(en_guard, en_parser, (en_guard, en_parser))

    def test_inbox_bloquea_envio_acuse_lanzar_y_registrar(self):
        with open(SHELL, encoding="utf-8") as f:
            js = f.read()
        m = re.search(r'modulo === "inbox" && \[(.*?)\]', js)
        self.assertIsNotNone(m, "lista inbox")
        self.assertEqual(set(re.findall(r'"([^"]+)"', m.group(1))),
                         {"send", "ack", "lanzar", "registrar"})

    def test_guard_no_lee_el_registro(self):
        with open(SHELL, encoding="utf-8") as f:
            self.assertNotIn(".pm-sessions.json", f.read())


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class CorteBloqueableTest(unittest.TestCase):
    """El clasificador puro: qué se bloquea con sesión relevada y qué pasa."""

    BLOQUEA = [
        "python3 scripts/inbox.py registrar /i PM-ejecutable --harness claude --sesion ses_X",
        "python3 scripts/relay.py inbox registrar /i PM-ejecutable --harness claude --sesion ses_X",
        "inbox.py registrar /i PM-ejecutable --harness claude --sesion ses_X",
        "python3 adapters/opencode/wake.py --pm /i PM-ejecutable --adoptar ses_X --reemplazar ses_Y",
        "python3 adapters/opencode/wake.py --pm /i PM-ejecutable --repo /app --reemplazar ses_Y",
        "relay wake --pm /i PM-ejecutable --adoptar ses_X",
        "python3 scripts/dev_worktree.py cerrar /i --pedido X --integrado abc",
        "python3 scripts/dev_worktree.py descartar /i --pedido X --motivo y",
        "python3 scripts/inbox.py send /i --to PO --from x hola",
    ]
    PASA = [
        "python3 adapters/opencode/wake.py --pm /i",
        "python3 adapters/opencode/wake.py --pm /i PM-ejecutable",
        "python3 adapters/opencode/wake.py --pm /i PM-ejecutable --reemplazar ses_Y",
        "python3 scripts/dev_worktree.py cerrar /i --help",
        "python3 scripts/inbox.py read /i PM-ejecutable",
        "python3 scripts/inbox.py check /i",
    ]

    def test_corte(self):
        hook = ("const g=await import(process.argv[1]);"
                "console.log(JSON.stringify(JSON.parse(process.argv[2]).map("
                "c=>g.esComandoRelevadaBloqueable(c))));")
        out = subprocess.run(["node", "--input-type=module", "-e", hook,
                              os.path.abspath(SHELL),
                              json.dumps(self.BLOQUEA + self.PASA)],
                             capture_output=True, text=True, timeout=60)
        self.assertEqual(out.returncode, 0, out.stderr)
        got = json.loads(out.stdout)
        self.assertEqual(got, [True] * len(self.BLOQUEA) + [False] * len(self.PASA), got)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class E5RegresionTest(unittest.TestCase):
    """Caso E5: la sesión vieja que cierra/descarta se bloquea nombrando la
    vigente; registrar y wake --pm que registra también; la lectura pasa."""

    HOOK = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
            "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out=[];for(const [tool,sid,cmd] of JSON.parse(process.argv[2])){"
            "try{const input=tool==='write'?{path:cmd}:{command:cmd,workdir:process.argv[1]};"
            "await before({tool,input,sessionID:sid});out.push('permitido');}"
            "catch(e){out.push(e.message);}}console.log(JSON.stringify(out));")

    def test_vieja_no_actua_nueva_si(self):
        with tempfile.TemporaryDirectory() as temp:
            project = os.path.join(temp, "principal")
            os.makedirs(project)
            gestion = os.path.join(temp, "gestion")
            inbox = os.path.join(gestion, "inbox")
            os.makedirs(inbox)
            with open(os.path.join(project, ".scrum.toml"), "w") as f:
                f.write(f'[project]\ngestion = "{gestion}"\n')
            with open(os.path.join(inbox, ".pm-sessions.json"), "w") as f:
                json.dump({"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"}}, f)
            with open(os.path.join(inbox, "PM-ejecutable.md"), "w") as f:
                f.write("# PM-ejecutable\n")
            db = os.path.join(temp, "opencode.db")
            con = sqlite3.connect(db)
            con.executescript(
                "create table session_v2 (id text primary key, parent_id text, directory text,"
                " time_archived int, title text);"
                "create table session_message (session_id text, type text, time_created int, data text);")
            con.execute("insert into session_v2 values ('ses_NEW',null,?,null,'PM-ejecutable')",
                        (project,))
            con.execute("insert into session_v2 values ('ses_OLD',null,?,null,'PM-ejecutable (relevo)')",
                        (project,))
            tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {inbox} PM-ejecutable"}},
                    "content": [{"type": "text", "text": "ok"}]}
            con.execute("insert into session_message values ('ses_OLD','assistant',1,?)",
                        (json.dumps({"content": [tool]}),))
            con.commit()
            con.close()
            env = {k: v for k, v in os.environ.items() if k != "AGENT_RELAY_BUZON"}
            env["OPENCODE_DB"] = db
            cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                      "--pedido T-SESION --integrado abc123")
            descartar = (f"python3 scripts/dev_worktree.py descartar {inbox} "
                         "--pedido T-SESION --motivo x")
            registrar = (f"python3 scripts/inbox.py registrar {inbox} PM-ejecutable "
                         "--harness claude --sesion ses_OLD")
            adoptar = (f"python3 adapters/opencode/wake.py --pm {inbox} PM-ejecutable "
                       "--adoptar ses_OLD --reemplazar ses_NEW")
            estado = f"python3 adapters/opencode/wake.py --pm {inbox} PM-ejecutable"
            read = f"python3 scripts/inbox.py read {inbox} PM-ejecutable"
            casos = [["shell", "ses_OLD", cerrar], ["shell", "ses_OLD", descartar],
                     ["shell", "ses_OLD", registrar], ["shell", "ses_OLD", adoptar],
                     ["shell", "ses_OLD", estado], ["shell", "ses_OLD", read],
                     ["shell", "ses_NEW", cerrar]]
            out = subprocess.run(["node", "--input-type=module", "-e", self.HOOK, project,
                                  json.dumps(casos)],
                                 capture_output=True, text=True, timeout=120, env=env)
            self.assertEqual(out.returncode, 0, out.stderr)
            res = json.loads(out.stdout)
            for i in range(4):
                self.assertTrue(res[i].startswith("bloqueado: sesion-relevada (PM-ejecutable)"),
                                res[i])
                self.assertIn("ses_NEW", res[i])
            self.assertEqual(res[4:], ["permitido", "permitido", "permitido"], res)


if __name__ == "__main__":
    unittest.main()
