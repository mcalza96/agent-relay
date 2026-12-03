"""CONSUMIDOR-REVIVE: el tick drena tras un fallo y suelta el arriendo al relanzar.

Cola de archivos reales del buzón, con `runner`, `_puerto`, reloj y vida dobles:
ningún launchd, CLI ni proceso. El primer pedido muere en la preparación y el
segundo en el CLI; sin el arreglo la pasada termina en el primero y el tercero
nunca se lanza.
"""
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import launcher.launch as lanzar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class TickDrenaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.root = self.tmp / "inbox"
        self.qdir = self.root / ".lanzar"
        self.qdir.mkdir(parents=True)
        (self.root / "PM-test.md").write_text("# PM-test\n")
        self.prompt = self.tmp / "prompt.md"
        self.prompt.write_text("TO: dev T-1\nhola\n")
        self.preparados, self.cli = [], []
        self.relevos = []
        self.doble_puerto = mock.Mock()
        self.doble_puerto.activas.return_value = []
        def parse(linea):
            return json.loads(linea).get("sessionID") if linea.startswith("{") else None

        self.doble_puerto.lanzar.side_effect = lambda pedido: pedido["ejecutar"](
            ["cmd"], pedido["ticket"], str(self.tmp),
            pedido["al_observar"], parse)
        real_try = lanzar.try_launch_one

        def con_runner(root, *args, **kw):
            return real_try(root, *args, runner=self.runner, **kw)

        parches = [
            mock.patch.object(lanzar, "propio", return_value="opencode"),
            mock.patch.object(lanzar, "_puerto", return_value=self.doble_puerto),
            mock.patch.object(lanzar.entrega, "prepare", side_effect=self._preparar),
            mock.patch.object(lanzar.abrir_pr, "reusar_rama", return_value=None),
            mock.patch.object(lanzar, "_reap_failed"),
            mock.patch.object(lanzar, "_notify_launch_error"),
            mock.patch.object(lanzar, "transicionar"),
            mock.patch.object(lanzar.reservas, "_reconciliar_reservas", return_value=None),
            mock.patch.object(lanzar.nucleo, "lane", return_value=""),
            mock.patch.object(lanzar.gestion, "modelo", return_value=None),
            mock.patch.object(lanzar.puerto, "entorno_sin_sesiones", return_value={}),
            mock.patch.object(lanzar, "_record_session", side_effect=self._recibir),
            mock.patch.object(lanzar, "_puerto_lecturas", return_value=mock.Mock()),
            mock.patch.object(wake_nucleo, "puede_lanzar", return_value=(True, None)),
            mock.patch.object(wake_nucleo, "estado_pedido", return_value="vivo"),
            mock.patch.object(wake_nucleo, "cuota_hasta", return_value=None),
            mock.patch.object(wake_nucleo, "reanudar_cuota", return_value=[]),
            mock.patch.object(wake_nucleo, "_rechazo_entrega_en_cola", return_value=None),
            mock.patch.object(lanzar, "lanzar_auto"),
            mock.patch.object(lanzar, "try_launch_one", side_effect=con_runner),
            mock.patch.object(lanzar.proyectos, "suelto", side_effect=self._relevo),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _preparar(self, root, entry):
        self.preparados.append(entry["ticket"])
        if entry["ticket"] == "BLOQUEADO":
            raise ValueError("predecesor abierto")
        return {"directory": str(self.tmp), "branch": "dev/" + entry["ticket"],
                "base": "HEAD", "gestion": str(self.tmp)}

    def _recibir(self, root, entry, sid):
        try:
            os.remove(entry["_path"])
        except FileNotFoundError:
            pass
        return sid

    def _relevo(self, nombre, root):
        self.relevos.append(nombre)
        self.assertFalse((self.qdir / "lanzar.plazo").exists())

    def runner(self, cmd, text):
        self.cli.append(text)
        ticket = next((t for t in ("INCIERTO", "LANZABLE") if t in text), None)
        if ticket == "INCIERTO":
            raise ValueError("inicio incierto")
        return json.dumps({"sessionID": "ses-lanzable"}) + "\n", "", 0

    def encolar(self, ticket):
        ruta = self.qdir / f"{ticket}--PM-test--{ticket}.json"
        ruta.write_text(json.dumps({
            "id": f"ped-{ticket}", "ticket": ticket, "pm": "PM-test",
            "status": "pending", "retry": False, "harness": "opencode",
            "project": str(self.tmp), "gestion": str(self.tmp),
            "prompt": str(self.prompt), "title": f"dev {ticket} [ped-{ticket}]",
        }), encoding="utf-8")

    def test_tres_pedidos_el_tercero_se_lanza_en_la_misma_pasada(self):
        for ticket in ("BLOQUEADO", "INCIERTO", "LANZABLE"):
            self.encolar(ticket)

        sid = lanzar.tick(str(self.root))

        self.assertEqual(sid, "ses-lanzable")
        self.assertEqual(self.preparados, ["BLOQUEADO", "INCIERTO", "LANZABLE"])
        self.assertEqual(len(self.cli), 2)  # el bloqueado nunca llega al CLI
        self.assertEqual(self.relevos, ["lanzar"])  # un evento, tras soltar arriendo
        self.assertFalse((self.qdir / "lanzar.plazo").exists())

    def test_cola_solo_bloqueado_termina_sin_relanzar_ni_girar(self):
        self.encolar("BLOQUEADO")

        self.assertIsNone(lanzar.tick(str(self.root)))

        self.assertEqual(self.preparados, ["BLOQUEADO"])
        self.assertEqual(self.cli, [])
        self.assertEqual(self.relevos, [])
        self.assertFalse(list(self.qdir.glob("*.json")))
        self.assertEqual(len(list(self.qdir.glob("*.json.blocked"))), 1)


if __name__ == "__main__":
    unittest.main()
