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

import builtins
import collections
import contextlib
import io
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

    @contextlib.contextmanager
    def _solo_lector_de_recibos(self):
        """Aísla el lector bajo prueba: cupo y solape no leen el log."""
        # CORTE-CAPAS-BOARD: `lanzables` trae ambas primitivas de core.records;
        # los dobles se reapuntan a los nombres que usa el llamador bajo prueba.
        with (mock.patch.object(lanzables, "puede_lanzar", return_value=(True, None)),
              mock.patch.object(lanzables, "pedidos_vivos_por_linea", return_value={})):
            yield

    @contextlib.contextmanager
    def _abridor_contado(self):
        conteo = collections.Counter()

        def envolver(real):
            def abrir(file, *args, **kwargs):
                nombre = os.path.basename(os.fspath(file))
                if nombre.endswith(".delivery"):
                    conteo[nombre] += 1
                elif (nombre == "log" and
                      os.path.basename(os.path.dirname(os.fspath(file))) == ".lanzar"):
                    conteo["log"] += 1
                return real(file, *args, **kwargs)
            return abrir

        with (mock.patch.object(builtins, "open", envolver(builtins.open)),
              mock.patch.object(io, "open", envolver(io.open))):
            yield conteo

    def test_cada_recibo_y_el_log_se_abren_una_sola_vez(self):
        with self._solo_lector_de_recibos(), self._abridor_contado() as conteo:
            resultado = lanzables.lanzables(self.gestion)
        self.assertEqual(len(resultado), 10)
        for pid in self.pids:
            self.assertEqual(conteo[pid + ".delivery"], 1, pid)
        self.assertEqual(conteo["log"], 1)

    def test_recibos_indexado_es_igual_al_lector_anterior(self):
        for ticket in self.tickets:
            self.assertEqual(status.recibos(ticket, self.root),
                             _recibos_anteriores(ticket, self.root))
        # El recibo con ticket de campo distinto pertenece a los dos tickets.
        pid = "T-00--PM-x--900"
        self.assertIn(pid, [p for p, _, _ in status.recibos("T-00", self.root)])
        self.assertIn(pid, [p for p, _, _ in status.recibos("T-01", self.root)])

    def test_salida_de_lanzables_y_estados_son_idénticos(self):
        with self._solo_lector_de_recibos():
            nuevo = lanzables.lanzables(self.gestion)
            estados_nuevos = {t: status.estado_derivado(t, self.gestion, self.root)
                              for t in self.tickets}
            with mock.patch.object(status, "recibos", _recibos_anteriores):
                anterior = lanzables.lanzables(self.gestion)
                estados_anteriores = {t: status.estado_derivado(t, self.gestion, self.root)
                                      for t in self.tickets}
        self.assertEqual(nuevo, anterior)
        self.assertEqual(estados_nuevos, estados_anteriores)


if __name__ == "__main__":
    unittest.main()
