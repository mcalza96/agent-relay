"""Candados ENTREGA-EN-COLA-VIVA: una entrega en la cola mantiene vivo al pedido.

Sin recibo y con el dev idle, `estado_pedido` daba `terminal` y el PM relanzaba
el ticket mientras el gate todavia esperaba su turno (R3/R4 de
GATE-CONCURRENCIA-3, G-434/G-439 de PERF-29). Un solo predicado de vida para el
cupo, `lanzables` y el PM; el rechazo del lanzador nombra el G-… que espera. El
recibo lo sigue escribiendo el gate al terminar.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import inbox  # noqa: E402
import lanzar  # noqa: E402
import wake_nucleo  # noqa: E402


class EntregaEnColaVivaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        self.qdir = os.path.join(self.root, ".lanzar")
        self.sesiones = os.path.join(self.gestion, ".sesiones")
        os.makedirs(self.qdir)
        os.makedirs(self.sesiones)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)
        # Doble del puerto: el dev termino (sesion procesada), asi que ningun
        # pedido cuenta por proceso. Sin procesos reales (protocolo unitario).
        self.sesiones_vivas = set()
        parche = mock.patch.object(lanzar, "_puerto", side_effect=self._puerto)
        parche.start()
        self.addCleanup(parche.stop)

    def _puerto(self, pedido, root, **opciones):
        doble = mock.Mock()
        doble.activas.side_effect = (
            lambda _root, entradas: [e for e in entradas
                                     if e.get("session") in self.sesiones_vivas])
        return doble

    def registro(self, pid, *, session="por-defecto", ticket="QQ-VIEJO"):
        entrada = {"id": pid, "ticket": ticket, "pm": "PM-a", "status": "launching",
                   "title": f"dev {ticket} [{pid}]"}
        sesion = "ses-" + pid if session == "por-defecto" else session
        if sesion is not None:
            entrada["session"] = sesion
        with open(os.path.join(self.qdir, "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entrada) + "\n")
        if sesion is not None:
            with open(os.path.join(self.qdir, ".aviso-dev"), "a", encoding="utf-8") as f:
                f.write(sesion + "\n")  # dev idle: ya procesado, sin entrega
        return entrada

    def recibo(self, pid, status="delivered"):
        with open(os.path.join(self.qdir, pid + ".delivery"), "w", encoding="utf-8") as f:
            json.dump({"id": pid, "status": status}, f)

    def en_cola(self, *, gid="G-430", pid="ped-1", ticket="QQ-VIEJO",
                estado="encolado", tipo="entrega"):
        fila = {"id": gid, "seq": 1, "tipo": tipo, "ticket": ticket,
                "request_id": pid, "estado": estado, "sha": "a" * 40}
        with open(os.path.join(self.sesiones, "gate-cola.jsonl"), "a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")
        return fila

    def candidato(self, ticket="QQ-VIEJO"):
        pid = f"{ticket}--PM-a--20261125150000-1"
        datos = {"id": pid, "pm": "PM-a", "ticket": ticket, "prompt": "/tmp/prompt.md",
                 "status": "pending", "retry": True, "harness": "opencode"}
        ruta = os.path.join(self.qdir, pid + ".json")
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump(datos, f)
        datos["_path"] = ruta
        return datos

    # --- candado rojo: sin el fix el pedido esta muerto y el PM relanza ---

    def test_sin_recibo_sesion_idle_y_entrega_encolada_esta_vivo(self):
        entrada = self.registro("ped-1")
        self.en_cola()  # G-430 encolado, request_id=ped-1
        self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "vivo")
        self.assertTrue(wake_nucleo.vivo_para(
            wake_nucleo.estado_pedido(entrada, self.root), cupo=True))
        self.assertTrue(wake_nucleo.vivo_para(
            wake_nucleo.estado_pedido(entrada, self.root), cupo=False))
        total, _, activos = lanzar._active_counts(self.root)
        self.assertEqual(total, 1)
        self.assertEqual([e["id"] for e in activos], ["ped-1"])
        # El predicado no escribe recibo: eso lo hace el gate al terminar.
        self.assertFalse(os.path.exists(os.path.join(self.qdir, "ped-1.delivery")))

    def test_entrega_corriendo_tambien_esta_viva(self):
        entrada = self.registro("ped-1")
        self.en_cola(estado="corriendo")
        self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "vivo")

    def test_lanzar_rechaza_el_relanzamiento_y_nombra_el_G(self):
        self.registro("ped-1")
        self.en_cola()
        candidato = self.candidato()
        with mock.patch.object(lanzar, "_reconcile_claims", return_value=None, create=True), \
             mock.patch.object(lanzar, "_notify_launch_error") as aviso:
            self.assertIsNone(lanzar.try_launch_one(self.root))
        with open(candidato["_path"], encoding="utf-8") as f:
            bloqueado = json.load(f)
        self.assertEqual(bloqueado["status"], "blocked")
        self.assertIn("G-430", bloqueado["error"])
        self.assertIn("QQ-VIEJO", bloqueado["error"])
        aviso.assert_called_once()
        self.assertIn("G-430", aviso.call_args.args[2])
        self.assertEqual([e["id"] for e in inbox.launch_records(self.root)], ["ped-1"])
        self.assertFalse([p for p in os.listdir(self.qdir) if p.endswith(".claim")])

    # --- la cola no da vida a otro pedido ni a otra etapa ---

    def test_cola_de_otro_pedido_no_da_vida(self):
        entrada = self.registro("ped-1")
        self.en_cola(pid="ped-otro")
        self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "terminal")
        self.assertIsNone(wake_nucleo._rechazo_entrega_en_cola(
            self.root, self.candidato("OTRO")))

    def test_cola_de_registro_no_da_vida(self):
        entrada = self.registro("ped-1")
        self.en_cola(tipo="registro")
        self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "terminal")
        self.assertIsNone(wake_nucleo._rechazo_entrega_en_cola(self.root, self.candidato()))

    # --- cuando la entrega termina, sigue la regla de hoy ---

    def test_entrega_terminada_ok_o_rojo_sigue_la_regla_de_hoy(self):
        entrada = self.registro("ped-1")
        for estado in ("ok", "rojo"):
            self.en_cola(gid="G-" + estado, estado=estado)
            self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "terminal")
        # Con el dev vivo vuelve a valer el criterio de siempre (el puerto):
        # sin la marca de procesado, que por si sola ya daba terminal.
        self.sesiones_vivas.add("ses-ped-1")
        with mock.patch.object(inbox, "devs_procesados", return_value=set()):
            self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "vivo")
        self.assertIsNone(wake_nucleo._rechazo_entrega_en_cola(self.root, self.candidato()))

    def test_recibo_no_reabre_la_cola(self):
        entrada = self.registro("ped-1")
        self.en_cola()  # fila encolada, pero el recibo ya existe
        self.recibo("ped-1", "delivered")
        self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "terminal")

    def test_sin_cola_dev_idle_sigue_terminal(self):
        entrada = self.registro("ped-1")
        self.assertEqual(wake_nucleo.estado_pedido(entrada, self.root), "terminal")


if __name__ == "__main__":
    unittest.main()
