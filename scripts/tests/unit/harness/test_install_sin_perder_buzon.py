"""INSTALL-SIN-PERDER-BUZON: conectar el ancla no borra el hook de buzón.

Antes del fix, `harness.conectar_ancla_archivo` quitaba TODO hook cuyo comando
contenía `AGENT_RELAY_BUZON=` en cualquier evento. En este repo `.codex/hooks.json`
y `.claude/settings.local.json` traen exactamente ese hook (`inbox.py hook`):
correr `install` lo borraba. El candado usa una copia de esa estructura con el
doble `escribir=` (sin archivos reales ni procesos).
"""
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..", "..")
sys.path.insert(0, SCRIPTS)
import harness as puerto  # noqa: E402

ANCLA = "python3 /ruta/relay.py ancla"
BUZON = "AGENT_RELAY_BUZON=claude python3 /ruta/inbox.py hook /gestion/inbox"
COMPACTO = "printf '[compactación] recarga de contexto'"

# Copia de la estructura real de hooks de este repo (decisión Fable §2.2):
# el buzón está en SessionStart y UserPromptSubmit, junto al printf de
# compactación y a claves ajenas como `permissions`.
HOOKS_REPO = {
    "hooks": {
        "SessionStart": [
            {"hooks": [{"type": "command", "command": BUZON}]},
            {"matcher": "compact",
             "hooks": [{"type": "command", "command": COMPACTO}]},
        ],
        "UserPromptSubmit": [
            {"hooks": [{"type": "command", "command": BUZON}]},
        ],
    },
    "permissions": {"allow": ["Bash(codex exec -s danger-full-access *)"]},
}


def mandatos(datos):
    """Todos los comandos de hooks, en orden, del JSON fusionado."""
    return [h.get("command") for evento in (datos.get("hooks") or {}).values()
            if isinstance(evento, list) for e in evento if isinstance(e, dict)
            for h in (e.get("hooks") or []) if isinstance(h, dict)]


class InstallSinPerderBuzonTest(unittest.TestCase):
    def fusiona(self, relativo, veces=1):
        """Conecta sobre una copia del fixture; devuelve lo que `escribir` recibió."""
        with tempfile.TemporaryDirectory() as repo:
            ruta = os.path.join(repo, relativo)
            os.makedirs(os.path.dirname(ruta), exist_ok=True)
            captura = {}
            with open(ruta, "w", encoding="utf-8") as f:
                texto = json.dumps(HOOKS_REPO, indent=2, ensure_ascii=False) + "\n"
                f.write(texto)
            for _ in range(veces):
                # Realimenta lo escrito: simula `install` dos veces sobre el
                # mismo archivo, sin tocar archivos del repo real.
                with open(ruta, "w", encoding="utf-8") as f:
                    f.write(texto)
                captura.clear()

                def escribir(ruta_escrita, contenido):
                    captura["ruta"] = ruta_escrita
                    captura["texto"] = contenido

                self.assertTrue(puerto.conectar_ancla_archivo(
                    repo, relativo, ANCLA, escribir=escribir))
                if captura:
                    self.assertEqual(captura["ruta"], ruta)
                    texto = captura["texto"]
                # Sin captura: el texto no cambió (conectar idempotente).
            return json.loads(texto)

    def test_conserva_el_hook_de_buzon_en_claude_y_codex(self):
        for relativo in (".claude/settings.json", ".codex/hooks.json"):
            with self.subTest(archivo=relativo):
                actual = self.fusiona(relativo)
                cmds = mandatos(actual)
                self.assertEqual(cmds.count(BUZON), 2, cmds)
                self.assertEqual(cmds.count(COMPACTO), 1, cmds)
                self.assertEqual(actual["permissions"], HOOKS_REPO["permissions"])

    def test_ancla_queda_una_sola_vez_tras_conectar_dos_veces(self):
        for relativo in (".claude/settings.json", ".codex/hooks.json"):
            with self.subTest(archivo=relativo):
                actual = self.fusiona(relativo, veces=2)
                cmds = mandatos(actual)
                self.assertEqual(cmds.count(ANCLA), 1, cmds)
                self.assertEqual(cmds.count(BUZON), 2, cmds)

    def test_ruta_real_de_los_adapters_conserva_el_buzon(self):
        base = os.path.join(HERE, "..", "..", "..", "..", "adapters")
        for nombre, relativo in (("claude", ".claude/settings.json"),
                                 ("codex", ".codex/hooks.json")):
            with self.subTest(adapter=nombre), tempfile.TemporaryDirectory() as repo:
                ruta = os.path.join(repo, relativo)
                os.makedirs(os.path.dirname(ruta), exist_ok=True)
                with open(ruta, "w", encoding="utf-8") as f:
                    f.write(json.dumps(HOOKS_REPO, indent=2, ensure_ascii=False) + "\n")
                self.assertTrue(puerto.conectar_ancla(repo, ANCLA, nombre, base))
                with open(ruta, encoding="utf-8") as f:
                    cmds = mandatos(json.load(f))
                self.assertEqual(cmds.count(BUZON), 2, cmds)
                self.assertEqual(cmds.count(ANCLA), 1, cmds)


if __name__ == "__main__":
    unittest.main()
