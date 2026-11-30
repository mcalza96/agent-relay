"""SEGUNDO-PLANO-HARNESS: comandos largos al background en Claude y Codex.

La política vive una sola vez en `adapters/lib/reglas_shell.js` (`isLongCommand`);
cada adapter solo traduce el evento de su harness. Un node por clase para el
lote de traducciones; los casos que corren el hook por stdin son de integración.
Ningún test escribe en `~/.codex`, `~/.claude/settings.json` ni en la DB real:
todo es un `TemporaryDirectory` y el HOME de los subprocesos es otro temporal.
"""
import importlib.util as _ilu
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import unittest

from integracion import integracion
from worktree_fixture import lento

import harness as puerto  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
RAIZ = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
CLAUDE_HOOK = Path(RAIZ, "adapters", "claude", "hook.js")
CODEX_HOOK = Path(RAIZ, "adapters", "codex", "hook.js")


def _cargar(nombre, ruta):
    spec = _ilu.spec_from_file_location(nombre, ruta)
    mod = _ilu.module_from_spec(spec)
    sys.modules[nombre] = mod
    spec.loader.exec_module(mod)
    return mod


claude = _cargar("harness_claude_segundo_plano",
                 os.path.join(RAIZ, "adapters", "claude", "harness.py"))
codex = _cargar("harness_codex_segundo_plano",
                os.path.join(RAIZ, "adapters", "codex", "harness.py"))

LARGO = "python3 -m unittest discover"
BLOQUEADO = "python3 -c \"open('epic-x/STATUS.md','w')\""

# (id, tool_name, tool_input, reescritura esperada)
CASOS = [
    ("L1", "Bash", {"command": LARGO, "timeout": 600}, True),
    ("C1", "Bash", {"command": "git status"}, False),
    ("C2", "Bash", {"command": "ls"}, False),
    ("B1", "Bash", {"command": LARGO, "run_in_background": True}, False),
    ("X1", "Bash", {"command": "nohup " + LARGO + " > /tmp/x.log 2>&1 &"}, False),
]

LOTE = """
import { crear as crearClaude } from "file://CLAUDE_HOOK";
let crearCodex = null;
try { ({ crear: crearCodex } = await import("file://CODEX_HOOK")); } catch (e) { crearCodex = null; }
const claude = crearClaude();
const casos = JSON.parse(process.env.CASOS_SEGUNDO_PLANO);
const salida = casos.map(c => {
  const payload = { tool_name: c.tool_name, tool_input: c.tool_input,
                    cwd: c.cwd, session_id: "ses-test" };
  let a = null, b = null;
  try { a = claude.segundoPlano(payload); } catch (e) { a = { error: String(e) }; }
  if (crearCodex) {
    try { b = crearCodex().segundoPlano(payload); } catch (e) { b = { error: String(e) }; }
  }
  return { id: c.id, claude: a, codex: b };
});
console.log(JSON.stringify(salida));
"""


@integracion
@lento('node real: lote de traducciones de los dos hooks')
class TraduccionTest(unittest.TestCase):
    """Un node para toda la clase: asserts sobre resultados, no sobre excepciones."""

    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory(prefix="segundo-plano-trad-")
        cls.repo = os.path.join(cls._tmp.name, "repo")
        os.makedirs(os.path.join(cls.repo, "inbox"))
        cls.home = os.path.join(cls._tmp.name, "home")
        os.makedirs(cls.home)
        script = (LOTE.replace("file://CLAUDE_HOOK", CLAUDE_HOOK.as_uri())
                      .replace("file://CODEX_HOOK", CODEX_HOOK.as_uri()))
        casos = [{"id": i, "tool_name": t, "tool_input": d, "cwd": cls.repo}
                 for i, t, d, _ in CASOS]
        out = subprocess.run(
            ["node", "--input-type=module", "-e", script],
            env={**os.environ, "CASOS_SEGUNDO_PLANO": json.dumps(casos),
                 "SCRUM_GESTION": "", "GESTION": "", "HOME": cls.home},
            capture_output=True, text=True, timeout=60, cwd=cls.repo)
        assert out.returncode == 0, out.stderr
        cls.resultados = {f["id"]: f for f in json.loads(out.stdout)}
        cls.casos = {i: (t, d, espera) for i, t, d, espera in CASOS}

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def _esperado(self, cid, harness):
        _, datos, espera = self.casos[cid]
        resultado = self.resultados[cid][harness]
        if not espera or (cid == "X1" and harness == "claude"):
            self.assertIsNone(resultado, cid + "/" + harness)
        else:
            self.assertIsInstance(resultado, dict, (cid, harness, resultado))
        return resultado

    def test_claude_devuelve_updatedinput_con_el_tool_input_completo(self):
        out = self._esperado("L1", "claude")
        self.assertNotIn("error", out, out)
        hso = out["hookSpecificOutput"]
        self.assertEqual(hso["hookEventName"], "PreToolUse")
        self.assertEqual(hso["permissionDecision"], "allow")
        self.assertEqual(hso["updatedInput"],
                         {"command": LARGO, "timeout": 600, "run_in_background": True})

    def test_codex_reescribe_el_command_y_cita_el_log(self):
        out = self._esperado("L1", "codex")
        self.assertNotIn("error", out, out)
        hso = out["hookSpecificOutput"]
        self.assertEqual(hso["hookEventName"], "PreToolUse")
        self.assertEqual(hso["permissionDecision"], "allow")
        self.assertEqual(set(hso["updatedInput"]), {"command"})
        self.assertTrue(hso["updatedInput"]["command"].startswith("nohup sh -c '"))
        self.assertIn(LARGO, hso["updatedInput"]["command"])
        log = re.search(r"la salida queda en (\S+);", hso["additionalContext"]).group(1)
        self.assertIn(" > '" + log + "' 2>&1 &", hso["updatedInput"]["command"])

    def test_comandos_cortos_y_ya_en_background_pasan_sin_cambios(self):
        for cid in ("C1", "C2", "B1"):
            with self.subTest(caso=cid):
                self._esperado(cid, "claude")
                self._esperado(cid, "codex")

    def test_codex_no_reenvuelve_un_nohup(self):
        self._esperado("X1", "codex")

    def test_registra_segundo_plano_con_el_formato_de_opencode(self):
        registro = Path(self.repo, "inbox", ".bloqueos.log")
        self.assertTrue(registro.exists(), "el hook no registró segundo-plano")
        lineas = registro.read_text(encoding="utf-8").splitlines()
        propias = [l for l in lineas if l.endswith(" segundo-plano")]
        self.assertEqual(len(propias), 2)  # L1 en claude y en codex
        for linea in propias:
            self.assertRegex(linea, r'^\S+ ses-test "' + re.escape(LARGO) + r'" segundo-plano$')


@integracion
@lento('node real: hook instalado por harness.py y guard de Codex por stdin')
class HookPorStdinTest(unittest.TestCase):
    """El command instalado y el guard de Codex, contra archivos temporales."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="segundo-plano-stdin-")
        self.repo = os.path.join(self._tmp.name, "repo")
        os.makedirs(os.path.join(self.repo, "inbox"))
        self.home = os.path.join(self._tmp.name, "home")
        os.makedirs(self.home)
        ruta = claude.crear(self.repo).instalar_guard(
            self.repo, reglas=[claude._MARCA_HOOK_GUARD])
        datos = json.loads(Path(ruta).read_text(encoding="utf-8"))
        self.command = datos["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        self.env = {**os.environ, "SCRUM_GESTION": "", "GESTION": "", "HOME": self.home}

    def tearDown(self):
        self._tmp.cleanup()
        super().tearDown()

    def _correr(self, argv, payload):
        return subprocess.run(argv, input=json.dumps(payload), capture_output=True,
                              text=True, timeout=30, cwd=self.repo, env=self.env)

    def _payload(self, cmd):
        return {"hook_event_name": "PreToolUse", "tool_name": "Bash",
                "tool_input": {"command": cmd}, "cwd": self.repo, "session_id": "ses-test"}

    def test_claude_instalado_escribe_la_salida_y_el_registro(self):
        out = self._correr(shlex.split(self.command), self._payload(LARGO))
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertNotEqual(out.stdout, "", "el hook no devolvió updatedInput")
        self.assertEqual(json.loads(out.stdout)["hookSpecificOutput"]["updatedInput"],
                         {"command": LARGO, "run_in_background": True})
        self.assertIn('"' + LARGO + '" segundo-plano\n',
                      Path(self.repo, "inbox", ".bloqueos.log").read_text(encoding="utf-8"))

    def test_claude_sigue_bloqueando_lo_que_ya_bloqueaba(self):
        out = self._correr(shlex.split(self.command), self._payload(BLOQUEADO))
        self.assertEqual(out.returncode, 2, out.stderr)
        self.assertIn("bloqueado: status-solo-statuspy", out.stderr)
        self.assertEqual(out.stdout, "")
        self.assertNotIn("segundo-plano",
                         Path(self.repo, "inbox", ".bloqueos.log").read_text(encoding="utf-8"))

    def _codigo_guard(self):
        return ["node", "--input-type=module", "-e",
                "const g = await import(" + json.dumps(CODEX_HOOK.as_uri()) + "); g.default.guard();"]

    def test_codex_reescribe_y_bloquea_con_el_mismo_contrato(self):
        largo = self._correr(self._codigo_guard(), self._payload(LARGO))
        self.assertEqual(largo.returncode, 0, largo.stderr)
        hso = json.loads(largo.stdout)["hookSpecificOutput"]
        self.assertEqual(hso["permissionDecision"], "allow")
        self.assertIn(LARGO, hso["updatedInput"]["command"])
        bloqueado = self._correr(self._codigo_guard(), self._payload(BLOQUEADO))
        self.assertEqual(bloqueado.returncode, 2, bloqueado.stderr)
        self.assertIn("bloqueado: status-solo-statuspy", bloqueado.stderr)
        self.assertEqual(bloqueado.stdout, "")

    def test_sin_rutas_reales(self):
        with self.assertRaises(puerto.NoSoportado):
            codex.crear(self.repo).instalar_guard(self.repo)
        self.assertFalse(Path(self.repo, ".codex").exists())
        self.assertFalse(Path(self.home, ".codex").exists())
        self.assertTrue(CODEX_HOOK.exists(), "el hook de Codex no existe en esta rama")
        fuente = CODEX_HOOK.read_text(encoding="utf-8")
        self.assertNotIn("~/.codex", fuente)
        self.assertNotIn("hooks.json", fuente)
        self.assertTrue(Path(self.repo, ".claude", "settings.json").exists())


if __name__ == "__main__":
    unittest.main()
