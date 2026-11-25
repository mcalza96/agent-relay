"""Candados PEDIDO-CON-WORKTREE: sin recibo, un worktree presente reserva Files.

`pr_watch.pedidos_vivos_por_linea` cuenta como vivo un lanzamiento sin
`.delivery` si su `directory` (worktree administrado) sigue existiendo, aunque
la sesión esté idle y el cupo (`vivo_para`/`estado_pedido`) lo dé por muerto.
El directorio se retira solo al `cerrar`/`descartar`: basta su existencia, sin
criterio de tiempo. Sin recibo, sin worktree y sin proceso sigue sin contar
(candado de PEDIDO-SIN-RECIBO). Con recibo rige `RECIBO_FINAL` como siempre.
"""
import datetime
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
import pr_watch  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 24, 12, 0, tzinfo=TZ)
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class PedidoConWorktreeTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.status_filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)
        self.linea("x")

        # Doble del puerto: el cupo (y el solape) ve vivo solo lo que el test
        # ponga en `sesiones_vivas`. Sin procesos reales (protocolo unitario).
        # Vacío por defecto: la sesión del pedido está idle, sin proceso.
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

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def status_filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket):
        return (f"| {ticket} algo | pm/a | - | pending | - | - | "
                f"{self.hace(60)} |\n")

    def ticket(self, ticket):
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Files\n\n- `scripts/a.py`\n")

    def linea(self, nombre="x", minutos=60):
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        datos = {"linea": nombre, "pm": "PM-a", "branch": "pm/" + nombre,
                 "status": "open", "fecha": self.hace(minutos)}
        with open(os.path.join(self.root, ".lineas", nombre + ".json"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def lanzamiento(self, pid, directory=None, ticket="QQ-VIEJO", linea="x"):
        """Pedido del log sin recibo: vivo solo por el puerto o su worktree."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid
        entrada = {"id": pid, "pm": "PM-a", "ticket": ticket,
                   "session": sesion, "title": f"dev {ticket} [{pid}]",
                   "status": "pending", "linea": linea}
        if directory is not None:
            entrada["directory"] = directory
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entrada) + "\n")
        return sesion

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}

    def vivos_por_linea(self):
        return pr_watch.pedidos_vivos_por_linea(self.root)

    def escenario(self):
        """Línea `x` abierta con QQ-VIEJO solapando los Files de QQ-NUEVO."""
        self.status_filas([self.fila("QQ-NUEVO"), self.fila("QQ-VIEJO")])
        self.ticket("QQ-NUEVO")
        self.ticket("QQ-VIEJO")

    # --- candado 1: rojo sin el fix ---

    def test_sin_recibo_idle_con_worktree_genera_solape(self):
        self.escenario()
        worktree = os.path.join(self.gestion, "wt-dev")
        os.makedirs(worktree)
        self.lanzamiento("ped-worktree", directory=worktree)
        # sin .delivery, sesión idle (puerto no lo ve activo), worktree presente
        self.assertEqual([e["id"] for e in self.vivos_por_linea().get("x", [])],
                         ["ped-worktree"])
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "solapa con QQ-VIEJO en línea abierta")

    # --- candado 2: el candado de PEDIDO-SIN-RECIBO no cambia ---

    def test_sin_recibo_sin_worktree_ni_proceso_no_genera_solape(self):
        self.escenario()
        self.lanzamiento("ped-muerto")  # sin .delivery, sin directory, sin proceso
        self.assertEqual(self.vivos_por_linea(), {})
        self.assertIsNone(self.motivos()["QQ-NUEVO"])


if __name__ == "__main__":
    unittest.main()
