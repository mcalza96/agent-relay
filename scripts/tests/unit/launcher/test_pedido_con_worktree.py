"""Candados del caso de arranque que PEDIDO-VIVO-UNICO debe conservar.

La PR 365 (PEDIDO-CON-WORKTREE) hacía vivir al pedido por la existencia de su
worktree. PEDIDO-VIVO-UNICO retiró esa rama: el worktree se retiene tras el
cierre y dejaba 110 pedidos terminales solapando Files. El único criterio es
ahora `vivo_para(estado_pedido(...), cupo=True)`, que ya cubre el arranque:
pedido lanzado, aún sin fila de sesión en la base (`activas` lo cuenta). Este
archivo reutiliza su fixture y sus asserts para ese caso (regla 4: se conservan
los dos asserts del antiguo test, solo cambia el escenario que los alimenta).
Sin recibo, sin worktree y sin proceso sigue sin contar (PEDIDO-SIN-RECIBO).
Con recibo rige `RECIBO_FINAL` como siempre.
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
import launcher.launch as lanzar  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 24, 12, 0, tzinfo=TZ)
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


@integracion
@worktree_fixture.lento("binario `relay lanzables` real (solape con/sin worktree)")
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

        # Doble del puerto, espejo de `adapters/opencode/harness.py::activas`:
        # cuenta la sesión ocupada y el pedido recién lanzado sin fila en la
        # base (sid None con título), igual que el adapter real. Sin procesos
        # reales (protocolo unitario).
        self.sesiones_vivas = set()
        parche = mock.patch.object(lanzar, "_puerto", side_effect=self._puerto)
        parche.start()
        self.addCleanup(parche.stop)

    def _puerto(self, pedido, root, **opciones):
        doble = mock.Mock()
        doble.activas.side_effect = (
            lambda _root, entradas: [e for e in entradas
                                     if e.get("session") in self.sesiones_vivas
                                     or (e.get("session") is None and e.get("title"))])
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

    def lanzamiento(self, pid, sesion="por-defecto", ticket="QQ-VIEJO", linea="x"):
        """Pedido del log sin recibo. `sesion=None` es el recién lanzado sin fila."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid if sesion == "por-defecto" else sesion
        entrada = {"id": pid, "pm": "PM-a", "ticket": ticket,
                   "title": f"dev {ticket} [{pid}]",
                   "status": "pending", "linea": linea}
        if sesion is not None:
            entrada["session"] = sesion
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entrada) + "\n")
        return sesion

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}

    def vivos_por_linea(self):
        return pr_watch.pedidos_vivos_por_linea(self.root)

    def procesar(self, sesion):
        """Muerte file-visible: el reap ya procesó la sesión (`.aviso-dev`).

        RUST-52 decide la vida en el binario sin puerto; el doble de
        `lanzar._puerto` no cruza el puente. Esta es la señal que Python y
        el binario honran igual (`_procesado` → `sin_entrega`)."""
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "a",
                  encoding="utf-8") as f:
            f.write(sesion + "\n")

    def escenario(self):
        """Línea `x` abierta con QQ-VIEJO solapando los Files de QQ-NUEVO."""
        self.status_filas([self.fila("QQ-NUEVO"), self.fila("QQ-VIEJO")])
        self.ticket("QQ-NUEVO")
        self.ticket("QQ-VIEJO")

    # --- candado 1: el caso de la 365 sigue cubierto (asserts intactos) ---

    def test_sin_recibo_recien_lanzado_sin_sesion_genera_solape(self):
        self.escenario()
        # Mismo pedido del test de la 365: sin .delivery, sin worktree y con
        # la sesión aún no registrada. El doble lo cuenta vivo igual que el
        # adapter real (`fila is None` con título), así que `estado_pedido`
        # da vivo y el solape sigue frenando. Los dos asserts son literales
        # los del test original; solo cambia el escenario que los alimenta.
        self.lanzamiento("ped-worktree", sesion=None)
        self.assertEqual([e["id"] for e in self.vivos_por_linea().get("x", [])],
                         ["ped-worktree"])
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    # --- candado 2: el candado de PEDIDO-SIN-RECIBO no cambia ---

    def test_sin_recibo_sin_worktree_ni_proceso_no_genera_solape(self):
        self.escenario()
        self.lanzamiento("ped-muerto")  # sin .delivery, sin directory, sin proceso
        self.procesar("ses-ped-muerto")  # el reap lo procesó: muerto file-visible
        self.assertEqual(self.vivos_por_linea(), {})
        self.assertIsNone(self.motivos()["QQ-NUEVO"])


if __name__ == "__main__":
    unittest.main()
