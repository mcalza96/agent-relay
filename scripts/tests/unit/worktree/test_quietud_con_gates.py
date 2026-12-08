"""QUIETUD-CON-GATES: un gate o un pedido en cola mueven la línea; el aviso dice «revisa».

Candados 1-4 (rojos sin el fix): gate encolado de la línea, pedido `.json`
pending en `.lanzar`, fila `encolado` que no es rechazo, y texto que ordena
revisar en vez de descartar. Mismo armado que `test_linea_quieta_con_pr.py`.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(__file__)
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from integracion import integracion  # noqa: E402 -- el guard de procesos
from worktree_fixture import lento  # noqa: E402 -- el gate lo declara como integración

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 12, 1, 12, 0, tzinfo=TZ)
PEDIDO = "QUIETUD-GATES--PM-urgencias--20261127112133-31531"
TICKET = "QUIETUD-GATES"
LINEA = "quietud-gates"


@lento("`lineas_quietas` lee las líneas con `relay request line`: sin doble unitario (D-329)")
@integracion
class QuietudConGatesTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        (self.gestion / ".sesiones").mkdir()
        (self.root / ".lineas" / (LINEA + ".json")).write_text(json.dumps({
            "linea": LINEA, "pm": "PM-urgencias", "branch": "pm/" + LINEA,
            "status": "open", "fecha": self.hace(61), "pr": 419}), encoding="utf-8")
        (self.root / ".lanzar" / "log").write_text(json.dumps({
            "id": PEDIDO, "pm": "PM-urgencias", "ticket": TICKET,
            "session": "ses-quietud", "status": "pending", "linea": LINEA}) + "\n",
            encoding="utf-8")
        recibo = self.root / ".lanzar" / (PEDIDO + ".delivery")
        recibo.write_text(json.dumps({
            "id": PEDIDO, "linea": LINEA, "ticket": TICKET, "status": "delivered",
            "linea_integrada": "e" * 40, "commit": "b" * 40}), encoding="utf-8")
        viejo = (HOY - datetime.timedelta(minutes=40)).timestamp()
        os.utime(recibo, (viejo, viejo))

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def fila(self, datos, archivo="gates.jsonl"):
        ruta = self.gestion / ".sesiones" / archivo
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(datos, ensure_ascii=False) + "\n")

    def quietas(self):
        return pr_watch.lineas_quietas(str(self.root), HOY, None, [])

    def avisos(self):
        items, _ = pr_watch.oportunidades_lineas_quietas(str(self.root), HOY, None, [])
        return [texto for texto, _clave, _pm in items]

    # --- candado 1 ---

    def test_gate_encolado_de_la_linea_la_exime(self):
        self.fila({"id": "G-1", "estado": "encolado", "ticket": TICKET, "pr": 419,
                   "linea": LINEA, "rama": "pm/" + LINEA, "encolado": self.hace(40)},
                  "gate-cola.jsonl")
        self.assertEqual(self.quietas(), [])

    # --- candado 2 ---

    def test_pedido_json_pending_en_lanzar_la_exime(self):
        (self.root / ".lanzar" / (PEDIDO + ".json")).write_text(json.dumps({
            "id": PEDIDO, "pm": "PM-urgencias", "ticket": TICKET,
            "linea": LINEA, "status": "pending"}), encoding="utf-8")
        self.assertEqual(self.quietas(), [])

    # --- candado 3 ---

    def test_fila_encolado_no_es_rechazo_en_registro(self):
        self.fila({"inicio": self.hace(2), "ticket": TICKET, "pr": 419,
                   "rama": "pm/" + LINEA, "estado": "encolado"})
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1)
        self.assertNotIn("rechazada en registro", avisos[0])

    # --- candado 4 ---

    def test_aviso_dice_revisa_y_no_empieza_con_descarta(self):
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1)
        self.assertIn("revisa", avisos[0])
        self.assertFalse(avisos[0].startswith("descarta"))


if __name__ == "__main__":
    unittest.main()
