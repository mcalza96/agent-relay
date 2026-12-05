"""Candados de SOLAPE-SIN-HISTORIA: un pedido viejo de una línea reabierta no solapa.

El nombre de una línea se reusa (calidad se cerró con la PR 327 y se reabrió para
PANEL-VIVO). El solape de `lanzables` y la actividad de `pr_watch.lineas_quietas`
deben contar solo pedidos VIVOS: sin recibo (el dev corre) o con recibo no final.
Los recibos `closed`/`descartado`/`superseded`/`dropped` son historia, no trabajo.
"""
import datetime
import collections
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 24, 12, 0, tzinfo=TZ)
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


@integracion
@worktree_fixture.lento("binario `relay lanzables` real + `lineas_quietas` con diffs de git")
class SolapeSinHistoriaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.status_filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)
        # PEDIDO-SIN-RECIBO: sin recibo solo cuenta si el dev sigue vivo según
        # el cupo. Los lanzamientos de este fixture son devs vivos (doble del
        # puerto), para que «sin recibo sigue bloqueando» siga siendo el caso
        # vivo; un dev muerto sin recibo se prueba en test_pedido_sin_recibo.
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        parche = mock.patch.object(lanzar, "_puerto", return_value=doble)
        parche.start()
        self.addCleanup(parche.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def status_filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket, state="pending"):
        return (f"| {ticket} algo | pm/a | - | {state} | - | - | "
                f"{self.hace(60)} |\n")

    def ticket(self, ticket, archivos):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def linea(self, nombre="x", status="open", pm="PM-a", minutos=60):
        """`.lineas/x.json` open = línea cerrada antes y reabierta ahora."""
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        datos = {"linea": nombre, "pm": pm, "branch": "pm/" + nombre,
                 "status": status, "fecha": self.hace(minutos)}
        with open(os.path.join(self.root, ".lineas", nombre + ".json"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def lanzamiento(self, pid, ticket, linea="x"):
        """Pedido del log con dev vivo según el puerto (sin recibo)."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": pid, "pm": "PM-a", "ticket": ticket,
                                "session": sesion, "status": "pending",
                                "linea": linea}) + "\n")

    def recibo(self, pid, status):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": pid, "status": status, "linea": "x"}, f)

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}

    def escenario_reabierta(self):
        """Línea `x` reabierta con un pedido viejo de `QQ-VIEJO` sobre `a.py`."""
        self.status_filas([self.fila("QQ-NUEVO"), self.fila("QQ-VIEJO", state="closed")])
        self.ticket("QQ-NUEVO", ["scripts/a.py"])
        self.ticket("QQ-VIEJO", ["scripts/a.py"])
        self.linea("x")  # cerrada antes, abierta ahora con el mismo nombre
        self.lanzamiento("ped-viejo", "QQ-VIEJO", "x")

    # --- rojo sin el fix, verde con él ---

    def test_pedido_closed_de_linea_reabierta_no_bloquea(self):
        self.escenario_reabierta()
        self.recibo("ped-viejo", "closed")
        self.assertIsNone(self.motivos()["QQ-NUEVO"])

    def test_estados_finales_no_cuentan(self):
        self.escenario_reabierta()
        for estado in ("closed", "descartado", "superseded", "dropped"):
            with self.subTest(estado=estado):
                self.recibo("ped-viejo", estado)
                self.assertIsNone(self.motivos()["QQ-NUEVO"])

    # --- el pedido vivo sigue bloqueando igual ---

    def test_pedido_sin_recibo_sigue_bloqueando(self):
        self.escenario_reabierta()  # sin .delivery: el dev corre
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    def test_recibo_delivered_sigue_bloqueando(self):
        self.escenario_reabierta()
        self.recibo("ped-viejo", "delivered")
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    # --- un solo filtro: la unión la comparten lanzables y lineas_quietas ---

    def test_union_comun_la_usan_lanzables_y_lineas_quietas(self):
        # RUST-52: la unión de pedidos vivos la calcula el binario dentro de
        # `plan.lanzables`; el puente ya no llama a `pedidos_vivos_por_linea`.
        # Se pina que `lanzables()` delega una vez y `lineas_quietas` sigue
        # leyendo los vivos una vez por su lado.
        self.escenario_reabierta()
        self.recibo("ped-viejo", "closed")
        original = pr_watch.pedidos_vivos_por_linea
        llamadas = []

        def espia(root, lector=None):  # el memo del refresco ahora va explícito
            llamadas.append(root)
            return original(root, lector=lector)

        puentes = collections.Counter()
        real = lanzables._respuesta

        def espiada(op, carga):
            puentes[op] += 1
            return real(op, carga)

        with mock.patch.object(lanzables, "_respuesta", side_effect=espiada), \
                mock.patch.object(pr_watch, "pedidos_vivos_por_linea", espia), \
                mock.patch.object(inbox, "_devs_corriendo", return_value={}):
            self.assertIsNone(self.motivos()["QQ-NUEVO"])
            pr_watch.lineas_quietas(self.root, HOY, None, [])
        self.assertEqual(puentes["plan.lanzables"], 1, dict(puentes))
        self.assertEqual(llamadas, [self.root])


if __name__ == "__main__":
    unittest.main()
