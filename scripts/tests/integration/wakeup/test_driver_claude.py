"""Humo + candados del driver Claude Code (EJEC-0D, FRONTERA-CERO-PUERTO).

Determinista y sin costo: el CLI real nunca se corre (el `correr` de
`_entregar_aviso` y las senales de `_sesion_ocupada` se inyectan). El humo con
sesion desechable real vive en el reporte, no aqui. El driver es biblioteca
interna del puerto: todo privado, sin CLI ni imports del nucleo.
"""
import json
import os
import sys
import tempfile
import unittest

from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake_core as nucleo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402

# Nombre unico: `wake` ya esta ocupado por el adapter de opencode en la suite.
import importlib.util  # noqa: E402

def _cargar_adapters():
    _spec = importlib.util.spec_from_file_location(
        "wake_claude", os.path.join(HERE, "../../adapters/claude/wake.py"))
    wake = importlib.util.module_from_spec(_spec)
    sys.modules["wake_claude"] = wake
    _spec.loader.exec_module(wake)

    _spec_h = importlib.util.spec_from_file_location(
        "puerto_claude_prueba", os.path.join(HERE, "../../adapters/claude/harness.py"))
    claude = importlib.util.module_from_spec(_spec_h)
    sys.modules["puerto_claude_prueba"] = claude
    _spec_h.loader.exec_module(claude)
    return wake, claude


wake, claude = _cargar_adapters()

SID = "11111111-2222-3333-4444-555555555555"
PM = "PM-cc"


def user(n, prompt, source="sdk", origin="sdk", entry="sdk-cli"):
    return {"type": "user", "uuid": f"u{n}", "parentUuid": None,
            "timestamp": f"2026-11-18T20:00:{n:02d}Z", "entrypoint": entry,
            "turnOrigin": origin, "promptSource": source, "cwd": "/tmp",
            "sessionId": SID, "version": "2.1.301",
            "message": {"role": "user", "content": prompt}}


def asistant(n, texto=None, herramienta=False):
    if herramienta:
        content = [{"type": "tool_use", "name": "Bash", "input": {}}]
    else:
        content = [{"type": "text", "text": texto or "hola"}]
    return {"type": "assistant", "uuid": f"a{n}", "parentUuid": f"u{n}",
            "timestamp": f"2026-11-18T20:00:{n:02d}Z", "sessionId": SID,
            "message": {"role": "assistant", "content": content}}


def tool_result(n):
    return {"type": "user", "uuid": f"r{n}", "parentUuid": f"a{n}",
            "timestamp": f"2026-11-18T20:00:{n:02d}Z",
            "message": {"role": "user",
                        "content": [{"type": "tool_result", "content": "x"}]}}


def aviso_sistema(n):
    return {"type": "user", "uuid": f"s{n}", "parentUuid": f"a{n}",
            "timestamp": f"2026-11-18T20:00:{n:02d}Z", "entrypoint": "sdk-cli",
            "turnOrigin": "task_notification", "promptSource": "system",
            "sessionId": SID,
            "message": {"role": "user",
                        "content": "<task-notification>fin fondo</task-notification>"}}


@salta_en_rapido
@lento('carga los adapters Claude desde disco y lee transcripciones del puerto real')
class DriverClaudeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.proj = os.path.join(self.tmp.name, "projects", "surf")
        os.makedirs(self.proj)
        self._orig_dir = wake._dir_proyectos
        wake._dir_proyectos = lambda: os.path.join(self.tmp.name, "projects")
        self.jsonl = os.path.join(self.proj, SID + ".jsonl")

    def tearDown(self):
        wake._dir_proyectos = self._orig_dir
        self.tmp.cleanup()

    def escribe(self, *entradas):
        with open(self.jsonl, "w", encoding="utf-8") as f:
            for e in entradas:
                f.write(json.dumps(e, ensure_ascii=False) + "\n")
        return self.jsonl

    def registra(self):
        import wakeup.sessions as pm_sessions
        records = pm_sessions.registry(self.root)
        records[inbox.plain(PM)] = {"harness": "claude", "id": SID}
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, records)

    # ocupada: OR de pgrep y transcript

    def test_turno_cerrado_no_ocupada(self):
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        self.assertFalse(wake._sesion_ocupada(SID, procesos=[],
                                              jsonl=self.jsonl))

    def test_prompt_sin_respuesta_ocupa(self):
        self.escribe(user(1, "hola"))
        self.assertTrue(wake._sesion_ocupada(SID, procesos=[],
                                             jsonl=self.jsonl))

    def test_tool_use_en_curso_ocupa(self):
        self.escribe(user(1, "duerme"), asistant(1, herramienta=True))
        self.assertTrue(wake._sesion_ocupada(SID, procesos=[],
                                             jsonl=self.jsonl))

    def test_tool_result_no_cierra_pero_aviso_sistema_tampoco_abre(self):
        self.escribe(user(1, "duerme"), asistant(1, herramienta=True),
                     tool_result(1), aviso_sistema(2), asistant(2, "listo"))
        self.assertFalse(wake._sesion_ocupada(SID, procesos=[],
                                              jsonl=self.jsonl))

    def test_proceso_vivo_ocupa_aunque_jsonl_cerrado(self):
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        self.assertTrue(wake._sesion_ocupada(
            SID, procesos=[f"4242 claude --resume {SID} -p x"],
            jsonl=self.jsonl))

    # origen de la sesion

    def test_ultimo_usuario_salta_tool_result_y_avisos(self):
        self.escribe(user(1, "duerme"), asistant(1, herramienta=True),
                     tool_result(1), aviso_sistema(2))
        ultimo = wake._ultimo_usuario(self.jsonl)
        self.assertEqual((ultimo["message"] or {})["content"], "duerme")

    def test_cli_no_es_app(self):
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        self.assertFalse(wake._es_de_app(SID))

    def test_entrypoint_desconocido_es_app(self):
        self.escribe(user(1, "hola", entry="escritorio", origin="app",
                          source="app"))
        self.assertTrue(wake._es_de_app(SID))

    def test_sin_transcript_es_app(self):
        self.assertTrue(wake._es_de_app(SID))

    # entregar: prohibida a ocupada y a app por construccion

    def test_entregar_a_ocupada_no_corre_el_cli(self):
        self.registra()
        self.escribe(user(1, "hola"))
        llamadas = []
        self.assertFalse(wake._entregar_aviso(
            self.root, PM, SID, "aviso",
            correr=lambda cmd: llamadas.append(cmd) or type("R", (), {})()))
        self.assertEqual(llamadas, [])

    def test_entregar_a_app_no_corre_el_cli_y_deja_linea(self):
        """DESPERTAR-INTERACTIVO (dueño vía PO, M-996): la sesión app no es
        muerta; el puerto la deja al hook+check y enviar devuelve False."""
        self.registra()
        self.escribe(user(1, "hola", entry="escritorio", origin="app",
                          source="app"))
        llamadas = []
        h = claude.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                         correr=llamadas.append)
        self.assertFalse(h.enviar(SID, "aviso"))
        self.assertEqual(llamadas, [])
        with open(nucleo.ruta_log(self.root), encoding="utf-8") as f:
            self.assertIn("es sesion de app", f.read())

    def test_entregar_a_inactiva_corre_resume_con_prompt_primero(self):
        self.registra()
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        cmds = []

        class R:
            returncode = 0
            stdout = json.dumps({"session_id": SID})
            stderr = ""

        def correr(cmd):
            cmds.append(cmd)
            return R()

        self.assertTrue(wake._entregar_aviso(self.root, PM, SID, "aviso",
                                             correr=correr))
        self.assertEqual(len(cmds), 1)
        cmd = cmds[0]
        self.assertLess(cmd.index("-p"), cmd.index("--resume"))
        self.assertIn(SID, cmd)

    def test_entregar_falla_si_otro_session_id(self):
        self.registra()
        self.escribe(user(1, "hola"), asistant(1, "hola"))

        class R:
            returncode = 0
            stdout = json.dumps({"session_id": "otro"})
            stderr = ""

        self.assertFalse(wake._entregar_aviso(self.root, PM, SID, "aviso",
                                              correr=lambda cmd: R()))

    def test_entregar_falla_si_cli_falla(self):
        self.registra()
        self.escribe(user(1, "hola"), asistant(1, "hola"))

        class R:
            returncode = 1
            stdout = ""
            stderr = "boom"

        self.assertFalse(wake._entregar_aviso(self.root, PM, SID, "aviso",
                                              correr=lambda cmd: R()))

    # el CLI legado desaparece: el mismo comportamiento va por el puerto

    @lento("lee el AST del driver para comprobar que no quedo CLI")
    def test_sin_cli_legado(self):
        import ast
        ruta = os.path.join(HERE, "../../adapters/claude/wake.py")
        with open(ruta, encoding="utf-8") as f:
            src = f.read()
        arbol = ast.parse(src)
        publicas = {n.name for n in arbol.body
                    if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                    and not n.name.startswith("_")}
        self.assertEqual(publicas, set())
        importados = {a.name.split(".")[0] for n in ast.walk(arbol)
                      if isinstance(n, ast.Import) for a in n.names}
        self.assertFalse({"wake_nucleo", "vigilar", "despertar_nucleo", "inbox",
                          "pm_sessions", "umbrales"} & importados)
        self.assertNotIn("--reap", src)
        self.assertFalse(hasattr(wake, "main"))
        self.assertFalse(hasattr(wake, "run"))

    @lento("harness real con transcript y correr falso, sin CLI")
    def test_puerto_entrega_el_aviso_sin_cli(self):
        """Sustituye 1:1 a `main`: el puerto entrega y el nucleo registra."""
        self.registra()
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        cmds = []

        class R:
            returncode = 0
            stdout = json.dumps({"session_id": SID})
            stderr = ""

        h = claude.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                         correr=lambda cmd: cmds.append(cmd) or R())
        self.assertTrue(h.enviar(SID, "aviso"))
        self.assertEqual(len(cmds), 1)


if __name__ == "__main__":
    unittest.main()
