"""STATUS-SOLO-STATUSPY: ningún agente escribe un STATUS a mano.

La regla vive una vez en adapters/lib/shell_guard.js; opencode la engancha desde
guard.js y claude la invoca desde un hook PreToolUse instalado por harness.py.
Un proceso node por clase (setUpClass) con un lote de casos compartidos: los
tests son asserts Python sobre resultados precomputados (microsegundos), igual
que test_guard.py. Ningún test unitario lanza node.
"""
import importlib.util as _ilu
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
RAIZ = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
LIB = os.path.join(RAIZ, "adapters", "lib", "shell_guard.js")
CLAUDE = os.path.join(RAIZ, "adapters", "claude", "harness.py")
HOOK = os.path.join(RAIZ, "adapters", "claude", "hook.js")


def _cargar(nombre, ruta):
    spec = _ilu.spec_from_file_location(nombre, ruta)
    mod = _ilu.module_from_spec(spec)
    sys.modules[nombre] = mod
    spec.loader.exec_module(mod)
    return mod


claude = _cargar("harness_claude_statuspy", CLAUDE)
import harness as puerto  # noqa: E402

# Casos compartidos: los mismos para la regla pura, el guard de opencode y el
# mapeo del payload de Claude. `bloquea` es el veredicto esperado.
CASOS = [
    ("S1", "bash", {"command": "python3 -c \"open('epic-x/STATUS.md','w')\""}, True),
    ("S2", "bash", {"command": "sed -i s/a/b/ epic-x/STATUS.md"}, True),
    ("S3", "bash", {"command": "echo x > epic-x/STATUS.md"}, True),
    ("S4", "bash", {"command": "printf x >> epic-x/STATUS.md"}, True),
    ("S5", "bash", {"command": "cat /gestion/epic-calidad-tests/STATUS.md | tee epic-x/STATUS.md"}, True),
    ("S6", "shell", {"command": "python3 -c \"open('/gestion/epic-x/STATUS.md','a')\""}, True),
    ("S7", "bash", {"command": "cd /gestion && echo x > epic-x/STATUS.md"}, True),
    ("A1", "bash", {"command": "python3 scripts/status.py marcar /gestion T-1 reported"}, False),
    ("A2", "bash", {"command": "cat epic-x/STATUS.md"}, False),
    ("A3", "bash", {"command": "grep -n x epic-x/STATUS.md"}, False),
    ("A4", "bash", {"command": "sed -n '1p' epic-x/STATUS.md"}, False),
    ("A5", "bash", {"command": "echo 'epic-x/STATUS.md'"}, False),
    ("A6", "bash", {"command": "python3 -c \"open('epic-x/STATUS.md')\""}, False),
    ("A7", "bash", {"command": "git diff -- epic-x/STATUS.md"}, False),
    ("A8", "bash", {"command": "python3 scripts/relay.py status marcar /gestion T-1 reported"}, False),
    ("A9", "bash", {"command": "python3 scripts/board/status.py marcar /gestion T-1 reported"}, False),
    ("S8", "bash", {"command": "python3 scripts/relay.py status && echo x > epic-x/STATUS.md"}, True),
    ("E1", "edit", {"path": "epic-x/STATUS.md"}, True),
    ("E2", "write", {"path": "/gestion/epic-calidad-tests/STATUS.md"}, True),
    ("E3", "edit", {"path": "STATUS.md"}, False),
    ("E4", "write", {"path": "epic-x/OTRO.md"}, False),
]

LOTE = """
import { statusSoloStatuspyEvento, statusSoloStatuspy, esRutaStatus } from "file://LIB";
import { crear } from "file://HOOK";
const eventoDesdeClaude = crear().traducir;
const casos = JSON.parse(process.env.CASOS_STATUS);
const salida = casos.map(c => {
  const evento = { tool: c.tool, input: c.input, sessionID: "ses-test" };
  const disparo = statusSoloStatuspyEvento(evento);
  const payload = { tool_name: c.tool === "shell" ? "Bash" : c.tool,
                    tool_input: c.input, cwd: "/gestion", session_id: "ses-test" };
  const traducido = eventoDesdeClaude(payload);
  return {
    id: c.id,
    bloquea: disparo !== null,
    disparo: disparo,
    guard: c.tool === "bash" || c.tool === "shell"
      ? statusSoloStatuspy(c.input.command || "", c.input.workdir || "") : null,
    claude: statusSoloStatuspyEvento(traducido) !== null,
    ruta: esRutaStatus(c.input.path || ""),
  };
});
console.log(JSON.stringify(salida));
"""


class ReglaCompartidaTest(unittest.TestCase):
    """Un node para toda la clase; cada test solo compara resultados."""

    @classmethod
    def setUpClass(cls):
        script = LOTE.replace("file://LIB", Path(LIB).as_uri()).replace("file://HOOK", Path(HOOK).as_uri())
        out = subprocess.run(["node", "--input-type=module", "-e", script],
                             env={**os.environ, "CASOS_STATUS": json.dumps(
                                 [{"id": i, "tool": t, "input": d} for i, t, d, _ in CASOS])},
                             capture_output=True, text=True, timeout=60)
        assert out.returncode == 0, out.stderr
        cls.resultados = {f["id"]: f for f in json.loads(out.stdout)}

    def test_candados_rojo_sin_fix(self):
        for cid, _, _, esperado in CASOS:
            if esperado:
                with self.subTest(caso=cid):
                    self.assertTrue(self.resultados[cid]["bloquea"], cid)

    def test_statuspy_y_lecturas_pasan(self):
        for cid, _, _, esperado in CASOS:
            if not esperado:
                with self.subTest(caso=cid):
                    self.assertFalse(self.resultados[cid]["bloquea"], cid)

    def test_opencode_y_claude_dan_el_mismo_veredicto(self):
        for cid, tool, _, esperado in CASOS:
            with self.subTest(caso=cid):
                self.assertEqual(self.resultados[cid]["bloquea"], esperado)
                self.assertEqual(self.resultados[cid]["claude"], esperado, cid)
                if tool in ("bash", "shell"):
                    self.assertEqual(self.resultados[cid]["guard"] is not None, esperado, cid)

    def test_mencion_no_es_escritura_y_ruta_epic(self):
        self.assertFalse(self.resultados["A5"]["bloquea"])
        self.assertTrue(self.resultados["E1"]["ruta"])
        self.assertFalse(self.resultados["E3"]["ruta"])


class HookClaudeTest(unittest.TestCase):
    def test_instalar_guard_sin_la_regla_instala_el_guard_completo(self):
        # DEV-CLAUDE-GUARD: claude declara GUARD; sin GUARD declarado, NoSoportado.
        with tempfile.TemporaryDirectory() as repo:
            h = claude.crear(repo)
            self.assertIn(puerto.GUARD, h.capacidades)
            self.assertIn("guard", Path(h.instalar_guard(repo)).read_text())
            with self.assertRaises(puerto.NoSoportado):
                claude.crear(repo, capacidades={puerto.BASICA}).instalar_guard(repo)

    def test_instalar_guard_con_la_regla_instala_el_hook(self):
        with tempfile.TemporaryDirectory() as repo:
            h = claude.crear(repo)
            self.assertEqual(h.instalar_guard(repo, reglas=["status-solo-statuspy"]),
                             os.path.join(repo, ".claude", "settings.json"))
            datos = json.loads(Path(h.instalar_guard(repo, reglas=["status-solo-statuspy"])).read_text())
            hooks = datos["hooks"]["PreToolUse"]
            self.assertEqual(len(hooks), 1)  # idempotente
            self.assertIn("Edit", hooks[0]["matcher"])
            self.assertIn("Bash", hooks[0]["matcher"])
            cmd = hooks[0]["hooks"][0]["command"]
            self.assertIn("enforceStatusSoloStatuspy", cmd)
            self.assertIn("eventoDesdeClaude", cmd)
            self.assertIn("shell_guard.js", cmd)
            self.assertIn("status-solo-statuspy", cmd)

    def test_hook_conserva_hooks_ajenos(self):
        with tempfile.TemporaryDirectory() as repo:
            ruta = Path(repo) / ".claude" / "settings.json"
            ruta.parent.mkdir(parents=True)
            previo = {"hooks": {"PreToolUse": [{"hooks": [
                {"type": "command", "command": "guard pre"}]}]}}
            ruta.write_text(json.dumps(previo) + "\n", encoding="utf-8")
            claude.crear(repo).instalar_guard(repo, reglas=["status-solo-statuspy"])
            actual = json.loads(ruta.read_text(encoding="utf-8"))
            self.assertEqual(actual["hooks"]["PreToolUse"][0], previo["hooks"]["PreToolUse"][0])
            self.assertEqual(len(actual["hooks"]["PreToolUse"]), 2)


if __name__ == "__main__":
    unittest.main()
