"""Reparto buzon->driver con registro unico (EJEC-0H).

Migracion que reemplaza (no suma): los tres legados se copian al unico y se
borran. Alta por `inbox.py registrar` con relevo, reparto al driver del
harness, caida a hook+check sin driver, y punta a punta con un codex falso
(sin Codex real): registrar harness=codex + despertar por el driver codex.
"""
import contextlib
import importlib.util
import io
import json
import os
import stat
import sys
import tempfile
import unittest
import unittest.mock  # noqa: F401  (patch.dict en el e2e)

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import despertar  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402

ADAPTERS = os.path.normpath(os.path.join(HERE, "..", "..", "adapters"))
INBOX_JS = os.path.join(ADAPTERS, "opencode", "inbox.js")


def legados(root, pm=None, claude=None, codex=None):
    if pm is not None:
        with open(os.path.join(root, ".pm-sessions.json"), "w") as f:
            json.dump(pm, f)
    if claude is not None:
        with open(os.path.join(root, ".claude-sessions.json"), "w") as f:
            json.dump(claude, f)
    if codex is not None:
        with open(os.path.join(root, ".codex-sessions.json"), "w") as f:
            json.dump(codex, f)


def codex_falso(tmp):
    """Un `codex` falso: acepta `queue --thread ...` y sale 0."""
    log = os.path.join(tmp, "cola.log")
    binario = os.path.join(tmp, "codex")
    with open(binario, "w") as f:
        f.write("#!/bin/sh\necho \"cola $@\" >> \"$FAKE_CODEX_LOG\"\nexit 0\n")
    os.chmod(binario, os.stat(binario).st_mode | stat.S_IXUSR)
    return binario, log


class MigracionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def test_copia_los_tres_y_los_borra(self):
        legados(self.root, pm={"PM-a": {"id": "ses-a"}},
                claude={"PM-b": "sid-b"}, codex={"PM-c": "hilo-c"})
        records = despertar.migrar(self.root)
        self.assertEqual(records, {"PM-a": {"harness": "opencode", "id": "ses-a"},
                                   "PM-b": {"harness": "claude", "id": "sid-b"},
                                   "PM-c": {"harness": "codex", "id": "hilo-c"}})
        for nombre in (".pm-sessions.json", ".claude-sessions.json",
                       ".codex-sessions.json"):
            self.assertFalse(os.path.exists(os.path.join(self.root, nombre)),
                             f"el legado {nombre} sigue en pie")
        with open(os.path.join(self.root, pm_sessions.REGISTRY), encoding="utf-8") as f:
            self.assertEqual(json.load(f), records)

    def test_ante_un_buzon_en_dos_legados_gana_el_mas_reciente(self):
        legados(self.root, pm={"PM-a": {"id": "ses-vieja"}},
                codex={"PM-a": "hilo-nuevo"})
        viejo = os.path.join(self.root, ".pm-sessions.json")
        nuevo = os.path.join(self.root, ".codex-sessions.json")
        os.utime(viejo, (1_000_000_000, 1_000_000_000))
        os.utime(nuevo, (1_800_000_000, 1_800_000_000))
        records = despertar.migrar(self.root)
        self.assertEqual(records["PM-a"], {"harness": "codex", "id": "hilo-nuevo"})

    def test_lo_ya_registrado_gana_y_es_idempotente(self):
        legados(self.root, codex={"PM-c": "hilo-viejo"})
        despertar.registrar_sesion(self.root, "PM-c", "codex", "hilo-nuevo")
        records = despertar.migrar(self.root)
        self.assertEqual(records["PM-c"], {"harness": "codex", "id": "hilo-nuevo"})
        self.assertEqual(despertar.migrar(self.root), records)

    def test_alta_pendiente_y_legado_roto_no_migran(self):
        legados(self.root, pm={"PM-a": {"id": "ses-a", "creating": True}},
                claude="no-un-dict")
        with open(os.path.join(self.root, ".codex-sessions.json"), "w") as f:
            f.write("{mal json")
        self.assertEqual(despertar.migrar(self.root), {})


class RegistrarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def test_alta_y_relevo(self):
        entry = despertar.registrar_sesion(self.root, "PM-c", "codex", "hilo-1")
        self.assertEqual(entry, {"harness": "codex", "id": "hilo-1"})
        entry = despertar.registrar_sesion(self.root, "PM-c", "codex", "hilo-2")
        self.assertEqual(entry["id"], "hilo-2")
        self.assertEqual(despertar.resolver(self.root, "PM-c"), ("codex", "hilo-2"))

    def test_opencode_sigue_con_su_alta_propia(self):
        with self.assertRaisesRegex(ValueError, "wake.py --pm"):
            despertar.registrar_sesion(self.root, "PM-a", "opencode", "ses-1")

    def test_rechaza_harness_y_sesion_malos(self):
        with self.assertRaisesRegex(ValueError, "harness invalido"):
            despertar.registrar_sesion(self.root, "PM-a", "¿cuál?", "hilo-1")
        with self.assertRaisesRegex(ValueError, "--sesion"):
            despertar.registrar_sesion(self.root, "PM-a", "codex", " ")
        with self.assertRaisesRegex(ValueError, "bad mailbox name"):
            despertar.registrar_sesion(self.root, "no existe!", "codex", "hilo-1")

    def test_sin_harness_legado_vale_opencode(self):
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {"PM-a": {"id": "ses-1"}})
        self.assertEqual(despertar.resolver(self.root, "PM-a"), ("opencode", "ses-1"))
        self.assertEqual(despertar.resolver(self.root, "PM-nadie"), (None, None))

    def test_cli_registrar_del_inbox(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(inbox.main(["registrar", self.root, "PM-c",
                                         "--harness", "codex", "--sesion", "hilo-9"]), 0)
        self.assertIn("PM-c: codex hilo-9", buf.getvalue())
        self.assertEqual(despertar.resolver(self.root, "PM-c"), ("codex", "hilo-9"))
        buf = io.StringIO()
        with contextlib.redirect_stderr(buf):
            rc = inbox.main(["registrar", self.root, "PM-a",
                             "--harness", "opencode", "--sesion", "ses-1"])
        self.assertEqual(rc, 2)
        self.assertIn("wake.py --pm", buf.getvalue())


class RepartoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.cmds = []

        class R:
            returncode = 0
            stdout = ""
            stderr = ""

        self.R = R

    def correr(self, cmd):
        self.cmds.append(cmd)
        return self.R()

    def registra(self, buzon, harness, sid):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(self.root, records)

    def test_reparte_al_driver_del_harness(self):
        self.registra("PM-c", "codex", "hilo-1")
        rc, linea = despertar.despertar(self.root, "PM-c", correr=self.correr)
        self.assertEqual((rc, linea), (0, None))
        self.assertEqual(self.cmds, [[sys.executable,
                                      os.path.join(ADAPTERS, "codex", "wake.py"),
                                      self.root, "PM-c"]])

    def test_opencode_va_a_su_driver(self):
        self.registra("PM-a", "opencode", "ses-1")
        rc, linea = despertar.despertar(self.root, "PM-a", correr=self.correr)
        self.assertEqual((rc, linea), (0, None))
        self.assertEqual(self.cmds[0][1],
                         os.path.join(ADAPTERS, "opencode", "wake.py"))

    def test_sin_registro_cae_a_hook_check(self):
        rc, linea = despertar.despertar(self.root, "PM-nadie", correr=self.correr)
        self.assertEqual(rc, 0)
        self.assertIn("hook+check", linea)
        self.assertEqual(self.cmds, [])

    def test_sin_driver_cae_a_hook_check_y_deja_linea(self):
        self.registra("PM-f", "fabuloso", "sid-1")
        rc, linea = despertar.despertar(self.root, "PM-f", correr=self.correr)
        self.assertEqual(rc, 0)
        self.assertIn("sin driver", linea)
        self.assertEqual(self.cmds, [])
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("sin driver para fabuloso", f.read())

    def test_inbox_js_invoca_al_despachador(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            src = f.read()
        self.assertIn('join(dirname(SCRIPT), "despertar.py")', src)
        self.assertNotIn("../adapters/opencode/wake.py", src)


class PuntaAPuntaCodexFalsoTest(unittest.TestCase):
    """`lanzar --harness codex` da de alta el thread con harness=codex y el
    despachador lo despierta por el driver codex: aqui el alta la hace
    `registrar` (el cableado en lanzar.py es [bloqueo] EJEC-0H) y el binario
    es falso."""

    def test_registrar_y_despertar_por_el_driver_codex(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        os.makedirs(root)
        falso, log = codex_falso(tmp.name)
        env = {"CODEX_BIN": falso, "CODEX_HOME": os.path.join(tmp.name, "codex-home"),
               "FAKE_CODEX_LOG": log}
        os.makedirs(env["CODEX_HOME"])
        with unittest.mock.patch.dict(os.environ, env):
            entry = despertar.registrar_sesion(root, "PM-codex", "codex", "hilo-e2e")
            self.assertEqual(entry, {"harness": "codex", "id": "hilo-e2e"})
            inbox.send(root, "PM-codex", "PO", "[encargo] EJEC-0H e2e con codex falso")
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = despertar.main([root, "PM-codex"])
        self.assertEqual(rc, 0)
        # El driver despierta y su retorno final cuenta lo nuevo restante (nada).
        self.assertIn("nothing new unread", buf.getvalue())
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("woke hilo-e2e", f.read())
        with open(log, encoding="utf-8") as f:
            cola = f.read()
        self.assertIn("hilo-e2e", cola)
        self.assertIn("--resume", cola)


if __name__ == "__main__":
    unittest.main()
