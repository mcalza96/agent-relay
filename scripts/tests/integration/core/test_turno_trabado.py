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

# r3: el descubrimiento por ruta mete `scripts/tests/integration/core` en
# sys.path y deja los paquetes de tests `core`/`dist` en sys.modules, tapando
# los de produccion que `install` reexporta; ademas `scripts/tests` no esta en
# el path. La cabecera ya no toca sys.path ni sys.modules a nivel de modulo:
# un helper quita SOLO las entradas de paquetes de tests y carga
# `worktree_fixture` por ruta (su cabecera pone `scripts/tests` y `scripts`
# en el path, igual que bajo `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist"):
        _mod = sys.modules.get(_nombre)
        _archivo = getattr(_mod, "__file__", "") or ""
        if "/tests/integration/" in _archivo.replace(os.sep, "/"):
            sys.modules.pop(_nombre, None)
    for _ruta in list(sys.path):
        _norm = _ruta.replace(os.sep, "/")
        if "/tests/integration" in _norm or "/tests/unit" in _norm:
            sys.path.remove(_ruta)
    if "worktree_fixture" in sys.modules:
        return
    _raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    _spec = importlib.util.spec_from_file_location(
        "worktree_fixture", os.path.join(_raiz, "worktree_fixture.py"))
    _modulo = importlib.util.module_from_spec(_spec)
    sys.modules["worktree_fixture"] = _modulo
    _spec.loader.exec_module(_modulo)


_preparar_imports()

from integracion import integracion
from worktree_fixture import lento
import core.signatures as firmas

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
        with open(str(config_local(project)), "w") as f:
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


# --- absorbido desde test_turno_trabado_b.py (tests y asserts intactos) ---

"""TURNO-TRABADO-B (urgencias PM-urgencias, 2026-11-20).

(b, dueño M-1315 + dato M-93(2)): el barrido cancela con
`session.form.cancel` (DELETE /api/session/<sid>/form/<formID>) los forms
de metadata.kind == question con +5 min, listando POR SESIÓN
(GET /api/session/<sid>/form sobre cada sesión busy, sin filtrar por
directorio). Solo cancela el form (sin `session.interrupt`); después el
wake entrega los no leídos y avisa por buzón a PO y claude (sesión,
buzón, título, minutos). Solo dev o PM registrada: dueño/claude y rol
irresoluble no se cancelan y se avisan.

(R2, técnica M-1420, bug verificado en runtime): `session.form` no existe
(Operation not found) y el cancel con `--data` pierde el formID (Missing
path parameter); los reales son `session.form.list` (GET, sessionID por
--param) y `session.form.cancel` (DELETE, sessionID + formID por --param).

Migrado a `vigilar.barrer_forms_colgados`
con doble del puerto (`adapters/ficticio/harness.py`). Candados unitarios con
dobles, sin procesos reales (protocolo M-49).
"""
import datetime
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../../../adapters")
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
from doble_ficticio import con_controles
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_turno_trabado_b", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _iso(ms):
    return datetime.datetime.fromtimestamp(ms / 1000,
                                           tz=datetime.timezone.utc).isoformat(timespec="seconds")


class FormColgadoMixin:
    """Fixture (b): setUp y helpers del barrido de forms colgados, sin test_*."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-ejecutable"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        falso = _cargar_falso()
        self.h = con_controles(falso).crear(self.root)
        self.base = umbrales.ahora_ms()
        self.canceladas = []
        self.entregas = []
        real_cancelar = self.h.cancelar_pregunta

        def cancelar(sid, fid):
            self.canceladas.append((sid, fid))
            return real_cancelar(sid, fid)

        self.h.cancelar_pregunta = cancelar

    def tearDown(self):
        self.tmp.cleanup()

    def busy(self, titulo="dev TURNO-X", buzon="dev-x", rol="dev", padre=None,
             hace_min_tool=6, tool="question", ocupada=True, directory=None):
        sid = self.h.lanzar({"buzon": buzon, "rol": rol, "ticket": titulo,
                             "padre": padre, "directorio": directory or self.project,
                             "prompt": f"haz {titulo}"})
        if ocupada:
            self.h.enviar(sid, "trabajo")
        if tool:
            self.h.simular_herramienta(sid, tool, inicio=_iso(self.base - int(hace_min_tool * 60_000)))
        return sid

    def form(self, sid, hace_min=6):
        """Form con reloj propio (`desde`): es el que mide el núcleo."""
        return self.h.simular_pregunta(sid, "¿sigo?",
                                       desde=_iso(self.base - int(hace_min * 60_000)))

    def form_cruda(self, sid, datos):
        """Form sin reloj o sin id: doble directo del estado del puerto."""
        self.h._preguntas.setdefault(sid, []).append(datos)

    def entregar(self, sid, buzon):
        self.entregas.append((sid, buzon))
        return f"{buzon} entregado"

    def corro(self, **kw):
        return vigilar.barrer_forms_colgados(
            self.h, self.root, ahora_ms=self.base,
            entregar=kw.get("entregar", self.entregar),
            en_seco=kw.get("en_seco", False))

    def avisos(self, box):
        return [m.text for m in inbox.messages(self.root, box) if m.unread]

    def registro_pm(self, buzon, sid):
        pm_sessions.save(self.root, {buzon: {"harness": "ficticio", "id": sid}})

    def log_lanzar(self, sid, pm):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")


class FormColgadoTest(FormColgadoMixin, unittest.TestCase):
    """Candados (b): el question colgado se cancela sin cortar el turno."""

    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_pm_question_6min_se_cancela_entrega_y_avisa(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", titulo="turno PM-1",
                        padre=None, directory=self.project)
        self.registro_pm("PM-ejecutable", sid)
        fid = self.form(sid, hace_min=6)
        inbox.send(self.root, "PM-ejecutable", "dev", '[aviso] hola')
        lines = self.corro()
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(self.entregas, [(sid, "PM-ejecutable")])
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("cancelado", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            for parte in (sid, "PM-ejecutable", "6 min", "sin interrumpir"):
                self.assertIn(parte, avisos[0])

    def test_question_4min_no_se_cancela(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", titulo="turno PM-1",
                        padre=None, hace_min_tool=4)
        self.registro_pm("PM-ejecutable", sid)
        self.form(sid, hace_min=4)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])

    def test_otro_kind_no_se_cancela(self):
        """Sin reloj que medir no se cancela (equivalente del kind ajeno)."""
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"id": "f1", "texto": "menu"})
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_dueno_no_se_cancela_y_avisa(self):
        sid = self.busy(buzon="dev-x", rol="pm", titulo="mi sesión", padre=None)
        self.form(sid, hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin cancelar", lines[0])
        for box in ("PO", "claude"):
            avisos = self.avisos(box)
            self.assertEqual(len(avisos), 1, (box, avisos))
            self.assertIn(sid, avisos[0])
            self.assertIn("sin rol", avisos[0])
        # Segunda corrida: el aviso sin rol no se duplica.
        self.assertEqual(self.corro(), [])
        self.assertEqual(len(self.avisos("PO")), 1)

    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_segunda_corrida_no_duplica_el_cancelado(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        fid = self.form(sid, hace_min=6)
        self.assertEqual(len(self.corro()), 1)
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(len(self.avisos("PO")), 1)
        self.assertEqual(len(self.avisos("claude")), 1)

    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_turno_nunca_interrumpido_y_sin_api_real(self):
        llamadas = []

        def boom(*a, **kw):
            llamadas.append((a, kw))
            raise AssertionError("no debe llamarse en el barrido con dobles")

        antes_api = pm_sessions.api
        self.h.interrumpir = boom
        pm_sessions.api = boom
        try:
            sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
            self.registro_pm("PM-ejecutable", sid)
            self.form(sid, hace_min=6)
            lines = self.corro()
        finally:
            pm_sessions.api = antes_api
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(llamadas, [])
        self.assertEqual(len(self.canceladas), 1)

    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_form_en_otro_directorio_tambien_se_cancela(self):
        # El núcleo no filtra por directorio: lista POR SESIÓN (M-93(2)).
        sid = self.busy(titulo="dev TURNO-X", buzon="dev-x", rol="dev",
                        padre="ses_padre", directory="/otro/lado")
        self.log_lanzar(sid, "PM-ejecutable")
        fid = self.form(sid, hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(len(lines), 1, lines)

    def test_en_seco_anuncia_sin_cancelar_ni_entregar_ni_avis(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form(sid, hace_min=6)
        lines = self.corro(en_seco=True)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("sin interrumpir", lines[0])
        self.assertEqual(self.canceladas, [])
        self.assertEqual(self.entregas, [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.avisos("claude"), [])
        self.assertFalse(os.path.exists(os.path.join(self.root, vigilar.FORM_MARCA)))


class FormRealesR2Test(FormColgadoMixin, unittest.TestCase):
    """Candados R2 (técnica M-1420): operationIds reales y forma estricta."""

    def test_api_list_argv_con_sessionID_por_param(self):
        # list: `opencode api session.form.list --param sessionID=X`.
        corrida = mock.Mock(returncode=0, stdout='{"data": []}', stderr="")
        with mock.patch.object(pm_sessions.subprocess, "run",
                               return_value=corrida) as correr:
            self.assertEqual(
                pm_sessions.api("opencode", "session.form.list", "ses_X"), [])
        (args, _kw), = correr.call_args_list
        self.assertEqual(args[0], ["opencode", "api", "session.form.list",
                                   "--param", "sessionID=ses_X"])

    def test_api_cancel_argv_con_formID_por_param(self):
        # cancel: formID por --param, no por --data.
        corrida = mock.Mock(returncode=0, stdout='{"data": true}', stderr="")
        with mock.patch.object(pm_sessions.subprocess, "run",
                               return_value=corrida) as correr:
            pm_sessions.api("opencode", "session.form.cancel", "ses_X",
                            params={"formID": "f_Y"})
        (args, _kw), = correr.call_args_list
        self.assertEqual(args[0], ["opencode", "api", "session.form.cancel",
                                   "--param", "sessionID=ses_X",
                                   "--param", "formID=f_Y"])
        self.assertNotIn("--data", args[0])

    @lento('usa el binario relay real vía el puente outbox (RUST-30)')
    @integracion
    def test_barrido_usa_operation_ids_reales(self):
        # Equivalente del puerto: listar POR SESIÓN (`preguntas`) y cancelar
        # por id (`cancelar_pregunta`), sin interrumpir el turno.
        consultadas = []
        real_preguntas = self.h.preguntas

        def preguntas(sid):
            consultadas.append(sid)
            return real_preguntas(sid)

        self.h.preguntas = preguntas
        sid = self.busy(buzon="dev-x", rol="dev", padre=None)
        fid = self.form(sid, hace_min=6)
        self.corro()
        self.assertEqual(consultadas, [sid])
        self.assertEqual(self.canceladas, [(sid, fid)])

    def test_kind_sin_metadata_no_se_cancela(self):
        # La forma real no trae kind pelado: el núcleo solo mide `desde`.
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"id": "f1", "texto": "¿sigo?", "kind": "question"})
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    def test_reloj_propio_del_form_se_ignora(self):
        # Un time_created viejo no adelanta: manda el `desde` del form.
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None, hace_min_tool=4)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"id": "f1", "texto": "¿sigo?",
                              "desde": _iso(self.base - 4 * 60_000),
                              "time_created": _iso(self.base - 60 * 60_000)})
        self.assertEqual(self.corro(), [])
        self.assertEqual(self.canceladas, [])

    def test_form_sin_id_se_omite_sin_romper(self):
        sid = self.busy(buzon="PM-ejecutable", rol="pm", padre=None)
        self.registro_pm("PM-ejecutable", sid)
        self.form_cruda(sid, {"texto": "sin id", "desde": _iso(self.base - 6 * 60_000)})
        fid = self.form(sid, hace_min=6)
        lines = self.corro()
        self.assertEqual(self.canceladas, [(sid, fid)])
        self.assertEqual(len(lines), 1, lines)


if __name__ == "__main__":
    unittest.main()
