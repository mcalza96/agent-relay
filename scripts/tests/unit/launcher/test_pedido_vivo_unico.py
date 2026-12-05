"""Candados PEDIDO-VIVO-UNICO: un pedido está vivo por un solo criterio.

`pr_watch.pedidos_vivos_por_linea` usa solo
`vivo_para(estado_pedido(entry, root), cupo=True)`. La existencia del worktree
(`directory`) NO da vida: se retiene tras el cierre y dejaba pedidos terminales
solapando Files (regresión de la PR 365). El caso de arranque de esa PR sigue
cubierto porque `estado_pedido` ya cuenta la sesión aún no registrada en la
base (`activas`: `fila is None` con título y no procesada).
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 24, 12, 0, tzinfo=TZ)
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class PedidoVivoUnicoTest(unittest.TestCase):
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
        # sesión ocupada y recién lanzado sin fila (sid None con título) cuentan;
        # sesión idle/procesada no. Sin procesos reales (protocolo unitario).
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

    def lanzamiento(self, pid, *, sesion="por-defecto", directory=None,
                    ticket="QQ-VIEJO", linea="x"):
        """Pedido del log sin recibo. `sesion=None` es el recién lanzado."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid if sesion == "por-defecto" else sesion
        entrada = {"id": pid, "pm": "PM-a", "ticket": ticket,
                   "title": f"dev {ticket} [{pid}]",
                   "status": "pending", "linea": linea}
        if sesion is not None:
            entrada["session"] = sesion
        if directory is not None:
            entrada["directory"] = directory
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entrada) + "\n")
        return sesion

    def recibo(self, pid, status):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": pid, "status": status, "linea": "x"}, f)

    def vivos_por_linea(self):
        return pr_watch.pedidos_vivos_por_linea(self.root)

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}

    def escenario(self):
        """Línea `x` abierta con QQ-VIEJO solapando los Files de QQ-NUEVO."""
        self.status_filas([self.fila("QQ-NUEVO"), self.fila("QQ-VIEJO")])
        self.ticket("QQ-NUEVO")
        self.ticket("QQ-VIEJO")

    # --- candado rojo: el worktree ya no da vida ---

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_worktree_sin_proceso_y_sesion_terminada_no_solapa(self):
        self.escenario()
        worktree = os.path.join(self.gestion, "wt-huerfano")
        os.makedirs(worktree)
        # Sin .delivery, con worktree presente, sesión idle y sin proceso:
        # el cupo da terminal y el pedido deja de contar (antes solapaba).
        self.lanzamiento("ped-huerfano", directory=worktree)
        self.assertEqual(self.vivos_por_linea(), {})
        self.assertIsNone(self.motivos()["QQ-NUEVO"])

    # --- candado verde: el caso de arranque de la 365 sigue cubierto ---

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_recien_lanzado_sin_sesion_cuenta_vivo_y_solapa(self):
        self.escenario()
        self.lanzamiento("ped-naciendo", sesion=None)
        self.assertEqual([e["id"] for e in self.vivos_por_linea().get("x", [])],
                         ["ped-naciendo"])
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    # --- el predicado único sigue con lo demás igual ---

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_recibo_con_dev_vivo_sigue_solapando(self):
        self.escenario()
        sesion = self.lanzamiento("ped-vivo")
        self.sesiones_vivas.add(sesion)
        self.assertEqual([e["id"] for e in self.vivos_por_linea().get("x", [])],
                         ["ped-vivo"])
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_recibo_no_final_sigue_bloqueando(self):
        self.escenario()
        self.lanzamiento("ped-entregado")
        self.recibo("ped-entregado", "delivered")
        self.assertEqual(self.motivos()["QQ-NUEVO"],
                         "espera a QQ-VIEJO en la línea x")

    def test_un_solo_criterio_en_el_codigo(self):
        """Regla de vida única: pr_watch no vuelve a mirar `directory`."""
        import ast
        from pathlib import Path
        raiz = Path(__file__).resolve().parents[3]
        fuente = (raiz / "worktree/pr_watch.py").read_text(encoding="utf-8")
        lineas = fuente.splitlines()
        func = next(n for n in ast.walk(ast.parse(fuente))
                    if isinstance(n, ast.FunctionDef)
                    and n.name == "pedidos_vivos_por_linea")
        inicio = func.lineno - 1
        primero = func.body[0]
        if (isinstance(primero, ast.Expr) and isinstance(primero.value, ast.Constant)
                and isinstance(primero.value.value, str)):
            inicio = primero.end_lineno  # el docstring menciona el worktree, no lo consulta
        cuerpo = "\n".join(lineas[inicio:func.end_lineno])
        self.assertNotIn("directory", cuerpo)
        self.assertIn("vivo_para(estado_pedido(entry, root), cupo=True)", cuerpo)
        self.assertTrue(wake_nucleo.vivo_para("desconocido", cupo=True))


if __name__ == "__main__":
    unittest.main()
