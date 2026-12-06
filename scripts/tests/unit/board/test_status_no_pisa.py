#!/usr/bin/env python3
"""STATUS-NO-PISA: `sincronizar` nunca escribe fuera de la celda de estado.

2026-11-26 10:03, en costos: `_escribir_celdas` escribía `celdas[6 if len > 6
else 3]`, así que en una tabla sin columna Updated la fecha pisaba el estado
recién escrito (32 filas de epic-rendimiento-seguridad y 1 de
epic-cotizaciones-tarifarios). En una tabla con el estado en otra columna
(epic-prosemeh-respuestas-prev) pisaba la columna 4, cabecera incluida.

Candados (`@integracion` RUST-64: el recibo `closed` decide sin git, pero
`recibos` alcanza `trailer.ticket_de_pedido` sin doble unitario (D-329) y
corre contra el binario relay de verdad):
1. Tabla de 5 columnas con Estado en la 4: se escribe el estado y la 5 queda igual.
2. Fila cuya columna 4 no es un estado: la fila no se toca.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario


@lento('ticket_de_pedido sale del binario relay de verdad')
@integracion  # RUST-64: `sincronizar` alcanza `trailer.ticket_de_pedido` sin doble unitario (D-329)
class StatusNoPisaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.ges = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.ges, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.ges, "epic-x"))
        for parche in (mock.patch.dict(os.environ, {"SCRUM_GESTION": self.ges}),
                       mock.patch.object(status.gmod, "commitear", return_value=None)):
            parche.start()
            self.addCleanup(parche.stop)

    def recibo_cerrado(self, ticket):
        pid = f"{ticket}--PM-a--20261125120000-1"
        datos = {"id": pid, "ticket": ticket, "project": os.path.join(self.ges, "sin-repo"),
                 "commit": "a" * 40, "status": "closed", "pr": 1, "gestion": self.ges}
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def tablero(self, texto):
        self.ruta = os.path.join(self.ges, "epic-x", "STATUS.md")
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(texto)

    def lineas(self):
        with open(self.ruta, encoding="utf-8") as f:
            return f.read().split("\n")

    def test_tabla_sin_updated_conserva_estado_y_columnas(self):
        self.tablero("| Ticket | Fase | Título | Estado | Depende de |\n"
                     "|---|---|---|---|---|\n"
                     "| P-1 | 3 | algo | reported | P-0 |\n")
        self.recibo_cerrado("P-1")
        status.sincronizar(self.ges, hoy="2026-11-26")
        fila = self.lineas()[2]
        self.assertTrue(fila.startswith("| P-1 | 3 | algo | closed (auto: "), fila)
        self.assertTrue(fila.endswith(" | P-0 |"), fila)

    def test_fila_con_el_estado_en_otra_columna_no_se_toca(self):
        texto = ("| ticket | lane | state | depende | report | updated |\n"
                 "|---|---|---|---|---|---|\n"
                 "| Q-1 algo | RET | reported | Q-0 | reports/Q-1.md | 2026-10-28 |\n")
        self.tablero(texto)
        self.recibo_cerrado("Q-1")
        status.sincronizar(self.ges, hoy="2026-11-26")
        self.assertEqual(self.lineas(), texto.split("\n"))


if __name__ == "__main__":
    unittest.main()
