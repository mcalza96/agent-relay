"""LINEA-QUIETA-CON-PR: check no manda descartar una línea que sostiene una PR.

Candado 1 (rojo sin el fix): línea sin dev, 61 min sin movimiento, recibo sin
`pr` y una fila de `registro` rechazada con su rama. Hoy el aviso dice
«descarta la línea» y eso borra la rama y cierra la PR; con el fix dice qué PR
fue rechazada y por qué. Candado 2: sin ninguna fila de registro, el aviso de
siempre («descarta la línea») sigue igual.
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
PEDIDO = "FRONTERA-TOKEN--PM-ejecutable--20261124213438-63265"


@lento("`lineas_quietas` lee las líneas con `relay request line`: sin doble unitario (D-329)")
@integracion
class LineaQuietaConPrTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        (self.gestion / ".sesiones").mkdir()
        (self.root / ".lineas" / "frontera-token.json").write_text(json.dumps({
            "linea": "frontera-token", "pm": "PM-ejecutable",
            "branch": "pm/frontera-token", "status": "open",
            "fecha": self.hace(61)}), encoding="utf-8")
        (self.root / ".lanzar" / "log").write_text(json.dumps({
            "id": PEDIDO, "pm": "PM-ejecutable", "ticket": "FRONTERA-TOKEN",
            "session": "ses-token", "status": "pending",
            "linea": "frontera-token"}) + "\n", encoding="utf-8")
        # Recibo entregado SIN `pr`: el rechazo de registrar-pr no lo escribió.
        recibo = self.root / ".lanzar" / (PEDIDO + ".delivery")
        recibo.write_text(json.dumps({
            "id": PEDIDO, "linea": "frontera-token", "status": "delivered",
            "linea_integrada": "e" * 40, "commit": "b" * 40}), encoding="utf-8")
        # El movimiento se mide con el mtime del recibo: se fija al mismo reloj que HOY,
        # o el test depende de la hora real (rojo desde el 2026-12-01 11:00).
        quieto = (HOY - datetime.timedelta(minutes=61)).timestamp()
        for ruta in (self.root / ".lanzar").iterdir():
            os.utime(ruta, (quieto, quieto))

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def fila_registro(self, fila, archivo="gates.jsonl"):
        ruta = self.gestion / ".sesiones" / archivo
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def avisos(self):
        items, _ = pr_watch.oportunidades_lineas_quietas(self.root, HOY, None, [])
        return [texto for texto, _clave, _pm in items]

    def test_fila_registro_rechazada_no_manda_descartar_la_linea(self):
        self.fila_registro({
            "inicio": self.hace(2), "ticket": "FRONTERA-TOKEN", "pr": 344,
            "rama": "pm/frontera-token", "resultado": "rojo",
            "fallos": ["gate en rojo: frontera"],
        })
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1)
        texto = avisos[0]
        for esperado in ("PR 344 rechazada en registro:", "gate en rojo: frontera",
                         "re-registra o resuelve el rechazo"):
            self.assertIn(esperado, texto)
        self.assertNotIn("descarta la línea", texto)

    def test_sin_fila_de_registro_sigue_avisando_descarta(self):
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1)
        self.assertIn("revisa la línea: sin dev, sin gate ni pedido en cola", avisos[0])
        self.assertNotIn("rechazada en registro", avisos[0])


if __name__ == "__main__":
    unittest.main()
