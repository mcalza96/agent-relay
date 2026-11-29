"""TURNO-TRABADO (urgencias PM-urgencias, 2026-11-20).

(a) El guard SIN-QUESTION no bloqueó `question` para un PM: rolPregunta solo
miraba AGENT_RELAY_BUZON, que la sesión PM-ejecutable no tenía fijado. El
chokepoint (hook `question` de guard.js) ahora recupera la identidad por
`inbox relevada` (registro + título + lecturas, la comparación vive en
Python; el guard nunca lee el registro).
Candado: `question` de un PM queda bloqueado aunque no tenga el env.

(c) El busy largo lo avisa ahora el drenador del dev (`drenador_dev`,
candados en test_fondo_a_eventos).

(b) queda PENDIENTE OK DUEÑO y no se implementa ni se prueba aquí.
"""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
from pathlib import Path

# r2 (rojo-sin-fix): la corrida acotada sobre la base carga estos archivos por
# ruta: mete `scripts/tests/integration` en sys.path y los paquetes de tests
# `core`/`dist` tapan `core.paths` y el namespace `dist` de scripts/, del que
# `install` reexporta; sin `scripts/tests`, `integracion` y `tests` tampoco
# cargan. El motor rechaza esos errors, así que restauramos las rutas reales
# antes de importar producción. Bajo `discover -s scripts/tests` es neutro.
sys.modules.pop("core", None)
sys.modules.pop("dist", None)
sys.path[:] = [p for p in sys.path
               if not p.endswith(("/core", "/dist", "/integration", "/unit"))]
_RAIZ_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, _RAIZ_TESTS)                   # scripts/tests -> integracion, tests
sys.path.insert(0, os.path.dirname(_RAIZ_TESTS))  # scripts -> firmas, gestion, dist.install

from integracion import integracion
from worktree_fixture import lento
import firmas

GUARD = os.path.abspath(os.path.join(HERE, "../../../../adapters/opencode/guard.js"))


@lento('node real del guard.js con sqlite y temporales')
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

    def _corre_node(self, script, args, env, timeout):
        """Subproceso node del fixture, nunca en el cuerpo de un test (T1)."""
        return subprocess.run(["node", "--input-type=module", "-e", script, *args],
                              capture_output=True, text=True, timeout=timeout, env=env)

    def _corre(self, project, casos, env):
        out = self._corre_node(self.HOOK, [project, json.dumps(casos)], env, 120)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    @integracion
    def test_rolPregunta_no_ve_pm_sin_buzon_en_env(self):
        # Causa del hueco (M-61): sin AGENT_RELAY_BUZON la sesión PM es ajena.
        script = (f"const g = await import({json.dumps(GUARD)});"
                  "console.log(JSON.stringify(g.rolPregunta('ses_NEW', process.argv[1], process.argv[2])));")
        with tempfile.TemporaryDirectory() as temp:
            project, inbox_dir, _ = self._pm_project(temp)
            out = self._corre_node(script, [project, inbox_dir],
                                   self._env(os.path.join(temp, "opencode.db")), 30)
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


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )


if __name__ == "__main__":
    unittest.main()
