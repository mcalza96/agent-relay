"""MOTOR-RECIBO-UNICO: el recibo nace al encolar y manda hasta el cierre.

Nueve candados sobre una gestión temporal: sin git, sin harness y sin red. El
motor se dobla para que `transicionar` no despierte nada; lo único real son los
archivos de la cola y del recibo.
"""
from __future__ import annotations

import ast
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(RAIZ))

from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real
import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import state_store as estado; from worktree import state as nucleo; from worktree import transition as transicion  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
SHA = "a" * 40


def _nombre(func) -> str:
    if isinstance(func, ast.Name):
        return func.id
    if isinstance(func, ast.Attribute):
        return func.attr
    return ""


def _escritor_de_recibo(ruta: Path) -> list[str]:
    """Llamadas a `write_request` sobre una ruta de recibo en este módulo."""
    texto = ruta.read_text(encoding="utf-8")
    arbol = ast.parse(texto)
    segmento = lambda n: ast.get_source_segment(texto, n) or ""
    rutas = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Assign) and (
                "receipt(" in segmento(nodo.value) or ".delivery" in segmento(nodo.value)):
            rutas.update(t.id for t in nodo.targets if isinstance(t, ast.Name))
    encontrados = []
    for nodo in ast.walk(arbol):
        if not isinstance(nodo, ast.Call) or _nombre(nodo.func) != "write_request":
            continue
        args = " ".join(segmento(a) for a in nodo.args)
        if "receipt(" in args or ".delivery" in args or any(r in args for r in rutas):
            encontrados.append(str(ruta.relative_to(RAIZ)))
    return encontrados


@integracion
class MotorReciboUnicoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="recibo-unico-")
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        (self.gestion / ".sesiones").mkdir()
        (self.root / "PM-test.md").write_text(inbox.HEADER.format(pm="PM-test"))
        self.project = base / "proj"
        self.project.mkdir()
        config_local(self.project).write_text('gestion = "gestion"\n')
        self.prompt = base / "prompt.md"
        self.prompt.write_text("TO: dev T-1\nhola\n")
        entorno = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)})
        entorno.start()
        self.addCleanup(entorno.stop)
        despertar = mock.patch.object(motor, "despertar")
        despertar.start()
        self.addCleanup(despertar.stop)
        self.addCleanup(mock.patch.stopall)

    def encolar(self, ticket="T-1"):
        return inbox.lanzar(str(self.root), "PM-test", ticket,
                            str(self.prompt), project=str(self.project))

    def path(self, pid):
        return nucleo.receipt(str(self.root), pid)

    def datos(self, pid):
        return json.loads(self.path(pid).read_text())

    def status(self, pid):
        return self.datos(pid)["status"]

    def entrada(self, pid, ticket="T-1", **campos):
        return dict({"id": pid, "ticket": ticket, "status": "launching",
                     "session": "ses-" + pid, "project": str(self.project)}, **campos)

    def test_el_recibo_nace_al_encolar(self):
        pid = self.encolar()
        self.assertTrue((self.root / ".lanzar" / (pid + ".json")).is_file())
        self.assertTrue(self.path(pid).is_file())
        self.assertEqual(self.status(pid), "encolado")

    def test_bloquear_y_desbloquear_pasan_por_la_tabla(self):
        pid = self.encolar()
        transicion.transicionar(str(self.root), pid, "bloqueado")
        self.assertEqual(self.status(pid), "bloqueado")
        transicion.transicionar(str(self.root), pid, "encolado")
        self.assertEqual(self.status(pid), "encolado")

    def test_camino_completo(self):
        pid = self.encolar()
        pasos = (("lanzado", {}), ("en_gate", {}), ("delivered", {"commit": SHA}),
                 ("verified", {"verified": SHA}),
                 ("closed", {"despliegue": {"estado": "ok"}}))
        for nombre, campos in pasos:
            transicion.transicionar(str(self.root), pid, nombre, **campos)
            self.assertEqual(self.status(pid), nombre)
        self.assertEqual(self.datos(pid)["verified"], SHA)
        self.assertEqual(self.datos(pid)["despliegue"], {"estado": "ok"})

    def test_gate_rojo_vuelve_a_lanzado(self):
        pid = self.encolar()
        transicion.transicionar(str(self.root), pid, "lanzado")
        transicion.transicionar(str(self.root), pid, "en_gate")
        pedido = {"id": "G-1", "tipo": "entrega", "request_id": pid, "root": str(self.root),
                  "ticket": "T-1", "quien": "PM-test", "sha": SHA}
        with mock.patch("messaging.routing.enviar", return_value=None):
            import gate.queue as gate_cola
            gate_cola._avisar(str(self.root), pedido, "rojo", SHA)
        self.assertEqual(self.status(pid), "lanzado")

    def test_transicion_fuera_de_tabla_rechaza(self):
        pid = self.encolar()
        with self.assertRaisesRegex(ValueError, "no permitida"):
            transicion.transicionar(str(self.root), pid, "delivered")
        self.assertEqual(self.status(pid), "encolado")

    def test_recibo_temprano_no_es_terminal(self):
        pid = self.encolar()
        transicion.transicionar(str(self.root), pid, "lanzado")
        # La vida de `lanzado` con sesión la decide el puerto: sin doble, el
        # fixture no tiene harness y el pedido se vería `sin_entrega`. El test
        # fija la regla con el doble, igual que el resto de la suite.
        entrada = self.entrada(pid)
        puerto = mock.Mock()
        puerto.activas.return_value = [entrada]
        self.assertEqual(
            wake_nucleo.estado_pedido(entrada, str(self.root), puerto=puerto), "vivo")

    def test_estado_lee_solo_el_recibo(self):
        pid = self.encolar()
        transicion.transicionar(str(self.root), pid, "bloqueado")
        cola = self.root / ".lanzar" / (pid + ".json")
        cola.write_text(json.dumps({"id": pid, "ticket": "T-1", "status": "encolado"}))
        self.assertEqual(estado.estado(str(self.root), self.entrada(pid)), "bloqueado")
        cola.unlink()
        self.assertEqual(estado.estado(str(self.root), self.entrada(pid)), "bloqueado")

    def test_pedido_en_vuelo_sin_recibo_se_materializa(self):
        pid = "T-VUELO--PM-test--002"
        (self.root / ".lanzar" / (pid + ".json")).write_text(
            json.dumps({"id": pid, "ticket": "T-VUELO", "status": "pending"}))
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps({"id": pid, "ticket": "T-VUELO", "session": "ses-" + pid}) + "\n")
        puerto = mock.Mock()
        puerto.activas.return_value = [{"id": pid}]
        with mock.patch.object(wake_nucleo, "estado_pedido", return_value="vivo"):
            self.assertEqual(estado.estado(str(self.root), self.entrada(pid, "T-VUELO"),
                                           puerto=puerto), "lanzado")
        self.assertFalse(self.path(pid).exists())
        transicion.transicionar(str(self.root), pid, None, marca="materializado")
        self.assertEqual(self.status(pid), "lanzado")
        self.assertEqual(self.datos(pid)["marca"], "materializado")

    def test_un_solo_escritor(self):
        escritores = []
        for py in sorted(RAIZ.rglob("*.py")):
            if "tests" in py.parts or "write_request" not in py.read_text(encoding="utf-8"):
                continue
            escritores.extend(_escritor_de_recibo(py))
        self.assertEqual(escritores, [], "\n".join(escritores))
        fuente = (RAIZ / "worktree/transition.py").read_text(encoding="utf-8")
        self.assertIn('rust_puente.llamar("pedido transicionar", cuerpo)', fuente)


if __name__ == "__main__":
    unittest.main()
