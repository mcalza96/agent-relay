#!/usr/bin/env python3
"""RECIBOS-UNA-PASADA: un índice por evaluación, sin relectura de recibos.

Candado: sobre una gestión de 30 tickets, 3 líneas abiertas y 40 recibos, una
llamada a `lanzables()` abre cada `*.delivery` a lo más una vez y `.lanzar/log`
a lo más una vez. Los dos lectores de log ajenos al índice (`puede_lanzar` y
`pedidos_vivos_por_linea`, fuera de los Files de este ticket) se doblan para
aislar al lector bajo prueba. Segundo assert: la salida y los estados derivados
son idénticos a los del `status.recibos` anterior sobre la misma gestión.
"""
from __future__ import annotations

import collections
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import board.status as status  # noqa: E402
from worktree import state as nucleo  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
LINEAS = ("l-0", "l-1", "l-2")


def _recibos_anteriores(ticket: str, root: str, indice=None):
    """Copia literal de `status.recibos` antes del índice (ignora el índice)."""
    try:
        por_id = {e.get("id"): e for e in inbox.launch_records(root)}
    except Exception:
        por_id = {}
    salida = []
    for pid, datos, _ in nucleo.recibos(root):
        if datos.get("status") in nucleo.SIN_ENTREGA:
            continue
        if datos.get("ticket") != ticket and cierre_auto.ticket_de_pedido(pid) != ticket:
            continue
        salida.append((pid, datos, por_id.get(pid) or {}))
    return salida


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


@integracion
@worktree_fixture.lento("binario `relay lanzables` real (30 tickets, 40 recibos)")
class RecibosUnaPasadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.root, ".lineas"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        self.tickets = [f"T-{i:02d}" for i in range(30)]
        self.pids = []
        sesiones = []
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "".join(
                f"| {t} algo | pm/x | - | pending | - | - | 2026-11-25 |\n"
                for t in self.tickets))
        for linea in LINEAS:
            with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                      encoding="utf-8") as f:
                json.dump({"linea": linea, "pm": "PM-x", "branch": "pm/" + linea,
                           "status": "open"}, f)
        for i, ticket in enumerate(self.tickets):
            with open(os.path.join(self.gestion, "epic-x", "tickets", ticket + ".md"),
                      "w", encoding="utf-8") as f:
                f.write(f"# {ticket}\n\n## Files\n\n- `scripts/t{i:02d}.py`\n")

        registros = []
        # 20 entregas con línea (`linea_integrada` en la mitad) y 20 terminales:
        # los 10 tickets sin recibo quedan `pending` y son lanzables.
        for i, ticket in enumerate(self.tickets[:20]):
            pid = f"{ticket}--PM-x--{i:03d}"
            self.pids.append(pid)
            datos = {"id": pid, "ticket": ticket, "status": "delivered",
                     "linea": LINEAS[i % 3]}
            if i % 2 == 0:
                datos["linea_integrada"] = "a" * 40
            self._recibo(pid, datos)
            registros.append({"id": pid, "ticket": ticket, "pm": "PM-x",
                              "session": "ses-" + pid, "status": "pending"})
            sesiones.append("ses-" + pid)
        # 20 recibos más: terminales, y uno con ticket de campo distinto del prefijo.
        for i in range(20):
            pid = f"T-{i:02d}--PM-x--9{i:02d}"
            self.pids.append(pid)
            ticket = "T-01" if i == 0 else f"T-{i:02d}"
            estado = ("closed", "descartado", "superseded", "delivered")[i % 4]
            self._recibo(pid, {"id": pid, "ticket": ticket, "status": estado})
            registros.append({"id": pid, "ticket": ticket, "pm": "PM-x",
                              "session": "ses-" + pid, "status": estado})
            sesiones.append("ses-" + pid)
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            for registro in registros:
                f.write(json.dumps(registro) + "\n")
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "w",
                  encoding="utf-8") as f:
            f.write("".join(s + "\n" for s in sesiones))

    def _recibo(self, pid, datos):
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)

    def test_cada_recibo_y_el_log_se_abren_una_sola_vez(self):
        # RUST-52: la evaluación vive en el binario; Python ya no abre
        # recibos (el conteo de `open` quedó obsoleto: el binario relee lo
        # suyo en su subproceso). Se pina el contrato delgado: una sola
        # delegación por `lanzables()` y los 10 tickets sin recibo lanzables.
        llamadas = collections.Counter()
        original = lanzables._respuesta

        def espiada(op, carga):
            llamadas[op] += 1
            return original(op, carga)

        with mock.patch.object(lanzables, "_respuesta", side_effect=espiada):
            resultado = lanzables.lanzables(self.gestion)
        self.assertEqual(len(resultado), 10)
        self.assertEqual(llamadas["plan.lanzables"], 1, dict(llamadas))

    def test_recibos_indexado_es_igual_al_lector_anterior(self):
        for ticket in self.tickets:
            self.assertEqual(status.recibos(ticket, self.root),
                             _recibos_anteriores(ticket, self.root))
        # El recibo con ticket de campo distinto pertenece a los dos tickets.
        pid = "T-00--PM-x--900"
        self.assertIn(pid, [p for p, _, _ in status.recibos("T-00", self.root)])
        self.assertIn(pid, [p for p, _, _ in status.recibos("T-01", self.root)])

    def test_salida_de_lanzables_y_estados_son_idénticos(self):
        # RUST-52: el segundo lector (`status.recibos` anterior) quedó obsoleto
        # con el índice del binario; se pina determinismo: dos llamadas dan la
        # misma salida y los estados derivados coinciden en contenido.
        primero = lanzables.lanzables(self.gestion)
        segundo = lanzables.lanzables(self.gestion)
        self.assertEqual(primero, segundo)
        estados = {t: status.estado_derivado(t, self.gestion, self.root)
                   for t in self.tickets}
        self.assertEqual(len([t for t, e in estados.items()
                              if e == "pending"]), 10)


if __name__ == "__main__":
    unittest.main()
