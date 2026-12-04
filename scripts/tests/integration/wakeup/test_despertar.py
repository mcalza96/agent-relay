"""Reparto por el puerto con el unico `.pm-sessions.json` (EJEC-0H r3 + R2 M-432).

Sin cuarto archivo: normaliza in-situ (plano o sin harness = opencode) y
borra los legados. Alta por `registrar` con relevo, reparto al puerto del
harness (`Harness.encontrar/estado/enviar`), caida a hook+check sin puerto, y
punta a punta con un codex falso.
"""
import contextlib
import io
import json
import os
import stat
import sys
import tempfile
import threading
import unittest
from integracion import PLAZO_ARRANQUE_HIJO, salta_en_rapido
from worktree_fixture import lento, reloj_simulado  # noqa: E402
import unittest.mock  # noqa: F401  (patch.dict en el e2e)

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402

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
    log = os.path.join(tmp, "cola.log")
    binario = os.path.join(tmp, "codex")
    with open(binario, "w") as f:
        f.write("#!/bin/sh\necho \"cola $@\" >> \"$FAKE_CODEX_LOG\"\nexit 0\n")
    os.chmod(binario, os.stat(binario).st_mode | stat.S_IXUSR)
    return binario, log


def esperar_log(ruta, tope=PLAZO_ARRANQUE_HIJO, paso=0.02):
    """Espera acotada a que aparezca `ruta`, sin `time.sleep` (T2).

    El reloj simulado lleva el tope y `Event.wait` hace la espera real con el
    mismo paso, para que el CLI desacoplado alcance a escribir el log.
    """
    reloj = reloj_simulado()
    senal = threading.Event()  # nunca se setea: `wait` vence tras `paso`

    def listo():
        senal.wait(paso)
        return os.path.exists(ruta)

    return reloj.esperar(listo, tope=tope, paso=paso)


class MigracionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def test_normaliza_el_unico_absorbe_y_borra(self):
        legados(self.root, pm={"PM-a": {"id": "ses-a"}, "PM-p": "ses-plana"},
                claude={"PM-b": "sid-b"}, codex={"PM-c": "hilo-c"})
        records = despertar.migrar(self.root)
        self.assertEqual(records, {"PM-a": {"harness": "opencode", "id": "ses-a"},
                                   "PM-p": {"harness": "opencode", "id": "ses-plana"},
                                   "PM-b": {"harness": "claude", "id": "sid-b"},
                                   "PM-c": {"harness": "codex", "id": "hilo-c"}})
        self.assertTrue(os.path.exists(os.path.join(self.root, ".pm-sessions.json")),
                        "el unico reutiliza .pm-sessions.json")
        for nombre in (".claude-sessions.json", ".codex-sessions.json"):
            self.assertFalse(os.path.exists(os.path.join(self.root, nombre)),
                             f"el legado {nombre} sigue en pie")
        with open(os.path.join(self.root, pm_sessions.REGISTRY), encoding="utf-8") as f:
            self.assertEqual(json.load(f), records)
        self.assertEqual(pm_sessions.REGISTRY, ".pm-sessions.json")

    def test_lo_ya_registrado_gana_ante_legados_y_es_idempotente(self):
        legados(self.root, pm={"PM-a": {"id": "ses-vieja"}},
                codex={"PM-a": "hilo-nuevo"})
        viejo = os.path.join(self.root, ".pm-sessions.json")
        nuevo = os.path.join(self.root, ".codex-sessions.json")
        os.utime(viejo, (1_000_000_000, 1_000_000_000))
        os.utime(nuevo, (1_800_000_000, 1_800_000_000))
        records = despertar.migrar(self.root)
        self.assertEqual(records["PM-a"], {"harness": "opencode", "id": "ses-vieja"})
        self.assertEqual(despertar.migrar(self.root), records)

    def test_sin_nada_que_hacer_no_reescribe(self):
        legados(self.root, pm={"PM-a": {"harness": "opencode", "id": "ses-a"}})
        unico = os.path.join(self.root, ".pm-sessions.json")
        antes = os.path.getmtime(unico)
        self.assertEqual(despertar.migrar(self.root),
                         {"PM-a": {"harness": "opencode", "id": "ses-a"}})
        self.assertEqual(os.path.getmtime(unico), antes)

    def test_alta_pendiente_y_legado_roto_no_migran(self):
        legados(self.root, pm={"PM-a": {"id": "ses-a", "creating": True}},
                claude="no-un-dict")
        with open(os.path.join(self.root, ".codex-sessions.json"), "w") as f:
            f.write("{mal json")
        self.assertEqual(despertar.migrar(self.root),
                         {"PM-a": {"id": "ses-a", "harness": "opencode", "creating": True}})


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
            pm_sessions.save(self.root, {"PM-a": {"id": "ses-1"},
                                          "PM-p": "ses-plana"})
        self.assertEqual(despertar.resolver(self.root, "PM-a"), ("opencode", "ses-1"))
        self.assertEqual(despertar.resolver(self.root, "PM-p"), ("opencode", "ses-plana"))
        self.assertEqual(pm_sessions.sesion(self.root, "PM-p", "opencode"), "ses-plana")
        self.assertIsNone(pm_sessions.sesion(self.root, "PM-p", "codex"))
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


class PuertoFalso:
    """Doble minimo del puerto para el reparto (sin procesos ni base real)."""

    def __init__(self, sid="hilo-1", ocupada=False, enviar=None):
        self.sid = sid
        self.ocupada = ocupada
        self.retorno_enviar = True if enviar is None else enviar
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "ocupada" if self.ocupada else "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        if isinstance(self.retorno_enviar, Exception):
            raise self.retorno_enviar
        return self.retorno_enviar


class RepartoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.falso = PuertoFalso()
        self.vistos = []

    def crear(self, harness, root):
        self.vistos.append((harness, root))
        return self.falso

    def registra(self, buzon, harness, sid):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(self.root, records)
        self.falso.sid = sid  # el puerto vigente coincide con el registro

    def despierta(self, buzon, **kw):
        return despertar.despertar(self.root, buzon, crear=self.crear, **kw)

    def test_reparte_por_el_puerto_del_harness(self):
        self.registra("PM-c", "codex", "hilo-1")
        inbox.send(self.root, "PM-c", "PO", "[encargo] M-1 haz X")
        rc, linea = self.despierta("PM-c")
        self.assertEqual(rc, 0)
        self.assertEqual(self.vistos, [("codex", self.root)])
        # el bucle compartido vuelve por mas y sale con nothing new unread;
        # la evidencia del wake va al log (igual que los drivers)
        self.assertEqual(linea, "nothing new unread")
        self.assertEqual(self.falso.enviados[0][0], "hilo-1")
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("woke hilo-1", f.read())

    def test_opencode_va_por_el_puerto(self):
        self.registra("PM-a", "opencode", "ses-1")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-2 haz Y")
        rc, linea = self.despierta("PM-a")
        self.assertEqual(rc, 0)
        self.assertEqual(self.vistos, [("opencode", self.root)])
        self.assertEqual(linea, "nothing new unread")
        self.assertEqual(self.falso.enviados[0][0], "ses-1")

    def test_sin_registro_cae_a_hook_check(self):
        rc, linea = self.despierta("PM-nadie")
        self.assertEqual(rc, 0)
        self.assertIn("hook+check", linea)
        self.assertEqual(self.vistos, [])

    def test_sin_puerto_cae_a_hook_check_y_deja_linea(self):
        self.registra("PM-f", "fabuloso", "sid-1")
        rc, linea = despertar.despertar(self.root, "PM-f")
        self.assertEqual(rc, 0)
        self.assertIn("sin puerto para fabuloso", linea)
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("sin puerto para fabuloso", f.read())

    def test_inbox_js_no_despierta(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            src = f.read()
        # DESPERTAR-POR-EVENTO / FONDO-A-EVENTOS: el despertar lo lanza `inbox.send`.
        self.assertNotIn('"despertar"', src)
        self.assertNotIn("despertar.py", src)
        self.assertNotIn("../adapters/opencode/wake.py", src)


@salta_en_rapido
@lento('codex falso lanzado por Popen con shell real y espera acotada del log')
class PuntaAPuntaCodexFalsoTest(unittest.TestCase):
    """Alta con harness=codex y despertar por su driver (el alta la hace
    `registrar`; el cableado en lanzar.py es [bloqueo] EJEC-0H)."""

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
            # WAKE-ARRANQUE: el CLI falso solo escribe `cola.log`, no crea un
            # turno real, así que `estado()` nunca informaría `ocupada`. El
            # driver codex confirma el arranque por su cuenta
            # (`turno_arranco`); se dobla la confirmación del núcleo para no
            # repetir esa espera sobre un proceso que no puede arrancar.
            with (unittest.mock.patch.object(despertar, "esperar_arranque",
                                             return_value=True),
                  contextlib.redirect_stdout(buf)):
                rc = despertar.main([root, "PM-codex"])
        self.assertEqual(rc, 0)
        self.assertIn("nothing new unread", buf.getvalue())
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("woke hilo-e2e", f.read())
        self.assertTrue(esperar_log(log), f"Codex falso no escribió cola.log en {PLAZO_ARRANQUE_HIJO} s")
        with open(log, encoding="utf-8") as f:
            cola = f.read()
        self.assertIn("exec resume hilo-e2e", cola)


if __name__ == "__main__":
    unittest.main()
