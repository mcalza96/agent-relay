"""QUIETO-EN-LINEA: el aviso de ticket quieto nombra línea, PR y salida.

Candado doble: con dos pedidos integrados en una línea con PR abierta y uno
quieto, el aviso de hoy no nombra línea, PR ni al otro pedido; con el fix los
nombra junto con el `descartar --pedido` que llega a `_revertir_integra`.
Un ticket quieto sin línea sigue avisando igual.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import inbox  # noqa: E402

HOY = datetime.datetime(2026, 11, 24, 19, 30, tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
STATUS_HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")


class QuietoEnLineaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        epic = self.gestion / "epic-Q"
        epic.mkdir(parents=True)
        (epic / "STATUS.md").write_text("# STATUS Q\n\n" + STATUS_HEAD, encoding="utf-8")

    def fila_stop(self, ticket="PULSO-CONTRATO", motivo="STOP: reporte sin mover"):
        status = self.gestion / "epic-Q" / "STATUS.md"
        status.write_text(status.read_text(encoding="utf-8")
                          + f"| {ticket} algo | q | — | {motivo} | — | — | 2026-11-24 |\n",
                          encoding="utf-8")

    def linea_abierta(self, nombre="calidad"):
        (self.root / ".lineas" / f"{nombre}.json").write_text(
            json.dumps({"linea": nombre, "status": "open", "pm": "PM-calidad"}), encoding="utf-8")

    def entrega(self, pedido, ticket, linea=None, pr=None, integrada=True):
        datos = {"id": pedido, "ticket": ticket, "status": "delivered",
                 "project": str(self.gestion / "app"), "branch": f"dev/{pedido}",
                 "base": "a" * 40, "gestion": str(self.gestion),
                 "directory": str(self.base / "wt" / pedido), "session": f"ses-{pedido}"}
        if linea:
            datos["linea"] = linea
        if integrada:
            datos["linea_integrada"] = "b" * 40
        if pr is not None:
            datos["pr"] = pr
        (self.root / ".lanzar" / f"{pedido}.delivery").write_text(json.dumps(datos), encoding="utf-8")
        return pedido

    def diagnostico(self):
        return inbox.diagnostico(str(self.root), today=HOY, db_path=None)

    def backdate(self, ticket, minutos):
        estado = json.loads((self.root / inbox.ESTADO_CHECK).read_text(encoding="utf-8"))
        estado["vigilancia"][ticket]["visto"] = HOY.timestamp() - minutos * 60
        inbox.write_request(str(self.root / inbox.ESTADO_CHECK), estado)

    def no_leidos(self, pm):
        return [m for m in inbox.messages(str(self.root), pm) if m.unread]

    def test_nombra_linea_pr_otros_y_salida_en_aviso_y_bloqueo(self):
        self.fila_stop()
        pedido = self.entrega("PULSO--PM-calidad--001", "PULSO-CONTRATO", linea="calidad", pr=327)
        self.entrega("VIGIA--PM-calidad--002", "VIGIA-MEMORIA", linea="calidad", pr=327)
        self.linea_abierta()

        lineas, _ = self.diagnostico()
        aviso = next(l for l in lineas if l.startswith("vigilancia: PULSO-CONTRATO"))
        for esperado in ("calidad", "PR #327", "VIGIA-MEMORIA",
                         "dev_worktree.py descartar", f"--pedido {pedido}", "_revertir_integra"):
            self.assertIn(esperado, aviso)

        self.backdate("PULSO-CONTRATO", 40)
        self.diagnostico()
        avisos = self.no_leidos("PO")
        self.assertEqual(len(avisos), 1)
        for esperado in ("calidad", "PR #327", "VIGIA-MEMORIA",
                         "dev_worktree.py descartar", f"--pedido {pedido}", "_revertir_integra"):
            self.assertIn(esperado, avisos[0].text)

    def test_quieto_sin_linea_avisa_igual_que_hoy(self):
        self.fila_stop()
        self.diagnostico()
        self.backdate("PULSO-CONTRATO", 40)
        self.diagnostico()
        avisos = self.no_leidos("PO")
        self.assertEqual(len(avisos), 1)
        texto = avisos[0].text
        self.assertIn("[bloqueo] PULSO-CONTRATO (epic-Q) quieto hace 40 min: "
                      "STOP: reporte sin mover Revisa su STATUS o reasígnalo.", texto)
        for ausente in ("PR #", "compartida con", "dev_worktree.py", "_revertir_integra"):
            self.assertNotIn(ausente, texto)

    def test_integrado_en_linea_sin_pr_no_cambia_el_aviso(self):
        self.fila_stop()
        self.entrega("PULSO--PM-calidad--001", "PULSO-CONTRATO", linea="calidad")
        self.linea_abierta()
        self.diagnostico()
        self.backdate("PULSO-CONTRATO", 40)
        self.diagnostico()
        texto = self.no_leidos("PO")[0].text
        self.assertNotIn("PR #", texto)
        self.assertNotIn("_revertir_integra", texto)


if __name__ == "__main__":
    unittest.main()
