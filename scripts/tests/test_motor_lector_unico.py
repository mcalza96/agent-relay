#!/usr/bin/env python3
"""MOTOR-LECTOR-UNICO: una sola derivación del estado; los cinco le preguntan.

Los valores de `ESPERADO` en `test_equivalencia` se capturaron del código en
`main` (511e1cf0d726ffbc04a34cbefbcae8f34f37337c) sobre esta misma gestión de
prueba, antes de migrar los lectores.
"""
from __future__ import annotations

CANDADO_GLOBAL = True  # recorre el árbol de scripts/ en los candados de grep

import ast
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parent
sys.path.insert(0, str(RAIZ))
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

from worktree import state_store as motor  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

NOMBRES = ("ENCOLADO", "BLOQUEADO", "LANZADO", "ENGATE", "ENTREGADO", "INTEGRADO",
           "REGISTRADO", "FIRMADO", "MERGEADO", "CERRADO", "SINENTREGA",
           "DESCARTADO", "SUPERSEDED", "EXCEPCION")
TICKETS = tuple("T-" + n for n in NOMBRES)
IDS = tuple(f"{t}--PM-a--{i:03d}" for i, t in enumerate(TICKETS, 1))
ESTADOS_ESPERADOS = dict(zip(NOMBRES, motor.ESTADOS))

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")

# Valores literales de `main` antes del cambio (equivalencia, no relectura).
ESPERADO = {
    "pedido_abierto": {
        "T-BLOQUEADO": "T-BLOQUEADO--PM-a--002", "T-CERRADO": None,
        "T-DESCARTADO": None, "T-ENCOLADO": "T-ENCOLADO--PM-a--001",
        "T-ENGATE": "T-ENGATE--PM-a--004", "T-ENTREGADO": "T-ENTREGADO--PM-a--005",
        "T-EXCEPCION": "T-EXCEPCION--PM-a--014", "T-FIRMADO": "T-FIRMADO--PM-a--008",
        "T-INTEGRADO": "T-INTEGRADO--PM-a--006", "T-LANZADO": None,
        "T-MERGEADO": "T-MERGEADO--PM-a--009", "T-REGISTRADO": "T-REGISTRADO--PM-a--007",
        "T-SINENTREGA": None, "T-SUPERSEDED": None,
    },
    "estado_pedido": {
        "T-CERRADO": "terminal", "T-DESCARTADO": "terminal", "T-ENGATE": "vivo",
        "T-ENTREGADO": "terminal", "T-EXCEPCION": "terminal", "T-FIRMADO": "terminal",
        "T-INTEGRADO": "terminal", "T-LANZADO": "vivo", "T-MERGEADO": "terminal",
        "T-REGISTRADO": "terminal", "T-SINENTREGA": "terminal", "T-SUPERSEDED": "terminal",
    },
    "pedidos_vivos_por_linea": [("x", ["T-INTEGRADO--PM-a--006"])],
    "estado_derivado": {
        "T-BLOQUEADO": "pending", "T-CERRADO": "closed", "T-DESCARTADO": "pending",
        "T-ENCOLADO": "pending", "T-ENGATE": "in progress", "T-ENTREGADO": "in progress",
        "T-EXCEPCION": "in progress", "T-FIRMADO": "reported",
        "T-INTEGRADO": "in progress", "T-LANZADO": "pending", "T-MERGEADO": "reported",
        "T-REGISTRADO": "reported", "T-SINENTREGA": "pending", "T-SUPERSEDED": "pending",
    },
    "lanzables": {
        "T-BLOQUEADO": "pedido abierto: T-BLOQUEADO--PM-a--002",
        "T-DESCARTADO": None, "T-ENCOLADO": "pedido abierto: T-ENCOLADO--PM-a--001",
        "T-LANZADO": None, "T-SINENTREGA": None, "T-SUPERSEDED": None,
    },
}


class _Puerto:
    """Dev vivos de la gestión de prueba; el motor no necesita harness real."""

    def __init__(self, vivos):
        self.vivos = vivos

    def activas(self, _root, entradas):
        return [e for e in entradas if e.get("session") in self.vivos]


def construir(caso):
    """Gestión con un pedido en cada estado de la máquina."""
    tmp = tempfile.TemporaryDirectory()
    caso.addCleanup(tmp.cleanup)
    gestion = os.path.join(tmp.name, "gestion")
    root = os.path.join(gestion, "inbox")
    qdir = os.path.join(root, ".lanzar")
    os.makedirs(qdir)
    os.makedirs(os.path.join(gestion, ".sesiones"))
    os.makedirs(os.path.join(gestion, "epic-x", "tickets"))
    os.makedirs(os.path.join(root, ".lineas"))
    with open(os.path.join(root, "PM-a.md"), "w", encoding="utf-8") as f:
        f.write(inbox.HEADER.format(pm="PM-a"))
    entorno = mock.patch.dict(os.environ, {"SCRUM_GESTION": gestion})
    entorno.start()
    caso.addCleanup(entorno.stop)
    proyecto = os.path.join(tmp.name, "proj")
    os.makedirs(proyecto)  # sin .git: `en_main` fail-closed

    def log(pid, ticket, **extra):
        entry = {"id": pid, "ticket": ticket, "pm": "PM-a", "session": "ses-" + pid,
                 "status": "launching", "project": proyecto, "linea": extra.pop("linea", None)}
        entry.update(extra)
        with open(os.path.join(qdir, "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        return entry

    def recibo(pid, ticket, datos):
        with open(os.path.join(qdir, pid + ".delivery"), "w", encoding="utf-8") as f:
            json.dump({"id": pid, "ticket": ticket, "project": proyecto, **datos}, f)

    def cola(pid, ticket, sufijo=""):
        with open(os.path.join(qdir, pid + ".json" + sufijo), "w", encoding="utf-8") as f:
            json.dump({"id": pid, "ticket": ticket, "pm": "PM-a", "status": "blocked"}, f)

    def gate(pid, ticket):
        with open(os.path.join(gestion, ".sesiones", "gate-cola.jsonl"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": "G-1", "tipo": "entrega", "request_id": pid,
                                "estado": "encolado", "ticket": ticket}) + "\n")

    cola(IDS[0], TICKETS[0])                                   # encolado
    cola(IDS[1], TICKETS[1], ".blocked")                        # bloqueado
    log(IDS[2], TICKETS[2])                                    # lanzado
    log(IDS[3], TICKETS[3]); gate(IDS[3], TICKETS[3])           # en_gate
    log(IDS[4], TICKETS[4])
    recibo(IDS[4], TICKETS[4], {"status": "delivered"})         # entregado
    log(IDS[5], TICKETS[5], linea="x")
    recibo(IDS[5], TICKETS[5], {"status": "delivered", "linea": "x",
                                "linea_integrada": "a" * 40})   # integrado
    log(IDS[6], TICKETS[6])
    recibo(IDS[6], TICKETS[6], {"status": "delivered", "pr": 7})  # registrado
    log(IDS[7], TICKETS[7])
    recibo(IDS[7], TICKETS[7], {"status": "delivered", "pr": 8})  # firmado
    with open(os.path.join(gestion, ".sesiones", "aprobaciones.jsonl"), "w", encoding="utf-8") as f:
        f.write(json.dumps({"pr": 8, "por": "po", "sha": "b" * 40}) + "\n")
    log(IDS[8], TICKETS[8])
    recibo(IDS[8], TICKETS[8], {"status": "delivered", "pr": 9,
                                "merged_at": "2026-11-28T12:00:00-03:00"})  # mergeado
    log(IDS[9], TICKETS[9])
    recibo(IDS[9], TICKETS[9], {"status": "closed"})            # cerrado
    log(IDS[10], TICKETS[10])                                   # sin_entrega
    log(IDS[11], TICKETS[11])
    recibo(IDS[11], TICKETS[11], {"status": "descartado"})      # descartado
    log(IDS[12], TICKETS[12])
    recibo(IDS[12], TICKETS[12], {"status": "superseded"})      # superseded
    log(IDS[13], TICKETS[13])
    recibo(IDS[13], TICKETS[13], {"status": "delivered", "excepcion": "conflicto"})

    with open(os.path.join(gestion, "epic-x", "STATUS.md"), "w", encoding="utf-8") as f:
        f.write("# STATUS\n\n" + CABECERA + "".join(
            f"| {t} algo | pm/a | - | pending | dev | - | 2026-11-28 |\n" for t in TICKETS))
    for t in TICKETS:
        with open(os.path.join(gestion, "epic-x", "tickets", t + ".md"), "w",
                  encoding="utf-8") as f:
            f.write(f"# {t}\n\n## Files\n\n- `scripts/{t.lower()}.py`\n")

    puerto = _Puerto({"ses-" + IDS[2]})
    return {"gestion": gestion, "root": root, "ids": dict(zip(NOMBRES, IDS)),
            "puerto": puerto, "entradas": inbox.launch_records(root)}


def _cuerpo(ruta, nombre):
    arbol = ast.parse((RAIZ / ruta).read_text(encoding="utf-8"))
    return next((ast.get_source_segment((RAIZ / ruta).read_text(encoding="utf-8"), n) or ""
                 for n in ast.walk(arbol)
                 if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                 and n.name == nombre), None)


class MotorLectorUnicoTest(unittest.TestCase):
    def setUp(self):
        self.g = construir(self)

    def test_estado_cubre_la_maquina(self):
        self.assertEqual(len(motor.ESTADOS), 14)
        for nombre, esperado in ESTADOS_ESPERADOS.items():
            with self.subTest(estado=esperado):
                self.assertEqual(
                    motor.estado(self.g["root"], self.g["ids"][nombre],
                                 puerto=self.g["puerto"]), esperado)

    def test_los_cinco_lectores_preguntan_al_unico(self):
        root, gestion = self.g["root"], self.g["gestion"]
        entrada = next(e for e in self.g["entradas"] if e["ticket"] == "T-LANZADO")
        with mock.patch.object(motor, "estado", return_value="lanzado"):
            self.assertEqual(inbox.pedido_abierto(root, "T-LANZADO"), IDS[2])
            self.assertEqual(wake_nucleo.estado_pedido(entrada, root), "vivo")
            self.assertEqual(status.estado_derivado("T-LANZADO", gestion), "in progress")
            self.assertEqual(sorted(e["id"] for e in
                                    pr_watch.pedidos_vivos_por_linea(root).get("x", ())),
                             [IDS[5]])  # con línea, respuesta según el motor
            # Con pedido vivo la fila deriva `in progress` y sale de lanzables.
            self.assertNotIn("T-LANZADO", dict((f["ticket"], f["motivo"]) for f in
                                               lanzables.lanzables(gestion)))
        with mock.patch.object(motor, "estado", return_value="cerrado"):
            self.assertIsNone(inbox.pedido_abierto(root, "T-LANZADO"))
            self.assertEqual(wake_nucleo.estado_pedido(entrada, root), "terminal")
            self.assertEqual(status.estado_derivado("T-LANZADO", gestion), "pending")
            self.assertEqual(pr_watch.pedidos_vivos_por_linea(root), {})
            self.assertIsNone(dict((f["ticket"], f["motivo"]) for f in
                                   lanzables.lanzables(gestion)).get("T-LANZADO"))

    def test_grep_sin_sufijos_fuera_del_lector(self):
        # `inbox.py` queda exento en su parte de cola (punto 5 del ticket): el
        # writer sigue nombrando los sufijos; el estado ya lo pide al motor.
        lectores = ((script("wake_nucleo"), "estado_pedido"),
                    (script("status"), "estado_derivado"),
                    ("worktree/pr_watch.py", "pedidos_vivos_por_linea"),
                    (script("lanzables"), "_evaluar_con_indice"))
        for ruta, nombre in lectores:
            cuerpo = _cuerpo(ruta, nombre)
            self.assertIsNotNone(cuerpo, f"{ruta}:{nombre}")
            for sufijo in (".blocked", ".discarded", ".claim"):
                self.assertNotIn(sufijo, cuerpo, f"{ruta}:{nombre} lee {sufijo}")
        # Ningún lector nuevo de flujo puede aparecer fuera de la lista de dueños.
        exentos = {"worktree/state_store.py", "worktree/transition.py", "lanzar.py", "messaging/mailbox.py",
                   "wake_nucleo.py", "archivar.py", "worktree/close.py",
                   "observe/observe.py", "observe/panel.py", "observe/pulse.py", "observe/dream.py", "observe/observe_devs.py"}
        for modulo in sorted(RAIZ.glob("*.py")) + sorted((RAIZ / "dw").glob("*.py")):
            rel = str(modulo.relative_to(RAIZ))
            if rel in exentos:
                continue
            texto = modulo.read_text(encoding="utf-8")
            for sufijo in (".blocked", ".discarded", ".claim"):
                self.assertNotIn(sufijo, texto, f"{rel} lee {sufijo}")

    def test_grep_sin_status_de_recibo_fuera_del_lector(self):
        lectores = (("messaging/launch_queue.py", "pedido_abierto"), (script("wake_nucleo"), "estado_pedido"),
                    (script("status"), "estado_derivado"),
                    ("worktree/pr_watch.py", "pedidos_vivos_por_linea"),
                    (script("lanzables"), "_evaluar_con_indice"))
        for ruta, nombre in lectores:
            arbol = ast.parse((RAIZ / ruta).read_text(encoding="utf-8"))
            funcion = next(n for n in ast.walk(arbol)
                           if isinstance(n, ast.FunctionDef) and n.name == nombre)
            for nodo in ast.walk(funcion):
                if not isinstance(nodo, ast.Call) or not isinstance(nodo.func, ast.Attribute):
                    continue
                if nodo.func.attr != "get" or not nodo.args:
                    continue
                self.assertNotIn(getattr(nodo.args[0], "value", None), ("status",),
                                 f"{ruta}:{nombre} lee el status del recibo")

    def test_equivalencia(self):
        self.maxDiff = None
        root, gestion = self.g["root"], self.g["gestion"]

        class _SinActivas:
            def activas(self, _root, _entradas):
                return []

        # Sin harness observable, igual que en la captura de `main`: la vida
        # del pedido lanzado no depende de qué adapter esté en el sys.path.
        with mock.patch("launcher.launch._puerto", return_value=_SinActivas(), create=True):
            actual = {
                "pedido_abierto": {t: inbox.pedido_abierto(root, t) for t in TICKETS},
                "estado_pedido": {
                    t: wake_nucleo.estado_pedido(e, root, puerto=self.g["puerto"])
                    for t in TICKETS for e in self.g["entradas"] if e.get("ticket") == t},
                "pedidos_vivos_por_linea": sorted(
                    (k, sorted(e["id"] for e in v))
                    for k, v in pr_watch.pedidos_vivos_por_linea(root).items()),
                "estado_derivado": {t: status.estado_derivado(t, gestion) for t in TICKETS},
                "lanzables": {f["ticket"]: f["motivo"] for f in lanzables.lanzables(gestion)},
            }
            self.assertEqual(actual, ESPERADO)


if __name__ == "__main__":
    unittest.main()
