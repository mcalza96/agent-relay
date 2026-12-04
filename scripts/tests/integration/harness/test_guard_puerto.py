"""GUARD-PUERTO: hook PreToolUse de Claude y declaración de ausencia de Codex.

La política vive una sola vez en `adapters/lib/shell_guard.js`. Los tests de
configuración y de declaración son unitarios; el lote que corre el hook real
con node está marcado `@integracion` (protocolo de tests, QTEST-6).
"""
import importlib.util as _ilu
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest

from integracion import integracion
from worktree_fixture import lento

HERE = os.path.dirname(os.path.abspath(__file__))
RAIZ = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
import harness as puerto  # noqa: E402

SHELL_JS = Path(RAIZ, "adapters", "lib", "shell_guard.js")
HOOK_JS = Path(RAIZ, "adapters", "claude", "hook.js")


def _cargar(nombre, ruta):
    spec = _ilu.spec_from_file_location(nombre, ruta)
    mod = _ilu.module_from_spec(spec)
    sys.modules[nombre] = mod
    spec.loader.exec_module(mod)
    return mod


claude = _cargar("harness_claude_guard_puerto",
                 os.path.join(RAIZ, "adapters", "claude", "harness.py"))
codex = _cargar("harness_codex_guard_puerto",
                os.path.join(RAIZ, "adapters", "codex", "harness.py"))


class ConfigClaudeTest(unittest.TestCase):
    """El hook se instala, pero la matriz no se finge verificada."""

    def test_sin_reglas_instala_el_guard(self):
        # DEV-CLAUDE-GUARD: verificado; el dev lo lleva por --settings.
        with tempfile.TemporaryDirectory() as repo:
            h = claude.crear(repo)
            self.assertIn(puerto.GUARD, h.capacidades)
            ruta = h.instalar_guard(repo)
            self.assertIn("guard-puerto", Path(ruta).read_text(encoding="utf-8"))

    def test_lista_completa_instala_un_solo_hook_compartido(self):
        with tempfile.TemporaryDirectory() as repo:
            ruta = claude.crear(repo).instalar_guard(repo, reglas=[claude._MARCA_HOOK_GUARD])
            self.assertEqual(ruta, os.path.join(repo, ".claude", "settings.json"))
            datos = json.loads(Path(ruta).read_text(encoding="utf-8"))
            entradas = datos["hooks"]["PreToolUse"]
            self.assertEqual(len(entradas), 1)
            self.assertIn("Bash", entradas[0]["matcher"])
            self.assertIn("Edit", entradas[0]["matcher"])
            cmd = entradas[0]["hooks"][0]["command"]
            for texto in (claude._MARCA_HOOK_GUARD, "hookClaudeGuard",
                          "eventoDesdeClaude", "shell_guard.js"):
                self.assertIn(texto, cmd)
            # Las reglas no se copian en el command: una sola definición posible.
            for regla in ("pm-sesion-directa", "mensaje-dolar", "status-solo-statuspy"):
                self.assertNotIn(f"bloqueado: {regla}", cmd)

    def test_idempotente_y_conserva_hooks_ajenos(self):
        with tempfile.TemporaryDirectory() as repo:
            ruta = Path(repo, ".claude", "settings.json")
            ruta.parent.mkdir(parents=True)
            previo = {"hooks": {"PreToolUse": [{"hooks": [
                {"type": "command", "command": "guard pre"}]}]}}
            ruta.write_text(json.dumps(previo) + "\n", encoding="utf-8")
            h = claude.crear(repo)
            h.instalar_guard(repo, reglas=[claude._MARCA_HOOK_GUARD])
            h.instalar_guard(repo, reglas=[claude._MARCA_HOOK_GUARD])
            actual = json.loads(ruta.read_text(encoding="utf-8"))
            entradas = actual["hooks"]["PreToolUse"]
            self.assertEqual(len(entradas), 2)
            self.assertEqual(entradas[0], previo["hooks"]["PreToolUse"][0])

    def test_lista_parcial_no_instala_nada(self):
        with tempfile.TemporaryDirectory() as repo:
            with self.assertRaises(ValueError):
                claude.crear(repo).instalar_guard(repo, reglas=["pm-sesion-directa"])
            self.assertFalse(Path(repo, ".claude", "settings.json").exists())


class DeclaracionCodexTest(unittest.TestCase):
    """Codex declara ausencia: no escribe hooks ni finge la capacidad."""

    def test_instalar_guard_declara_ausente_y_cita_el_hook_global(self):
        with tempfile.TemporaryDirectory() as repo:
            h = codex.crear(repo)
            with self.assertRaises(puerto.NoSoportado) as ctx:
                h.instalar_guard(repo)
            mensaje = str(ctx.exception)
            self.assertIn("guard ausente", mensaje)
            self.assertIn("hook global de git", mensaje)
            self.assertIn("control-git-2026-11-20.md", mensaje)
            self.assertFalse(Path(repo, ".codex", "hooks.json").exists())

    def test_matrices_no_se_promueven_en_este_ticket(self):
        # API real (F2): `CAPACIDADES` es el frozenset de verificadas
        # (pertenencia); el dict de estados es `MATRIZ`. GUARD no se promueve:
        # no entra en las verificadas y su estado conserva el ticket literal.
        self.assertIn(puerto.GUARD, claude.CAPACIDADES)  # DEV-CLAUDE-GUARD
        self.assertEqual(claude.MATRIZ[puerto.GUARD]["estado"], "verificado")
        self.assertNotIn(puerto.GUARD, codex.CAPACIDADES)
        self.assertEqual(codex.MATRIZ[puerto.GUARD],
                         {"estado": "pendiente", "ticket": "GUARD-CODEX"})


class ReglaCompartidaTest(unittest.TestCase):
    """El despachante delega: no define ni emite reglas nuevas."""

    def test_despacha_cada_enforce_una_sola_vez(self):
        fuente = SHELL_JS.read_text(encoding="utf-8")
        entradas = HOOK_JS.read_text(encoding="utf-8")
        self.assertIn("export function aplicarReglasCompartidas", fuente)
        self.assertIn("const guard", entradas)
        self.assertIn("const estado", entradas)
        cuerpo = fuente[fuente.index("export function aplicarReglasCompartidas"):
                        fuente.index("// Las entradas de hook")]
        # `enforceSesionRelevada` y `enforceStatusSoloStatuspy` se aplican en
        # las dos ramas (edit/write y shell), en el mismo orden que guard.js.
        for nombre in ("enforcePmSession", "enforceMensajeBuzon", "enforceSkillInstalada",
                       "enforceSesionSoloPo", "enforcePublicarSoloDueno",
                       "enforceMergearSoloPo"):
            self.assertEqual(cuerpo.count(nombre + "("), 1, nombre)
        for nombre in ("enforceSesionRelevada", "enforceStatusSoloStatuspy"):
            self.assertEqual(cuerpo.count(nombre + "("), 2, nombre)
        self.assertNotIn("logBloqueo(", cuerpo)


@integracion
@lento('node real: corre el hook PreToolUse instalado contra shell_guard.js')
class HookConNodeTest(unittest.TestCase):
    """Corre el command instalado: mismo node, mismo JS, distintos harness."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="guard-puerto-")
        cls.repo = os.path.join(cls._tmp.name, "repo")
        os.makedirs(os.path.join(cls.repo, "inbox"))
        ruta = claude.crear(cls.repo).instalar_guard(cls.repo, reglas=[claude._MARCA_HOOK_GUARD])
        datos = json.loads(Path(ruta).read_text(encoding="utf-8"))
        cls.command = datos["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        cls.casos = [
            ("status-shell", {"tool_name": "Bash", "tool_input": {"command":
             "python3 -c \"open('epic-x/STATUS.md','w')\""}}, "status-solo-statuspy"),
            ("status-edit", {"tool_name": "Edit", "tool_input": {"file_path":
             "epic-x/STATUS.md"}}, "status-solo-statuspy"),
            ("pm-directo", {"tool_name": "Bash", "tool_input": {"command":
             "opencode run --title PM-x"}}, "pm-sesion-directa"),
            ("dolar", {"tool_name": "Bash", "tool_input": {"command":
             'python3 inbox.py send /gestion --to PM-x --from dev-x "US$0,40"'}},
             "mensaje-dolar"),
            ("lectura", {"tool_name": "Bash", "tool_input": {"command": "cat /tmp/lectura.txt"}}, None),
        ]

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def _correr(self, payload):
        evento = dict(payload, cwd=self.repo, session_id="ses-test")
        return subprocess.run(shlex.split(self.command), input=json.dumps(evento),
                              capture_output=True, text=True, timeout=30, cwd=self.repo)

    def test_hook_bloquea_y_registra_cada_regla(self):
        for nombre, payload, regla in self.casos:
            with self.subTest(caso=nombre):
                out = self._correr(payload)
                if regla is None:
                    self.assertEqual(out.returncode, 0, out.stderr)
                    self.assertEqual(out.stderr, "")
                else:
                    self.assertEqual(out.returncode, 2, out.stderr)
                    self.assertIn(f"bloqueado: {regla}", out.stderr)
        lineas = Path(self.repo, "inbox", ".bloqueos.log").read_text(encoding="utf-8")
        for regla in ("status-solo-statuspy", "pm-sesion-directa", "mensaje-dolar"):
            self.assertIn(f" {regla}\n", lineas)
        self.assertNotIn("cat /tmp/lectura.txt", lineas)


if __name__ == "__main__":
    unittest.main()
