"""ANCLA-CON-PENDIENTES (D-26b): el ancla entrega pendientes sin pagarlos dos veces.

Candados: (1) `relay ancla` imprime ancla + bloque; (2) la huella del despertar
se calcula solo sobre el ancla estática, así que cambiar una fila de STATUS no
reenvía el ancla; (3) el bloque nunca pasa de 2 KB y termina en «… y N más:
`relay pendientes`»; (4) se calcula solo cuando el ancla se entrega, con tope de
tiempo pendiente del dueño y fallback «[pendientes] no calculado».
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import threading
import time
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.pending as pendientes  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import cli.relay as relay  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

PROJECT = """# Objetivo del proyecto
**Level:** project
**State:** active

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-1 | objective | project | objetivo-del-proyecto | 2026-11-26 | in force |
"""
LINEA = """# Mandato de mando
**Level:** line
**State:** active
**PM:** PM-mando

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-2 | objective | line | ancla-de-la-linea-mando | 2026-11-26 | in force |
"""
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


class Doble:
    """Puerto en memoria: captura lo que el despertar entrega."""

    def __init__(self, sid="sid-1"):
        self.sid = sid
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True


class AnclaConPendientesTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = temporal.name
        self.gestion = os.path.join(self.base, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        foco = os.path.join(self.gestion, "focus")
        os.makedirs(os.path.join(foco, "lines"))
        self.proyecto = foco
        with open(str(config_local(self.base)), "w", encoding="utf-8") as f:
            f.write('gestion = "g"\n')
        with open(os.path.join(foco, "PROJECT.md"), "w", encoding="utf-8") as f:
            f.write(PROJECT)
        with open(os.path.join(foco, "lines", "mando.md"), "w", encoding="utf-8") as f:
            f.write(LINEA)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-mando": {"harness": "doble", "id": "sid-1"}}, f)
        self.doble = Doble()
        self.previo = {k: os.environ.get(k) for k in ("AGENT_RELAY_BUZON", "PM_LINE")}
        self.addCleanup(self._restaura_entorno)

    def _restaura_entorno(self):
        for clave, valor in self.previo.items():
            if valor is None:
                os.environ.pop(clave, None)
            else:
                os.environ[clave] = valor

    def filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def lee(self, ruta):
        with open(ruta, "rb") as f:
            return f.read()

    def fila(self, ticket, state="pending"):
        return f"| {ticket} algo | pm/mando | - | {state} | - | - | 2026-11-26 10:00:00 |\n"

    def ticket(self, ticket, archivos=("scripts/q.py",)):
        cuerpo = "# " + ticket + "\n\n## Files\n\n" + "".join(
            f"- `{a}`\n" for a in archivos)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def ancla_cli(self):
        captura = io.StringIO()
        with contextlib.redirect_stdout(captura):
            rc = relay.main(["ancla", self.proyecto])
        self.assertEqual(rc, 0)
        return captura.getvalue()

    def despierta(self):
        inbox.send(self.root, "PM-mando", "PO", "[encargo] M-1 haz X")
        rc, _ = despertar.despertar(
            self.root, "PM-mando", crear=lambda h, r: self.doble)
        self.assertEqual(rc, 0)
        return self.doble.enviados[-1][1]

    def huella_estatica(self, buzon="PM-mando", linea="mando"):
        os.environ["AGENT_RELAY_BUZON"] = buzon
        os.environ["PM_LINE"] = linea
        try:
            return despertar._huella_ancla(despertar._texto_ancla(self.proyecto))
        finally:
            self._restaura_entorno()

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_relay_ancla_imprime_ancla_y_bloque_sin_escribir(self):
        self.filas([self.fila("QQ-1")])
        self.ticket("QQ-1")
        archivo_estado = os.path.join(self.root, inbox.ESTADO_CHECK)
        with open(archivo_estado, "w", encoding="utf-8") as f:
            f.write("{}")
        antes = self.lee(archivo_estado)
        salida = self.ancla_cli()
        self.assertIn("objetivo-del-proyecto", salida)
        self.assertIn("[pendientes]", salida)
        self.assertIn("lanzable: QQ-1", salida)
        self.assertEqual(self.lee(archivo_estado), antes)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_huella_es_del_ancla_estatica_no_del_bloque(self):
        self.filas([self.fila("QQ-1")])
        self.ticket("QQ-1")
        os.environ["AGENT_RELAY_BUZON"] = "PM-mando"
        os.environ["PM_LINE"] = "mando"
        try:
            primero = relay.ancla_con_pendientes(self.proyecto)
            estatica_antes = despertar._texto_ancla(self.proyecto)
            self.filas([self.fila("QQ-1", "closed")])
            segundo = relay.ancla_con_pendientes(self.proyecto)
            estatica_despues = despertar._texto_ancla(self.proyecto)
        finally:
            self._restaura_entorno()
        self.assertNotIn("[pendientes]", estatica_antes)
        self.assertEqual(despertar._huella_ancla(estatica_antes),
                         despertar._huella_ancla(estatica_despues))
        self.assertNotEqual(despertar._huella_ancla(primero),
                            despertar._huella_ancla(segundo))

    @integracion  # RUST-70: llega al binario `relay status` (D-329)
    @worktree_fixture.lento("binario `relay status` real (RUST-70)")
    def test_cambiar_una_fila_no_reenvia_el_ancla(self):
        self.filas([self.fila("QQ-1")])
        self.ticket("QQ-1")
        primero = self.despierta()
        self.assertIn("objetivo-del-proyecto", primero)
        self.assertIn("[pendientes]", primero)
        self.assertEqual(self.huella_estatica(),
                         despertar._anclas_entregadas(self.root)["PM-mando"]["sid-1"]["huella"])
        self.assertNotEqual(
            despertar._huella_ancla(primero), self.huella_estatica())
        self.filas([self.fila("QQ-1", "closed")])
        segundo = self.despierta()
        self.assertNotIn("objetivo-del-proyecto", segundo)
        self.assertNotIn("[pendientes]", segundo)

    @integracion  # RUST-70: llega al binario `relay status` (D-329)
    @worktree_fixture.lento("binario `relay status` real (RUST-70)")
    def test_pendientes_solo_se_calculan_cuando_se_entrega_el_ancla(self):
        self.filas([self.fila("QQ-1")])
        self.ticket("QQ-1")
        real = pendientes.pendientes
        with mock.patch("board.pending.pendientes", wraps=real) as espia:
            self.despierta()
            self.assertEqual(espia.call_count, 1)
            self.despierta()
            self.assertEqual(espia.call_count, 1)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_bloque_nunca_pasa_de_2kb_y_dice_cuantas_lineas_faltan(self):
        filas = [self.fila(f"QQ-{n}") for n in range(1, 26)]
        self.filas(filas)
        for n in range(1, 26):
            self.ticket(f"QQ-{n}")
        ancla = relay.ancla_texto(self.proyecto)
        salida = relay.ancla_con_pendientes(self.proyecto)
        self.assertTrue(salida.startswith(ancla))
        bloque = salida[len(ancla):].lstrip("\n")
        self.assertLessEqual(len(bloque.encode("utf-8")), pendientes.TOPE_BLOQUE_BYTES)
        self.assertIn("… y ", bloque)
        self.assertTrue(bloque.rstrip().endswith("`relay pendientes`"))

    def test_tope_de_tiempo_lo_fija_el_dueno_y_no_bloquea(self):
        self.assertIsNone(umbrales.pendientes_tope_s, "el valor lo fija el dueño")
        liberar = threading.Event()

        def lento(root, buzon=None, today=None):
            liberar.wait(5)
            return "llegó tarde"

        with mock.patch("board.pending.pendientes", lento):
            try:
                t0 = time.monotonic()
                bloque = pendientes.bloque(self.root, "PO", tope=0.01)
                transcurrido = time.monotonic() - t0
            finally:
                liberar.set()
        self.assertLess(transcurrido, 1.0)
        self.assertEqual(bloque, pendientes.NO_CALCULADO)


if __name__ == "__main__":
    unittest.main()
