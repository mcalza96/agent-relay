"""LANZAR-NO-RELANZA: un ticket con pedido sin cerrar no se vuelve a encolar.

Candados del chokepoint (`inbox.pedido_abierto`) y de la única lista
(`lanzables`): un `.json.blocked` y un registro vivo del núcleo frenan, y un
predecesor integrado en otra línea no abre la del candidato.
"""
import glob
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

from integracion import integracion

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import messaging.launch_queue as launch_queue  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
PID6 = "P6--PM-urgencias--003657-50120"


@integracion
@lento("lanzar real sobre un repo git del fixture")
class LanzarNoRelanzaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = self.tmp.name
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        worktree_fixture.registrar_pms(self.root, "PM-urgencias", "PM-x", "PM-y")
        worktree_fixture.init_desde_plantilla(self.gestion)
        self.addCleanup(worktree_fixture.cleanup, self.gestion)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({pm: {"id": "ses-" + pm, "harness": "opencode"}
                       for pm in ("PM-urgencias", "PM-x", "PM-y")}, f)
        self.prompt = os.path.join(self.gestion, "prompt.md")
        with open(self.prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev P6\n")

    # --- fixture ---------------------------------------------------------

    def tablero(self, filas):
        epic = os.path.join(self.gestion, "epic-x")
        os.makedirs(os.path.join(epic, "tickets"), exist_ok=True)
        with open(os.path.join(epic, "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS\n\n" + CABECERA + "".join(filas))

    @staticmethod
    def fila(ticket, lane="pm/urgencias", depende="-", estado="pending 2026-11-27"):
        return f"| {ticket} algo | {lane} | {depende} | {estado} | dev | - | 2026-11-27 |\n"

    def ticket(self, ticket, archivo):
        with open(os.path.join(self.gestion, "epic-x", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Files\n\n- `{archivo}`\n")

    def linea(self, nombre, pm, proyecto=False):
        datos = {"linea": nombre, "pm": pm, "branch": "pm/" + nombre, "status": "open"}
        if proyecto:  # `pm_line` lo exige para resolver la línea al encolar
            datos["project"] = self.gestion
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", nombre + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)

    def recibo(self, ticket, pid, linea):
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": pid, "ticket": ticket, "status": "delivered",
                       "linea": linea, "linea_integrada": "a" * 40}, f)

    def log(self, entrada):
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entrada) + "\n")

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in lanzables.lanzables(self.gestion)}

    def avisos(self, buzon):
        return [m.text for m in inbox.messages(self.root, buzon)]

    def lanzar(self):
        return inbox.lanzar(self.root, "PM-urgencias", "P6", self.prompt,
                            project=self.gestion)

    # --- candados --------------------------------------------------------

    def test_1_blocked_no_relanza_dentro_del_fondo(self):
        """El caso real: P5 integrada en urgencias, P6 con `.json.blocked`."""
        self.tablero([self.fila("P5", estado="in progress (auto: pedido vivo) 2026-11-27"),
                      self.fila("P6", depende="depende: P5")])
        self.ticket("P5", "scripts/p5.py")
        self.ticket("P6", "scripts/p6.py")
        self.linea("urgencias", "PM-urgencias", proyecto=True)
        self.recibo("P5", "P5--PM-urgencias--001", "urgencias")
        with open(os.path.join(self.root, ".lanzar", PID6 + ".json.blocked"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": PID6, "ticket": "P6", "pm": "PM-urgencias",
                       "status": "blocked"}, f)
        # Sin harness explícito: lo único que se prueba es el encolado, no el
        # despacho (que sí necesita un adapter real del fixture).
        with mock.patch.object(lanzar, "_harness_de_pm", return_value=None):
            self.assertEqual(lanzar.lanzar_auto(self.root, project=self.gestion), [])
            self.assertEqual(self.motivos()["P6"], f"pedido abierto: {PID6}")
        self.assertEqual(glob.glob(os.path.join(self.root, ".lanzar", "*.json")), [])
        self.assertEqual(self.avisos("PM-urgencias"), [])
        self.assertEqual(self.avisos("PO"), [])

    def test_2_inactiva_con_sesion_sigue_siendo_pedido_abierto(self):
        """El relanzamiento de las 00:38: el puerto decía `inactiva` y se relanzó."""
        self.log({"id": PID6, "ticket": "P6", "pm": "PM-urgencias",
                  "session": "ses-6", "title": "dev P6 [" + PID6 + "]",
                  "status": "pending"})
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        with mock.patch.object(inbox, "_estado_puerto", return_value="inactiva"), \
             mock.patch.object(lanzar, "_puerto", return_value=doble):
            with self.assertRaises(ValueError) as ctx:
                self.lanzar()
        self.assertIn(PID6, str(ctx.exception))

    def test_2b_sesion_de_pedido_superseded_no_es_dev_vivo(self):
        """M-6778: el job de un pedido reemplazado sigue `blocked` y no frena."""
        self.log({"id": PID6, "ticket": "P6", "pm": "PM-urgencias",
                  "session": "ses-6", "status": "pending"})
        with open(os.path.join(self.root, ".lanzar", PID6 + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": PID6, "ticket": "P6", "status": "superseded"}, f)
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        with mock.patch.object(launch_queue, "estado_puerto", return_value="ocupada"), \
             mock.patch.object(lanzar, "_puerto", return_value=doble):
            try:
                self.lanzar()
            except ValueError as e:
                self.assertNotIn("dev vivo", str(e))

    def test_3_puerto_sin_respuesta_rechaza_fail_closed(self):
        """`desconocido` cuenta como vivo: sin observación no se relanza."""
        self.log({"id": PID6, "ticket": "P6", "pm": "PM-urgencias",
                  "session": "ses-6", "status": "pending"})

        def sin_respuesta(*_args, **_kwargs):
            raise OSError("puerto sin respuesta")

        with mock.patch.object(inbox, "_estado_puerto", return_value=None), \
             mock.patch.object(lanzar, "_puerto", side_effect=sin_respuesta):
            with self.assertRaises(ValueError) as ctx:
                self.lanzar()
        self.assertIn(PID6, str(ctx.exception))

    def test_4_dependencia_solo_de_la_linea_del_candidato(self):
        """Integrado en x no abre el sucesor cuyo PM es dueño de y."""
        self.tablero([self.fila("P", lane="pm/x", estado="in progress 2026-11-27"),
                      self.fila("SUC", lane="pm/y", depende="depende: P")])
        self.ticket("P", "scripts/p.py")
        self.ticket("SUC", "scripts/suc.py")
        self.linea("x", "PM-x")
        self.linea("y", "PM-y")
        self.recibo("P", "P--PM-x--001", "x")
        self.assertEqual(self.motivos()["SUC"], "dependencia abierta: P")


if __name__ == "__main__":
    unittest.main()
