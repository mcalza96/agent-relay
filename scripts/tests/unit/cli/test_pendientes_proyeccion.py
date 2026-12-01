"""Candado PENDIENTES-PROYECCION (D-26b).

Sobre una gestión de fixture: `pendientes` trae los MISMOS ítems que el aviso
`[oportunidades]` del barrido, y ni `.check-estado.json` ni los buzones cambian.
La proyección es pura: la calculan las mismas funciones que el aviso.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import board.pending as pendientes  # noqa: E402
import cli.relay as relay  # noqa: E402
from messaging import resuelto  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 26, 12, 0, tzinfo=TZ)
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


class PendientesProyeccionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)
        self.ticket("QQ-9", ["scripts/q9.py"])

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket, dep="-", state="pending", updated=None):
        return (f"| {ticket} algo | pm/a | {dep} | {state} | - | - | "
                f"{updated or self.hace(60)} |\n")

    def ticket(self, ticket, archivos):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def instantanea(self):
        """Todo lo que una proyección no debe tocar: estado y buzones."""
        estado = os.path.join(self.root, inbox.ESTADO_CHECK)
        archivos = [estado] + sorted(
            os.path.join(self.root, n) for n in os.listdir(self.root) if n.endswith(".md"))
        datos = {}
        for p in archivos:
            if os.path.exists(p):
                with open(p, "rb") as f:
                    datos[p] = f.read()
            else:
                datos[p] = None
        return datos

    def aviso_oportunidades(self):
        return [m for m in inbox.messages(self.root, "PO")
                if m.text.startswith("[oportunidades]")]

    def test_mismos_items_que_el_aviso_y_sin_escrituras(self):
        self.filas([self.fila("QQ-9")])
        # El barrido calcula los ítems y avisa solo lo nuevo.
        lineas, _flags = inbox.diagnostico(self.root, today=HOY)
        avisos = self.aviso_oportunidades()
        self.assertEqual(avisos, [])
        # AVISOS-SOLO-CON-ACCION: QQ-9 es lanzable y va al PM, no al PO.
        encargo = next(m for m in inbox.messages(self.root, "PM-a")
                       if m.text.startswith("[encargo] lanzable:"))
        items = [encargo.text.removeprefix("[encargo] ").split(" [QQ-9:lanzable]")[0]]
        self.assertTrue(any("QQ-9" in item for item in items), items)
        oportunidades = [ln for ln in lineas if ln.startswith("oportunidad:")]
        self.assertTrue(any("QQ-9" in ln for ln in oportunidades), oportunidades)

        antes = self.instantanea()
        salida = pendientes.pendientes(self.root, "PO", today=HOY)
        self.assertEqual(self.instantanea(), antes, "la proyección escribió estado o buzones")
        for item in items:  # los mismos ítems del aviso, con su texto completo
            self.assertIn(item, salida, f"ítem del aviso ausente en la proyección: {item}")
        for linea in oportunidades:
            self.assertIn(linea, salida, f"ítem del aviso ausente en la proyección: {linea}")

    def test_mismos_items_tras_cambiar_una_fila(self):
        """La proyección lee el estado actual: sigue al aviso sin escribir."""
        self.filas([self.fila("QQ-9", state="closed"), self.fila("QQ-10")])
        self.ticket("QQ-10", ["scripts/q10.py"])
        lineas, _ = inbox.diagnostico(self.root, today=HOY)
        avisos = self.aviso_oportunidades()
        self.assertEqual(avisos, [])
        # AVISOS-SOLO-CON-ACCION: QQ-10 es lanzable y va al PM, no al PO.
        encargo = next(m for m in inbox.messages(self.root, "PM-a")
                       if m.text.startswith("[encargo]"))
        self.assertIn("QQ-10", encargo.text)
        items = [encargo.text.removeprefix("[encargo] ").split(" [QQ-10:lanzable]")[0]]
        antes = self.instantanea()
        salida = pendientes.pendientes(self.root, "PO", today=HOY)
        self.assertEqual(self.instantanea(), antes)
        for item in items:
            self.assertIn(item, salida, f"ítem del aviso ausente en la proyección: {item}")
        self.assertIn("QQ-10", salida)
        self.assertNotIn("lanzable: QQ-9", salida)
        self.assertTrue(any("QQ-10" in ln for ln in lineas))

    def test_proyeccion_pm_sin_escribir(self):
        self.filas([self.fila("QQ-9")])
        inbox.send(self.root, "PM-a", "check", "[encargo] atiende QQ-9", clase="resultado")
        antes = self.instantanea()
        salida = pendientes.pendientes(self.root, "PM-a", today=HOY)
        self.assertEqual(self.instantanea(), antes)
        self.assertIn("PM-a:", salida)
        self.assertIn("QQ-9", salida)
        self.assertIn("no leido:", salida)
        self.assertIn("atiende QQ-9", salida)

    def test_encargo_no_leido_con_sha_en_main_sigue_en_el_hook_del_pm(self):
        """AVISO-OBSOLETO-SE-CIERRA R2: el filtro nunca toca los encargos."""
        self.filas([self.fila("QQ-9")])
        texto = "[encargo] mergea apenas entre sha abc1234"
        inbox.send(self.root, "PM-a", "check", texto, clase="resultado")
        # El sha sería «resuelto» si el hook lo consultara: se fuerza el doble
        # y se comprueba que ni se consulta ni se oculta el encargo.
        with mock.patch.object(resuelto, "_es_ancestro", return_value=True) as ancestro:
            salida = pendientes.pendientes(self.root, "PM-a", today=HOY)
        self.assertIn("no leido:", salida)
        self.assertIn(texto, salida)
        ancestro.assert_not_called()

    def test_relay_pendientes_con_buzon(self):
        self.filas([self.fila("QQ-9")])
        inbox.diagnostico(self.root, today=HOY)
        antes = self.instantanea()
        with mock.patch("sys.stdout.write") as escribir:
            rc = relay.main(["pendientes", self.root, "--buzon", "PO"])
        self.assertEqual(rc, 0)
        salida = escribir.call_args.args[0]
        self.assertEqual(self.instantanea(), antes)
        self.assertIn("QQ-9", salida)


if __name__ == "__main__":
    unittest.main()
