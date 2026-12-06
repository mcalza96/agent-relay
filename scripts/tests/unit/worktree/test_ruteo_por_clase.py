"""RUTEO-POR-CLASE: los diez candados del ticket, sobre la tabla única.

Las filas se leen del buzón real; los candados estructurales usan AST, no texto.
"""
import ast
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.abspath(os.path.join(HERE, "../../.."))
ROOT = os.path.dirname(SCRIPTS)
CANDADO_GLOBAL = True  # recorre scripts/ con AST; lo exige test_gate_globales

import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from integracion import integracion  # noqa: E402 -- RUST-61: ui decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: ui decide en el binario real


class RuteoBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.proyecto = Path(self.tmp.name)
        (self.proyecto / ".agent-relay").mkdir()
        self.root = str(self.proyecto / "inbox")
        os.makedirs(self.root)
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)

    def config(self, po="PO", tecnica="claude", sin_ui=None, con_ui=None):
        lineas = []
        if sin_ui is not None:
            lineas.append(f"merge_autoriza_sin_ui = {json.dumps(sin_ui)}")
        if con_ui is not None:
            lineas.append(f"merge_autoriza = {json.dumps(con_ui)}")
        lineas += ["[roles.po]", f'buzon = "{po}"',
                   "[roles.tecnica]", f'buzon = "{tecnica}"', ""]
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            "\n".join(lineas), encoding="utf-8")

    def recibo(self, pr=7, pid="T-1", pm="PM-x", preview="__ausente__"):
        datos = {"id": pid, "project": str(self.proyecto), "pr": pr, "pm": pm,
                 "status": "delivered", "ticket": "T", "commit": "c" * 40,
                 "pr_head": "a" * 40, "rojo": {"head": "a" * 40}}
        if preview != "__ausente__":
            datos["preview"] = preview
        ruta = dw_nucleo.receipt(self.root, pid)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(datos), encoding="utf-8")
        return datos

    def filas(self, buzon):
        return inbox.messages(self.root, buzon)


@integracion  # RUST-61: ui de la PR decide en el binario real
@lento("ui de la PR en el binario relay")
class Candados(RuteoBase):
    # 1
    def test_01_sistema_sin_clase_falla_y_no_escribe(self):
        self.config()
        with self.assertRaises(ValueError):
            inbox.send(self.root, "PO", "check", "[aviso] hola")
        self.assertEqual(self.filas("PO"), [])

    # 2
    def test_02_clase_fuera_de_la_tabla_falla_y_no_escribe(self):
        self.config()
        with self.assertRaises(ValueError):
            inbox.send(self.root, "PO", "check", "[aviso] hola", clase="inventada")
        with self.assertRaises(ValueError):
            ruteo.enviar(self.root, "inventada", "check", "[aviso] hola")
        self.assertEqual(self.filas("PO"), [])

    # 3
    def test_03_ningun_emisoor_llama_a_inbox_send(self):
        prohibidas = {}
        for base, dirs, files in os.walk(SCRIPTS):
            dirs[:] = [d for d in dirs if d != "tests" and not d.startswith(".")]
            for nombre in sorted(files):
                if not nombre.endswith(".py"):
                    continue
                if os.path.relpath(os.path.join(base, nombre), SCRIPTS) in ("messaging/routing.py", "messaging/mailbox.py"):
                    continue
                ruta = os.path.join(base, nombre)
                arbol = ast.parse(Path(ruta).read_text(encoding="utf-8"))
                for nodo in ast.walk(arbol):
                    if not isinstance(nodo, ast.Call):
                        continue
                    func = nodo.func
                    if not (isinstance(func, ast.Attribute) and func.attr == "send"
                            and isinstance(func.value, ast.Name) and func.value.id == "inbox"):
                        continue
                    remitente = (nodo.args[2].value if len(nodo.args) >= 3
                                 and isinstance(nodo.args[2], ast.Constant) else None)
                    if remitente in inbox.SISTEMA:
                        prohibidas.setdefault(os.path.relpath(ruta, SCRIPTS), []).append(nodo.lineno)
        self.assertEqual(prohibidas, {}, f"emisores de sistema fuera de ruteo: {prohibidas}")

    # 4
    def test_04_ruteo_no_toca_adapters_ni_nombra_proveedores(self):
        for base, dirs, files in os.walk(os.path.join(ROOT, "adapters")):
            dirs[:] = [d for d in dirs if not d.startswith(".")]
            for nombre in files:
                if not nombre.endswith((".py", ".js")):
                    continue
                ruta = os.path.join(base, nombre)
                self.assertNotIn("ruteo", Path(ruta).read_text(encoding="utf-8"), ruta)
        fuente = Path(os.path.join(SCRIPTS, "messaging/routing.py")).read_text(encoding="utf-8")
        for prohibida in ("harness", "forja"):
            self.assertNotIn(prohibida, fuente)

    # 5
    def test_05_merge_rojo_al_pm_y_no_al_po(self):
        self.config()
        pedido = self.recibo()
        with mock.patch.object(gate_cola, "linea_estado",
                               return_value="gate rojo T-1"):
            aprobaciones.alarma_merge_rojo(
                self.root, pedido, "rojo", "gate rojo")
        pm = self.filas("PM-x")
        self.assertEqual(len(pm), 1)
        self.assertIn("{clase:tecnico}", pm[0].text)
        self.assertEqual(self.filas("PO"), [])

    # 6
    def test_06_merge_por_frontera_tambien_pide_autorizacion(self):
        self.config()
        pedido = self.recibo()
        with mock.patch.object(gate_cola, "linea_estado",
                               return_value="gate rojo T-1"):
            aprobaciones.alarma_merge_rojo(
                self.root, pedido, "rojo", "violación de frontera")
        self.assertEqual(len(self.filas("PM-x")), 1)
        tec = self.filas("claude")
        self.assertEqual(len(tec), 1)
        self.assertIn("{clase:autorizacion}", tec[0].text)
        self.assertEqual(self.filas("PO"), [])

    # 7
    def test_07_lanzamiento_automatico_solo_al_pm(self):
        self.config()
        ruteo.enviar(self.root, "resultado", "lanzador",
                     "[aviso] T-1 lanzamiento automático para PM-x: lanzable",
                     pm="PM-x", ticket="T-1")
        self.assertEqual(len(self.filas("PM-x")), 1)
        self.assertEqual(self.filas("PO"), [])
        fuente = script("lanzar").read_text(encoding="utf-8")
        self.assertIn('ruteo.enviar(root, "resultado", "lanzador", aviso, pm=pm, ticket=ticket)',
                      fuente)

    # 8
    def test_08_tecnico_sin_pm_va_al_asistente_con_etiqueta(self):
        self.config()
        ruteo.enviar(self.root, "tecnico", "check", "[bloqueo] sin PM resoluble")
        # TECNICA-BUZON-PROPIO candado 1: sin clave, el asistente es el PO
        # declarado, no el técnico.
        asis = self.filas("PO")
        self.assertEqual(len(asis), 1)
        self.assertTrue(asis[0].text.startswith("[al-dueño]"), asis[0].text)
        self.assertIn("{clase:tecnico}", asis[0].text)

    # 9
    def test_09_firma_sin_ui_solo_a_tecnica(self):
        self.config(sin_ui=["tecnica"])
        self.recibo(preview=None)
        ruteo.enviar(self.root, "firma", "registrar-pr", "[encargo] PR 7",
                     pr=7, ticket="T-1")
        self.assertEqual(len(self.filas("claude")), 1)
        self.assertEqual(self.filas("PO"), [])

    # 10
    def test_10_dos_roles_en_un_buzon_escriben_una_fila(self):
        self.config(po="mismo", tecnica="mismo", con_ui=["po", "tecnica"])
        self.recibo()
        ruteo.enviar(self.root, "firma", "registrar-pr", "[encargo] PR 7",
                     pr=7, ticket="T-1")
        self.assertEqual(len(self.filas("mismo")), 1)


if __name__ == "__main__":
    unittest.main()
