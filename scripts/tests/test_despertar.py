"""Reparto buzon->driver (EJEC-0H): registro unico, migracion y despacho.

Determinista: drivers falsos en un adapters temporal (DESPERTAR_ADAPTERS),
sin CLIs reales. La deteccion de app usa el `es_de_app` real del driver de
0D con transcript sintetico (CLAUDE_PROJECTS_DIR aislado): aqui solo se
prueba que el despachador la aplica, no el mecanismo (cubierto en 0D).
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import despertar  # noqa: E402
import inbox  # noqa: E402

FAKE_DRIVER = "#!/usr/bin/env python3\nimport sys\nprint('woke-' + sys.argv[2])\n"


class DespertarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.adapt = os.path.join(self.tmp.name, "adapters")
        os.makedirs(self.adapt)
        self._env = mock.patch.dict(os.environ, {"DESPERTAR_ADAPTERS": self.adapt})
        self._env.start()
        self.addCleanup(self._env.stop)
        self.addCleanup(self.tmp.cleanup)

    def driver_falso(self, harness):
        d = os.path.join(self.adapt, harness)
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "wake.py"), "w", encoding="utf-8") as f:
            f.write(FAKE_DRIVER)

    def test_registrar_guarda_y_el_relevo_gana_el_ultimo(self):
        despertar.registrar_sesion(self.root, "PM-a", "demo", "s1")
        despertar.registrar_sesion(self.root, "PM-a", "demo", "s2")
        with open(os.path.join(self.root, ".sessions.json"), encoding="utf-8") as f:
            self.assertEqual(json.load(f), {"PM-a": {"harness": "demo", "id": "s2"}})

    def test_registrar_normaliza_el_buzon(self):
        entry = despertar.registrar_sesion(self.root, "PM-auditoría", "demo", "s1")
        self.assertEqual(entry, {"harness": "demo", "id": "s1"})
        self.assertEqual(despertar.resolver(self.root, "PM-auditoría"), ("demo", "s1"))

    def test_registrar_rechaza_opencode_con_el_comando_propio(self):
        with self.assertRaisesRegex(ValueError, r"wake\.py --pm"):
            despertar.registrar_sesion(self.root, "PM-a", "opencode", "s1")
        self.assertFalse(os.path.exists(os.path.join(self.root, ".sessions.json")))

    def test_registrar_rechaza_harness_malo_sesion_vacia_y_buzon_malo(self):
        with self.assertRaises(ValueError):
            despertar.registrar_sesion(self.root, "PM-a", "Harness Raro!", "s1")
        with self.assertRaises(ValueError):
            despertar.registrar_sesion(self.root, "PM-a", "demo", "  ")
        with self.assertRaises(ValueError):
            despertar.registrar_sesion(self.root, "buzon??", "demo", "s1")

    def test_migrar_trae_los_tres_legados_y_gana_el_mas_reciente(self):
        viejo, nuevo = 1_700_000_000, 1_800_000_000
        pm = os.path.join(self.root, ".pm-sessions.json")
        with open(pm, "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "s-op"},
                       "PM-viejo": {"id": "s-op-viejo"},
                       "PM-pend": {"id": "s-x", "creating": True}}, f)
        claude = os.path.join(self.root, ".claude-sessions.json")
        with open(claude, "w", encoding="utf-8") as f:
            json.dump({"PM-b": "s-cl", "PM-viejo": "s-cl-nuevo"}, f)
        codex = os.path.join(self.root, ".codex-sessions.json")
        with open(codex, "w", encoding="utf-8") as f:
            json.dump({"PM-c": "s-cx"}, f)
        os.utime(pm, (viejo, viejo))
        os.utime(claude, (nuevo, nuevo))
        os.utime(codex, (nuevo, nuevo))
        records = despertar.migrar(self.root)
        self.assertEqual(records["PM-a"], {"harness": "opencode", "id": "s-op"})
        self.assertEqual(records["PM-b"], {"harness": "claude", "id": "s-cl"})
        self.assertEqual(records["PM-c"], {"harness": "codex", "id": "s-cx"})
        self.assertEqual(records["PM-viejo"], {"harness": "claude", "id": "s-cl-nuevo"})
        self.assertNotIn("PM-pend", records)  # alta pendiente: aun no es sesion
        # idempotente y sin borrar legados
        self.assertEqual(despertar.migrar(self.root), records)
        for path in (pm, claude, codex):
            self.assertTrue(os.path.isfile(path))

    def test_migrar_no_toca_pm_sessions_ni_lo_ya_registrado(self):
        # Candado de open_line (PR 67): su fuente (.pm-sessions.json) no cambia
        # por el reparto; y el relevo nunca lo pisa la migracion.
        pm = os.path.join(self.root, ".pm-sessions.json")
        with open(pm, "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "s-op"}}, f)
        with open(pm, "rb") as f:
            antes = f.read()
        despertar.registrar_sesion(self.root, "PM-a", "demo", "s-nueva")
        despertar.registrar_sesion(self.root, "PM-b", "demo", "s-b")
        with open(pm, "rb") as f:
            self.assertEqual(f.read(), antes)
        self.assertEqual(despertar.resolver(self.root, "PM-a"), ("demo", "s-nueva"))

    def test_despacho_llama_al_driver_del_registro(self):
        self.driver_falso("demo")
        despertar.registrar_sesion(self.root, "PM-a", "demo", "s1")
        llamadas = []

        def correr(cmd):
            llamadas.append(cmd)
            return types.SimpleNamespace(returncode=0, stdout="woke-PM-a\n", stderr="")

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc, linea = despertar.despertar(self.root, "PM-a", correr=correr)
        self.assertEqual(rc, 0)
        self.assertIsNone(linea)
        self.assertEqual(llamadas, [[sys.executable,
                                     os.path.join(self.adapt, "demo", "wake.py"),
                                     self.root, "PM-a"]])
        self.assertEqual(out.getvalue(), "woke-PM-a\n")

    def test_sin_registro_no_despierta(self):
        rc, linea = despertar.despertar(self.root, "PM-nadie", correr=self.fail)
        self.assertEqual(rc, 0)
        self.assertIn("no hay sesion registrada", linea)

    def test_sin_driver_cae_a_hook_y_deja_linea(self):
        despertar.registrar_sesion(self.root, "PM-a", "sin-driver", "s1")
        rc, linea = despertar.despertar(self.root, "PM-a", correr=self.fail)
        self.assertEqual(rc, 0)
        self.assertIn("sin driver", linea)
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("sin driver", f.read())

    def test_sesion_de_app_cae_a_hook(self):
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("DESPERTAR_ADAPTERS", None)
            # sid sin transcript: desconocido cuenta como app (0D)
            self.assertTrue(despertar.sesion_es_de_app("claude", "sid-que-no-existe"))
            self.assertFalse(despertar.sesion_es_de_app("demo", "sid-que-no-existe"))
        despertar.registrar_sesion(self.root, "PM-a", "claude", "sid-que-no-existe")
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("DESPERTAR_ADAPTERS", None)
            rc, linea = despertar.despertar(self.root, "PM-a", correr=self.fail)
        self.assertEqual(rc, 0)
        self.assertIn("sesion de app", linea)

    def test_es_de_app_reconoce_sesion_cli_sintetica(self):
        casa = os.path.join(self.tmp.name, "claude-home", "projects", "proj")
        os.makedirs(casa)
        sid = "11111111-2222-4333-8444-555555555555"
        with open(os.path.join(casa, sid + ".jsonl"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"type": "user", "entrypoint": "sdk-cli",
                                "turnOrigin": "sdk", "promptSource": "sdk",
                                "message": {"role": "user", "content": "hola"}}) + "\n")
        with mock.patch.dict(os.environ, {"CLAUDE_PROJECTS_DIR":
                                           os.path.join(self.tmp.name, "claude-home", "projects")}):
            with mock.patch.dict(os.environ, {}, clear=False):
                os.environ.pop("DESPERTAR_ADAPTERS", None)
                self.assertFalse(despertar.sesion_es_de_app("claude", sid))

    def test_cli_despierta_e_imprime_lo_del_driver(self):
        self.driver_falso("demo")
        despertar.registrar_sesion(self.root, "PM-a", "demo", "s1")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(despertar.main([self.root, "PM-a"]), 0)
        self.assertEqual(out.getvalue().strip(), "woke-PM-a")

    def test_cli_sin_registro_imprime_skipped(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(despertar.main([self.root, "PM-a"]), 0)
        self.assertIn("no hay sesion registrada", out.getvalue())

    def test_cli_rechaza_args_malos(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(despertar.main([]), 2)
            self.assertEqual(despertar.main([self.root, "mala??"]), 2)

    def test_reap_pasa_al_driver_opencode(self):
        watchdog = os.path.join(self.adapt, "opencode")
        os.makedirs(watchdog)
        with open(os.path.join(watchdog, "wake.py"), "w", encoding="utf-8") as f:
            f.write("import sys\nprint('reap-paso ' + ' '.join(sys.argv[1:]))\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(despertar.main(["--reap", "/tmp/repo-x"]), 0)
        self.assertIn("--reap /tmp/repo-x", out.getvalue())
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(despertar.main(["--reap"]), 2)

    def test_inbox_registrar_por_cli(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(inbox.main(["registrar", self.root, "PM-a",
                                         "--harness", "demo", "--sesion", "s1"]), 0)
        self.assertIn("PM-a: demo s1", out.getvalue())
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(inbox.main(["registrar", self.root, "PM-a",
                                         "--harness", "opencode", "--sesion", "s1"]), 2)
        self.assertIn("wake.py --pm", err.getvalue())


if __name__ == "__main__":
    unittest.main()
