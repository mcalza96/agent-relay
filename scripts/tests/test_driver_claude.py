"""Humo + candados del driver Claude Code (EJEC-0D).

Determinista y sin costo: el CLI real nunca se corre (el `correr` de
`entregar_aviso` y las senales de `sesion_ocupada` se inyectan). El humo con
sesion desechable real vive en el reporte, no aqui.
"""
import json
import os
import sys
import tempfile
import unittest
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/claude"))
import despertar_nucleo as nucleo  # noqa: E402
import inbox  # noqa: E402

# El driver se carga por ruta con nombre unico: `adapters/opencode/wake.py`
# ya ocupa el nombre `wake` en sys.modules cuando la suite importa todos los
# tests (test_wake, test_nucleo_sin_harness, ...). Un `import wake` plano
# traeria el modulo equivocado segun el orden de importacion.
import importlib.util  # noqa: E402

_spec = importlib.util.spec_from_file_location(
    "wake_claude", os.path.join(HERE, "../../adapters/claude/wake.py"))
wake = importlib.util.module_from_spec(_spec)
sys.modules["wake_claude"] = wake
_spec.loader.exec_module(wake)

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
class DriverClaudeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.proj = os.path.join(self.tmp.name, "projects", "surf")
        os.makedirs(self.proj)
        # dir_proyectos es funcion de modulo: se parchea por instancia
        self._orig_dir = wake.dir_proyectos
        wake.dir_proyectos = lambda: os.path.join(self.tmp.name, "projects")
        self.jsonl = os.path.join(self.proj, SID + ".jsonl")

    def tearDown(self):
        wake.dir_proyectos = self._orig_dir
        self.tmp.cleanup()

    def escribe(self, *entradas):
        with open(self.jsonl, "w", encoding="utf-8") as f:
            for e in entradas:
                f.write(json.dumps(e, ensure_ascii=False) + "\n")
        return self.jsonl

    def registra(self):
        import pm_sessions
        records = pm_sessions.registry(self.root)
        records[inbox.plain(PM)] = {"harness": "claude", "id": SID}
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, records)

    # encontrar_sesion

    def test_sin_registro_no_hay_sesion(self):
        self.escribe(user(1, "hola"))
        self.assertIsNone(wake.encontrar_sesion(self.root, PM))

    def test_registro_sin_transcript_no_hay_sesion(self):
        self.registra()
        self.assertIsNone(wake.encontrar_sesion(self.root, PM))

    def test_registro_de_otro_harness_no_hay_sesion(self):
        import pm_sessions
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {inbox.plain(PM): {"harness": "opencode",
                                                           "id": SID}})
        self.escribe(user(1, "hola"))
        self.assertIsNone(wake.encontrar_sesion(self.root, PM))

    def test_registro_mas_transcript_encuentra(self):
        self.registra()
        self.escribe(user(1, "hola"))
        self.assertEqual(wake.encontrar_sesion(self.root, PM), SID)

    # ocupada: OR de pgrep y transcript

    def test_turno_cerrado_no_ocupada(self):
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        self.assertFalse(wake.sesion_ocupada(SID, procesos=[],
                                             jsonl=self.jsonl))

    def test_prompt_sin_respuesta_ocupa(self):
        self.escribe(user(1, "hola"))
        self.assertTrue(wake.sesion_ocupada(SID, procesos=[],
                                            jsonl=self.jsonl))

    def test_tool_use_en_curso_ocupa(self):
        self.escribe(user(1, "duerme"), asistant(1, herramienta=True))
        self.assertTrue(wake.sesion_ocupada(SID, procesos=[],
                                            jsonl=self.jsonl))

    def test_tool_result_no_cierra_pero_aviso_sistema_tampoco_abre(self):
        self.escribe(user(1, "duerme"), asistant(1, herramienta=True),
                     tool_result(1), aviso_sistema(2), asistant(2, "listo"))
        self.assertFalse(wake.sesion_ocupada(SID, procesos=[],
                                             jsonl=self.jsonl))

    def test_proceso_vivo_ocupa_aunque_jsonl_cerrado(self):
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        self.assertTrue(wake.sesion_ocupada(
            SID, procesos=[f"4242 claude --resume {SID} -p x"],
            jsonl=self.jsonl))

    # origen de la sesion

    def test_ultimo_usuario_salta_tool_result_y_avisos(self):
        self.escribe(user(1, "duerme"), asistant(1, herramienta=True),
                     tool_result(1), aviso_sistema(2))
        ultimo = wake.ultimo_usuario(self.jsonl)
        self.assertEqual((ultimo["message"] or {})["content"], "duerme")

    def test_cli_no_es_app(self):
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        self.assertFalse(wake.es_de_app(SID))

    def test_entrypoint_desconocido_es_app(self):
        self.escribe(user(1, "hola", entry="escritorio", origin="app",
                          source="app"))
        self.assertTrue(wake.es_de_app(SID))

    def test_sin_transcript_es_app(self):
        self.assertTrue(wake.es_de_app(SID))

    # entregar: prohibida a ocupada y a app por construccion

    def test_entregar_a_ocupada_no_corre_el_cli(self):
        self.registra()
        self.escribe(user(1, "hola"))
        llamadas = []
        self.assertFalse(wake.entregar_aviso(
            self.root, PM, SID, "aviso",
            correr=lambda cmd: llamadas.append(cmd) or type("R", (), {})()))
        self.assertEqual(llamadas, [])

    def test_entregar_a_app_no_corre_el_cli_y_deja_linea(self):
        self.registra()
        self.escribe(user(1, "hola", entry="escritorio", origin="app",
                          source="app"))
        llamadas = []
        self.assertFalse(wake.entregar_aviso(
            self.root, PM, SID, "aviso", correr=llamadas.append))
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

        self.assertTrue(wake.entregar_aviso(self.root, PM, SID, "aviso",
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

        self.assertFalse(wake.entregar_aviso(self.root, PM, SID, "aviso",
                                             correr=lambda cmd: R()))

    def test_entregar_falla_si_cli_falla(self):
        self.registra()
        self.escribe(user(1, "hola"), asistant(1, "hola"))

        class R:
            returncode = 1
            stdout = ""
            stderr = "boom"

        self.assertFalse(wake.entregar_aviso(self.root, PM, SID, "aviso",
                                             correr=lambda cmd: R()))

    # run: espera y abandona ante ocupada

    def test_run_abandona_ocupada_con_linea_en_log(self):
        self.registra()
        self.escribe(user(1, "hola"))
        inbox.send(self.root, PM, "lanzador", "[encargo] M-1 haz X")
        orig = wake.sesion_ocupada
        wake.sesion_ocupada = lambda sid, **kw: True  # noqa: E731
        try:
            self.assertEqual(wake.run(self.root, PM, espera=0, intervalo=0),
                             f"skipped: {SID} busy for 0 min")
        finally:
            wake.sesion_ocupada = orig
        with open(nucleo.ruta_log(self.root), encoding="utf-8") as f:
            self.assertIn(f"skipped: {SID} busy", f.read())

    def test_run_entrega_a_inactiva_y_no_repite(self):
        self.registra()
        self.escribe(user(1, "hola"), asistant(1, "hola"))
        inbox.send(self.root, PM, "lanzador", "[encargo] M-9 haz Y")
        entregados = []
        orig_entregar, orig_ocupada = wake.entregar_aviso, wake.sesion_ocupada
        wake.sesion_ocupada = lambda sid, **kw: False  # noqa: E731
        wake.entregar_aviso = lambda r, p, s, t: entregados.append((s, t)) or True  # noqa: E731
        try:
            self.assertEqual(wake.run(self.root, PM, espera=0, intervalo=0),
                             "nothing new unread")
        finally:
            wake.entregar_aviso, wake.sesion_ocupada = orig_entregar, orig_ocupada
        self.assertEqual(len(entregados), 1)
        with open(nucleo.ruta_log(self.root), encoding="utf-8") as f:
            self.assertIn(f"woke {SID}", f.read())


if __name__ == "__main__":
    unittest.main()
