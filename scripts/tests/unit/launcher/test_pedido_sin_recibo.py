"""Candados PEDIDO-SIN-RECIBO: sin recibo, vivo solo si su dev sigue vivo (cupo).

Un intento que murió sin entregar no puede frenar lanzamientos ajenos para
siempre. `pr_watch.pedidos_vivos_por_linea` debe usar la MISMA fuente que
`wake_nucleo.vivos_en` (`vivo_para(estado_pedido(...), cupo=True)`), sin criterio
nuevo ni tiempo de corte. Con recibo rige `RECIBO_FINAL` como siempre.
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
@worktree_fixture.lento("binario `relay lanzables` real (solape con/sin recibo)")
class PedidoSinReciboTest(unittest.TestCase):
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

        # Doble del puerto: el cupo (y por lo tanto el solape) ve vivo solo lo
        # que el test ponga en `vivos`. Sin procesos reales (protocolo unitario).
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

    def lanzamiento(self, pid, ticket="QQ-VIEJO", linea="x"):
        """Pedido del log sin recibo: vivo solo si el puerto lo ve activo."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": pid, "pm": "PM-a", "ticket": ticket,
                                "session": sesion, "title": f"dev {ticket} [{pid}]",
                                "status": "pending", "linea": linea}) + "\n")
        return sesion

    def recibo(self, pid, status):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": pid, "status": status, "linea": "x"}, f)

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

    # --- candado 1: rojo sin el fix ---

    def test_lanzamiento_muerto_sin_recibo_no_genera_solape(self):
        self.escenario()
        self.lanzamiento("ped-muerto")
        # sin .delivery, sin worktree y sin proceso: el reap lo procesó
        self.procesar("ses-ped-muerto")
        self.assertEqual(self.vivos_por_linea(), {})
        self.assertIsNone(self.motivos()["QQ-NUEVO"])

    # --- candado 2: el dev vivo sigue bloqueando ---

    def test_sin_recibo_con_dev_vivo_sigue_generando_solape(self):
        self.escenario()
        sesion = self.lanzamiento("ped-vivo")
        self.sesiones_vivas.add(sesion)  # claim/proceso/worktree observado por el cupo
        self.assertEqual([e["id"] for e in self.vivos_por_linea().get("x", [])], ["ped-vivo"])
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    # --- candado 3: lineas_quietas usa la misma unión ---

    def test_linea_con_solo_pedidos_muertos_queda_quieta(self):
        self.escenario()
        self.lanzamiento("ped-muerto")
        quietas = pr_watch.lineas_quietas(self.root, HOY, None, [])
        self.assertIn(("x", "PM-a"), [(q[0], q[1]) for q in quietas])
        # con el dev vivo de la línea (busy en la base) deja de estar quieta
        self.sesiones_vivas.add("ses-ped-muerto")
        with mock.patch.object(inbox, "_devs_corriendo",
                               return_value={"PM-a": ["QQ-VIEJO"]}):
            quietas = pr_watch.lineas_quietas(self.root, HOY, None, [])
        self.assertNotIn("x", [q[0] for q in quietas])

    # --- alcance 2: lo que tiene recibo sigue la regla de hoy ---

    def test_recibo_no_final_sigue_bloqueando(self):
        self.escenario()
        self.lanzamiento("ped-entregado")
        self.recibo("ped-entregado", "delivered")
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")


if __name__ == "__main__":
    unittest.main()
