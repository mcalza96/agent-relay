"""Candados 1–12 de DESPERTAR-CON-MENSAJES: sin procesos reales, sin harness.

Cada测试方法 nombra el candado del ticket. Los dobles son el registro de
`.wakes.log` y el buzón en un temporal; nada de esto lanza sesiones.
"""
import datetime
import io
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import messaging.mailbox as inbox  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import wakeup.wake_core as nucleo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import wakeup.fresh_service as servicio_fresco  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

T0 = "2026-10-30 00:40 -0300"
LUEGO = datetime.datetime.strptime("2026-10-30 06:40 -0300", inbox.FMT)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        parche = mock.patch.object(inbox.proyectos, "suelto")
        self.suelto = parche.start()
        self.addCleanup(parche.stop)
        # Esta sesión del harness trae AGENT_RELAY_BUZON=claude: sin quitarlo,
        # la identidad por registro nunca se ve (fallo ambiental, no del fix).
        parche_env = mock.patch.dict(os.environ, {}, clear=False)
        parche_env.start()
        self.addCleanup(parche_env.stop)
        os.environ.pop("AGENT_RELAY_BUZON", None)

    def send(self, texto, pm="PM-x", sender="PM-y", when=None):
        return inbox.send(self.root, pm, sender, texto, when)

    def cli(self, argv):
        out, err = io.StringIO(), io.StringIO()
        with mock.patch("sys.stdout", out), mock.patch("sys.stderr", err):
            code = inbox.main(argv)
        return code, out.getvalue(), err.getvalue()

    def fuente(self, nombre):
        with open(os.path.join(HERE, "..", nombre), encoding="utf-8") as f:
            return f.read()


class CandadosTest(Base):
    # 1
    def test_01_merge_ok_no_despierta_y_encargo_si(self):
        self.send("[aviso] gate G-1 ok PR #9 merge sobre abc", "PM-x")
        self.suelto.assert_not_called()
        self.send("[encargo] integra G-1", "PM-x")
        self.suelto.assert_called_once_with("despertar", self.root, "PM-x")

    # 2
    def test_02_aviso_con_imperativo_despierta(self):
        self.assertTrue(inbox.despierta("[aviso] haz el rebase de T-1"))
        self.send("[aviso] haz el rebase de T-1", "PM-x")
        self.suelto.assert_called_once_with("despertar", self.root, "PM-x")

    # 3
    def test_03_informativos_no_despiertan_y_bloqueo_lo_lleva_todo(self):
        self.send("[aviso] M-1 constancia", "PM-x")
        self.send("[respuesta] M-2 ya respondido", "PM-x")
        with mock.patch.object(despertar, "resolver", return_value=("fake", "ses-1")):
            self.assertFalse(despertar.debe_despertar(self.root, "PM-x"))
            self.send("[bloqueo] M-3 atascado", "PM-x")
            self.assertTrue(despertar.debe_despertar(self.root, "PM-x"))
        aviso = str(inbox.aviso_wake(self.root, "PM-x", "ses-1"))
        for texto in ("[aviso] M-1 constancia", "[respuesta] M-2 ya respondido",
                      "[bloqueo] M-3 atascado"):
            self.assertIn(texto, aviso)

    # 4
    def test_04_aviso_trae_texto_y_ack_sin_read(self):
        self.send("[encargo] M-1 haz X", "PM-x")
        self.send("[encargo] M-2 corre Y", "PM-x")
        aviso = str(inbox.aviso_wake(self.root, "PM-x", "ses-1"))
        self.assertIn("[encargo] M-1 haz X", aviso)
        self.assertIn("[encargo] M-2 corre Y", aviso)
        self.assertIn("ack", aviso)
        self.assertIn("M-1 M-2", aviso)
        self.assertNotIn("Run", aviso)

    # 5
    def test_05_tope_carga_diez_y_woke_nombra_diez(self):
        for i in range(15):
            self.send(f"[encargo] M-{i + 1} haz {i + 1}", "PM-x")
        aviso = inbox.aviso_wake(self.root, "PM-x", "ses-1")
        self.assertEqual(len(aviso.ids), 10)
        self.assertIn("quedan 5", aviso)
        self.assertIn("M-11", aviso)
        self.assertIn("M-15", aviso)
        anunciadas, registro = set(), []

        def entregar(sid, texto):
            anunciadas.update(texto.ids)
            return True

        nucleo.bucle_despertar(
            self.root, "PM-x",
            no_leidos=lambda: [m for m in inbox.messages(self.root, "PM-x")
                               if m.unread and inbox.despierta(m.text)],
            anunciados=lambda sid: anunciadas,
            encontrar_sesion=lambda: "ses-1",
            ocupada=lambda sid: False,
            construir_aviso=lambda ids: inbox.aviso_wake(self.root, "PM-x", "ses-1"),
            entregar=entregar,
            registrar_decision=registro.append,
            mensaje_sin_sesion=lambda: "skipped")
        woke = next(d for d in registro if d.startswith("woke "))
        self.assertIn(" ".join(f"M-{i}" for i in range(1, 11)), woke)
        self.assertNotIn("M-11", woke)

    # 6
    def test_06_anunciado_no_se_recarga_y_sigue_sin_ack(self):
        self.send("[aviso] M-1 viejo", "PM-x")
        nucleo.registrar(self.root, "PM-x", "woke ses-1 for M-1")
        aviso = str(inbox.aviso_wake(self.root, "PM-x", "ses-1"))
        self.assertIn("siguen sin ack: M-1", aviso)
        self.assertNotIn("[aviso] M-1 viejo", aviso)

    # 7
    def test_07_check_entregado_sin_ack_vs_unread(self):
        self.send("[aviso] M-1 viejo", "PM-x", when=T0)
        self.send("[aviso] M-2 viejo", "PM-x", when=T0)
        nucleo.registrar(self.root, "PM-x", "woke ses-1 for M-1")
        # RUST-30: `unregistered` was removed; `check` no longer emits those flags.
        with mock.patch.object(servicio_fresco, "alarma_servicio", return_value=[]):
            flags = inbox.check(self.root, 4, LUEGO)
        self.assertTrue(any("M-1" in f and "entregado sin ack" in f for f in flags), flags)
        self.assertTrue(any("M-2" in f and "unread for" in f for f in flags), flags)

    # 8
    def test_08_pending_no_manda_a_read_para_entregados(self):
        self.send("[aviso] M-1 en historial", "PM-x")
        nucleo.registrar(self.root, "PM-x", "woke ses-1 for M-1")
        out = inbox.pending(self.root, "PM-x", sesion="ses-1")
        self.assertIn("ya en tu historial: M-1", out)
        self.assertNotIn("Léelos antes", out)
        self.assertIn("ack", out)

    # 9
    def test_09_read_todos(self):
        self.send("[aviso] M-1 leido", "PM-x")
        self.send("[aviso] M-2 sin leer", "PM-x")
        inbox.ack(self.root, "PM-x", ["M-1"])
        self.assertNotIn("M-1 leido", inbox.read(self.root, "PM-x"))
        self.assertIn("M-2 sin leer", inbox.read(self.root, "PM-x"))
        todos = inbox.read(self.root, "PM-x", todos=True)
        self.assertIn("M-1 leido", todos)
        self.assertIn("M-2 sin leer", todos)
        code, out, err = self.cli(["read", self.root, "PM-x", "--todos"])
        self.assertEqual((code, err), (0, ""))
        self.assertIn("M-1 leido", out)

    # 10
    def test_10_etiquetas_de_accion(self):
        self.assertIn("[listo] T-1 reported", lanzar._close_block("PM-x", self.root, "T-1"))
        with mock.patch.object(inbox, "send", return_value="M-1") as enviar:
            gate_cola._avisar("/r", {"id": "G-1", "quien": "PM-x", "tipo": "entrega"},
                              "ok", "a" * 40)
            entrega = enviar.call_args.args[3]
            gate_cola._avisar("/r", {"id": "G-2", "quien": "PM-x", "tipo": "merge"},
                              "ok", "b" * 40)
            merge = enviar.call_args.args[3]
        self.assertTrue(entrega.startswith("[encargo]"), entrega)
        self.assertTrue(merge.startswith("[aviso]"), merge)
        for nombre, literal in (("messaging/to_owner.py", "[encargo] escalar a"),
                                ("messaging/to_owner.py", "[encargo] pregunta al dueño"),
                                (str(script("barrido")), "[encargo] restos del ciclo"),
                                ("worktree/approvals.py", "[encargo] la firma de la PR")):
            self.assertIn(literal, self.fuente(nombre))

    # 11
    def test_11_un_solo_constructor(self):
        self.send("[encargo] M-1 haz X", "PM-x")
        primero = inbox.aviso_wake(self.root, "PM-x", "ses-1")
        segundo = inbox.aviso_wake(self.root, "PM-x", "ses-1")
        self.assertEqual(str(primero), str(segundo))
        self.assertIn("inbox.aviso_wake", self.fuente(script("despertar")))
        self.assertIn("inbox.aviso_wake", self.fuente("../adapters/opencode/wake.py"))
        self.assertNotIn("TEXT.format", self.fuente("../adapters/opencode/wake.py"))
        self.assertNotIn("nucleo.AVISO", self.fuente("../adapters/opencode/wake.py"))

    # 12
    def test_12_identidad_por_registro_sin_read(self):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"harness": "opencode", "id": "ses-reg"}}, f)
        self.send("[aviso] M-1 constancia", "PM-x")
        self.send("[encargo] M-2 haz X", "PM-x")
        nucleo.registrar(self.root, "PM-x", "woke ses-reg for M-1")
        self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-reg"), "PM-x")
        with mock.patch.object(despertar, "resolver", return_value=("opencode", "ses-reg")):
            self.assertTrue(despertar.debe_despertar(self.root, "PM-x"))
        out = inbox.pending(self.root, "PM-x", sesion="ses-reg")
        self.assertIn("ya en tu historial: M-1", out)
        self.assertIn("M-2", out)


    # 13
    def test_13_despertar_envia_por_el_puente_outbox(self):
        # RUST-30 (M-201): el llamador del despertar envía por relay-notify:
        # el ID sale del outbox, el evento lleva nonce y el ack viaja con actor.
        from core import rust_puente
        llamadas = []

        def falso_llamar(subcomando, payload):
            llamadas.append(payload)
            if subcomando == "notice":
                # RUST-31: `store.send` clasifica por `relay notice`; el doble
                # común proyecta la decisión sin procesos (protocolo-tests).
                from tests.puente_doble import proyectar
                return proyectar(subcomando, payload, None)
            if payload.get("accion") == "send":
                return {"id": "M-1"}
            if payload.get("accion") == "ack":
                return {"faltan": []}
            raise AssertionError(f"subcomando inesperado: {subcomando}")

        with mock.patch.object(rust_puente, "llamar", side_effect=falso_llamar):
            mid = self.send("[encargo] M-1 haz X", "PM-x")
        self.assertEqual(mid, "M-1")
        envios = [p for p in llamadas if p.get("accion") == "send"]
        self.assertEqual(len(envios), 1,
                         f"el despertar no envía por el puente outbox: {llamadas}")
        self.assertEqual(
            (envios[0]["pm"], envios[0]["sender"], envios[0]["texto"]),
            ("PM-x", "PM-y", "[encargo] M-1 haz X"))
        self.assertIn("evento", envios[0])
        self.assertTrue(envios[0]["evento"].startswith("[encargo] M-1 haz X#"),
                        envios[0]["evento"])
        self.suelto.assert_called_once_with("despertar", self.root, "PM-x")
        with open(os.path.join(self.root, "PM-x.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-x"))
            f.write("| M-1 | PM-y | 2026-10-30 00:40 -0300 | [encargo] M-1 haz X | unread |\n")
        with mock.patch.object(rust_puente, "llamar", side_effect=falso_llamar):
            faltan = inbox.ack(self.root, "PM-x", ["M-1"],
                               when="2026-10-30 06:40 -0300", actor="buzon=PM-x")
        self.assertEqual(faltan, [])
        acks = [p for p in llamadas if p.get("accion") == "ack"]
        self.assertEqual(len(acks), 1,
                         f"el ack no viaja por el puente outbox: {llamadas}")
        self.assertEqual((acks[0]["ids"], acks[0]["actor"]), (["M-1"], "buzon=PM-x"))


if __name__ == "__main__":
    unittest.main()
