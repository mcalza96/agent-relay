"""UN-MENSAJE-POR-HECHO: los diez candados del ticket, sobre buzones reales.

Las filas se leen del archivo del buzón; la regla de entrada se prueba también
por la CLI (`inbox.main`), que debe salir con 2 sin tocar el archivo.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(HERE)
sys.path.insert(0, SCRIPTS)

import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import core.roles as roles  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as registro  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-61: aviso de PR (request.ui/policy) + disparo po (reviewer.group) deciden en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: aviso de PR (request.ui/policy) + disparo po (reviewer.group) deciden en el binario real

A, B = "a" * 40, "b" * 40


class HechoBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.proyecto = Path(self.tmp.name)
        (self.proyecto / ".agent-relay").mkdir()
        self.root = str(self.proyecto / "inbox")
        os.makedirs(self.root)
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)
        self.config()

    def config(self, po="PO", tecnica="claude", firmas='["po"]'):
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            f"merge_autoriza_sin_ui = {firmas}\n"
            f"[roles.po]\nbuzon = \"{po}\"\n[roles.tecnica]\nbuzon = \"{tecnica}\"\n",
            encoding="utf-8")

    def recibo(self, pr=7, head=A, pid="T-1", pm="PM-x"):
        datos = {"id": pid, "project": str(self.proyecto), "pr": pr,
                 "pr_repo": "org/repo", "pr_head": head, "pm": pm,
                 "status": "delivered", "ticket": "T", "commit": "c" * 40,
                 "preview": ""}  # sin UI: la política de firma es `po`
        ruta = dw_nucleo.receipt(self.root, pid)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(datos), encoding="utf-8")
        entry = {"id": pid, "project": str(self.proyecto), "gestion": str(self.proyecto),
                 "ticket": "T", "pm": pm}
        return entry, datos

    def registrar(self, pr=7, head=A, pid="T-1"):
        entry, datos = self.recibo(pr=pr, head=head, pid=pid)
        return registro._avisar_pr_al_po(self.root, entry, datos)

    def filas(self, buzon):
        return inbox.messages(self.root, buzon)

    def bytes_de(self, buzon):
        return Path(self.root, f"{buzon}.md").read_bytes()

    def fila(self, buzon, mid, sender, texto, read="unread"):
        ruta = Path(self.root, f"{buzon}.md")
        ruta.write_text(inbox.HEADER.format(pm=buzon)
                        + f"| {mid} | {sender} | 2026-11-28 08:00 -0300 | {texto} | {read} |\n",
                        encoding="utf-8")

    def cli_send(self, to, sender, texto):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            code = inbox.main(["send", self.root, "--to", to, "--from", sender, texto])
        return code, err.getvalue()


@integracion  # RUST-61: aviso de PR (request.ui/policy) + disparo po (reviewer.group) deciden en el binario real
@lento("aviso de PR en el binario relay")
class UnHecho(HechoBase):
    # 1: dos heads de la misma PR dejan una sola fila sin leer.
    def test_01_head_nuevo_reemplaza_al_anterior(self):
        self.registrar(head=A)
        self.registrar(head=B)
        filas = self.filas("PO")
        self.assertEqual(len(filas), 2)
        vivos = [m for m in filas if m.unread]
        self.assertEqual(len(vivos), 1)
        self.assertIn(B[:12], vivos[0].text)
        vieja = next(m for m in filas if not m.unread)
        self.assertIn("reemplazado por M-2", vieja.text)
        self.assertIn("sistema", vieja.text)

    # 2: repetir el mismo head no escribe otra fila.
    def test_02_mismo_head_idempotente(self):
        self.registrar(head=A)
        self.registrar(head=A)
        self.assertEqual(len(self.filas("PO")), 1)

    # 3: PRs distintas no se pisan.
    def test_03_prs_distintas_no_se_pisan(self):
        self.registrar(pr=7, head=A, pid="T-1")
        self.registrar(pr=8, head=B, pid="T-2")
        self.assertEqual(len(self.filas("PO")), 2)
        self.assertEqual(len([m for m in self.filas("PO") if m.unread]), 2)

    # 4: [aviso] de PM al PO sale con 2 y no escribe.
    def test_04_aviso_de_pm_al_po_sale_dos_y_no_escribe(self):
        original = self.bytes_de("PO") if Path(self.root, "PO.md").exists() else None
        code, err = self.cli_send("PO", "PM-x", "[aviso] listo")
        self.assertEqual(code, 2)
        self.assertIn("relay estado", err)
        actual = Path(self.root, "PO.md").read_bytes() if Path(self.root, "PO.md").exists() else None
        self.assertEqual(actual, original)

    # 5: [respuesta] sin cita también se rechaza y nombra el remedio.
    def test_05_respuesta_sin_cita_sale_dos(self):
        code, err = self.cli_send("PO", "PM-x", "[respuesta] ok")
        self.assertEqual(code, 2)
        self.assertIn("inbox send --pide", err)
        self.assertEqual(self.filas("PO"), [])

    # 6: [respuesta] que cita un pedido abierto del PO a ese PM pasa.
    def test_06_respuesta_con_cita_abierta_pasa(self):
        self.fila("PM-x", "M-12", "PO", "[decisión] ¿avanzamos?")
        mid = inbox.send(self.root, "PO", "PM-x", "[respuesta] M-12 sí")
        self.assertEqual(mid, "M-1")
        self.assertEqual(len(self.filas("PO")), 1)
        self.assertIn("M-12", self.filas("PO")[0].text)

    # 7: cita inexistente o ajena se rechaza.
    def test_07_cita_inexistente_o_ajena_sale_dos(self):
        self.fila("PM-x", "M-12", "PM-y", "[encargo] ajeno")
        for texto in ("[respuesta] M-999 ok", "[respuesta] M-12 ok"):
            with self.subTest(texto=texto):
                code, err = self.cli_send("PO", "PM-x", texto)
                self.assertEqual(code, 2)
                self.assertIn("relay estado", err)
        self.assertEqual(self.filas("PO"), [])

    # 8: [bloqueo] y [decisión] de PM al PO entran como hoy.
    def test_08_bloqueo_y_decision_entran(self):
        self.assertEqual(inbox.send(self.root, "PO", "PM-x", "[bloqueo] sin gate"), "M-1")
        self.assertEqual(inbox.send(self.root, "PO", "PM-x", "[decisión] ¿ Files ?"), "M-2")
        self.assertEqual(len(self.filas("PO")), 2)

    # 9: PO→PM y PM→PM no cambian.
    def test_09_aviso_de_po_y_de_pm_a_pm_entra(self):
        inbox.send(self.root, "PM-x", "PO", "[aviso] para PM-x")
        inbox.send(self.root, "PM-y", "PM-x", "[aviso] entre pares")
        self.assertEqual(len(self.filas("PM-x")), 1)
        self.assertEqual(len(self.filas("PM-y")), 1)

    # 10: po y técnica en el mismo buzón: el destino con rol po aplica la regla.
    def test_10_mismo_buzon_po_y_tecnica(self):
        self.config(po="mismo", tecnica="mismo")
        original = self.bytes_de("mismo") if Path(self.root, "mismo.md").exists() else None
        code, err = self.cli_send("mismo", "PM-x", "[aviso] listo")
        self.assertEqual(code, 2)
        self.assertIn("relay estado", err)
        actual = Path(self.root, "mismo.md").read_bytes() if Path(self.root, "mismo.md").exists() else None
        self.assertEqual(actual, original)
        inbox.send(self.root, "mismo", "PM-x", "[bloqueo] hace falta")
        self.assertEqual(len(self.filas("mismo")), 1)

    # El resultado de una entrega (clase `resultado`) usa la misma clave.
    def test_11_resultado_de_una_entrega_reemplaza(self):
        pedido = {"id": "G-1", "ticket": "T-1", "pr": 7, "tipo": "entrega",
                  "estado": "ok", "sha": A, "quien": "PM-x"}
        with mock.patch.object(gate_cola.gate_estado, "motor_integra", return_value=True), \
             mock.patch.object(gate_cola, "linea_estado", return_value="gate ok"):
            gate_cola._avisar(self.root, pedido, "ok", A)
            gate_cola._avisar(self.root, dict(pedido, id="G-2", sha=B), "ok", B)
        filas = self.filas("PM-x")
        self.assertEqual(len(filas), 2)
        self.assertEqual(len([m for m in filas if m.unread]), 1)
        self.assertIn("{clase:resultado}", filas[-1].text)
        self.assertIn("reemplazado por M-2", filas[0].text)


if __name__ == "__main__":
    unittest.main()
