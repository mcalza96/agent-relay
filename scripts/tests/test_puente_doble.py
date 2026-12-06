"""PUENTE-DOBLE-UNITARIOS (M-2918): en unitarios el puente no lanza el binario real.

El doble común de `puente_doble` proyecta sin `subprocess`: encolar y
proyectar_recibo escriben el recibo igual con un `release` presente, ausente o
bogus (el guardia `[protocolo-tests]` falla el test si se lanza un proceso).
Sin binario utilizable falla igual que el puente real (RUST-22 R3).
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(RAIZ))

from integracion import salta_en_rapido  # noqa: E402 -- top-level tests may touch sys.path
import worktree_fixture  # noqa: E402 -- slow-test marker for the real binary
import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from messaging import store as tienda  # noqa: E402
from config_fixture import config_local  # noqa: E402
from core import rust_puente  # noqa: E402


class PuenteDobleTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="puente-doble-")
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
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

    def test_unitario_no_lanza_el_binario_aunque_exista(self):
        # Rojo sin el fix: el puente real intentaría ejecutar esta ruta y
        # fallaría (o el guardia lo rechazaría por ser `release`). Con el
        # doble, encolar y proyectar_recibo escriben el recibo sin procesos.
        falso = Path("/no/existe/relay-falso")
        with mock.patch.object(rust_puente, "_binario", return_value=falso):
            pid = inbox.lanzar(str(self.root), "PM-test", "T-1",
                               str(self.prompt), project=str(self.project))
            tienda.proyectar_recibo(str(self.root), pid, "bloqueado")
        recibo = json.loads(nucleo.receipt(str(self.root), pid).read_text())
        self.assertEqual(recibo["status"], "bloqueado")

    def test_sin_binario_falla_como_el_real(self):
        with mock.patch.object(rust_puente, "_binario", return_value=None):
            with self.assertRaisesRegex(ValueError, "sin binario relay"):
                tienda.proyectar_recibo(str(self.root), "T-1--PM-test--001",
                                        "encolado", ticket="T-1")

    def test_gate_cola_por_el_doble_sin_binario_real(self):
        # RUST-42: las decisiones de cola/evidencia responden en unitarios
        # sin procesos; integración usa el binario real.
        falso = Path("/no/existe/relay-falso")
        with mock.patch.object(rust_puente, "_binario", return_value=falso):
            self.assertTrue(rust_puente.llamar("gate_cola", {
                "op": "drenar.should_relay", "vieja": "a", "actual": "b",
                "ajena": False})["relevar"])
            self.assertEqual(rust_puente.llamar("gate_cola", {
                "op": "evidencia.for_book", "avisos": ["a"], "tope": 20})["avisos"], ["a"])
            self.assertEqual(rust_puente.llamar("gate_cola", {
                "op": "cola.verdict_of", "fila": {}, "inicio_ts": 0.0}), {"none": True})

    def test_inbox_send_y_ack_por_el_doble_sin_binario_real(self):
        # RUST-30 (TESTS-CARGA): con el puente de buzones, cada send/ack de un
        # unitario lanzaría el binario. El doble escribe la fila y la marca
        # leída con la misma forma que el buzón, sin procesos.
        falso = Path("/no/existe/relay-falso")
        root = str(self.root)
        with mock.patch.object(rust_puente, "_binario", return_value=falso):
            uno = rust_puente.llamar("inbox send", {
                "accion": "send", "root": root, "pm": "PM-test", "sender": "claude",
                "texto": "[encargo] hola", "when": "2026-12-04 12:00 -0300",
                "pedido": "", "evento": "x#1"})["id"]
            dos = rust_puente.llamar("inbox send", {
                "accion": "send", "root": root, "pm": "PM-test", "sender": "claude",
                "texto": "[encargo] otra", "when": "2026-12-04 12:01 -0300",
                "pedido": "", "evento": "x#2"})["id"]
            faltan = rust_puente.llamar("inbox ack", {
                "accion": "ack", "root": root, "pm": "PM-test", "ids": [uno, "M-999"],
                "when": "2026-12-04 12:02 -0300", "actor": "claude"})["faltan"]
        self.assertEqual((uno, dos), ("M-1", "M-2"))
        self.assertEqual(faltan, ["M-999"])
        estados = {m.id: m.unread for m in inbox.messages(root, "PM-test")}
        self.assertEqual(estados, {"M-1": False, "M-2": True})

    def test_motor_por_el_doble_sin_binario_real(self):
        # RUST-50 (PUENTE-DOBLE-MOTOR): los puentes del motor
        # (`core.reposo`, `core.consumer`, `launcher.deadline_tick`,
        # `core.turn`, `messaging.reposo_macos`,
        # `core.sweep_primitives`) deciden en `relay motor`. En unitarios
        # el doble proyecta las mismas respuestas puras sin procesos.
        falso = Path("/no/existe/relay-falso")
        with mock.patch.object(rust_puente, "_binario", return_value=falso):
            self.assertEqual(rust_puente.llamar("motor", {
                "op": "reloj.minutos", "desde": 0.0, "hasta": 3600.0,
                "pares": []})["minutos"], 60.0)
            self.assertEqual(rust_puente.llamar("motor", {
                "op": "plazo.renovar", "arriendo": {"pid": 7, "fin": 110.0},
                "yo": 7, "fin": 110.0, "ahora": 105.0,
                "plazo_s": 10.0})["nuevo"], 115.0)
            self.assertEqual(rust_puente.llamar("motor", {
                "op": "argv.relay", "ruta": "/r/relay.py", "modulo": "inbox",
                "args": ["send"]})["argv"],
                ["python3", "/r/relay.py", "inbox", "send"])

    @salta_en_rapido
    @worktree_fixture.lento('spawns the real relay binary to compare with the double')
    def test_cupo_y_contar_iguales_en_doble_y_binario(self):
        # GUARDA-RECURSOS: same input, same answer on both sides of the bridge.
        from tests.puente_doble import proyectar
        binario = rust_puente._binario()
        self.assertTrue(binario and binario.is_file(), "needs a built relay binary")
        base = {"op": "cupo.puede_lanzar", "tope": 12, "conteo": {"a-gestion": 6, "b-gestion": 1},
                "yo": "a-gestion", "demanda": ["b-gestion"], "disco_min_gb": 20.0}
        cargas = [{**base, "disco_libre_gb": d, "memoria_baja": m}
                  for d, m in ((100.0, False), (12.0, False), (100.0, True))]
        cargas.append({"op": "procesos.contar_relay", "comandos": ["python3 /opt/relay/relay.py inbox send",
            "/opt/relay/bin/relay motor tick", "claude --resume"]})
        falso = Path("/no/existe/relay-falso")
        for carga in cargas:
            try:  # an unknown op on a side is a failure of this contract, not a load error
                pares = proyectar("motor", dict(carga), falso), rust_puente.llamar("motor", dict(carga))
            except RuntimeError as falta:
                self.fail(f"{carga['op']}: {falta}")
            self.assertEqual(*pares, f"difiere en {carga['op']}")

    def test_motor_barrido_por_el_doble_sin_binario_real(self):
        falso = Path("/no/existe/relay-falso")
        casos = [(("delivered", True, True), "close"), (("delivered", True, False), "keep"),
                 (("superseded", True, False), "discard"), (("closed", True, True), "remove")]
        with mock.patch.object(rust_puente, "_binario", return_value=falso):
            for (estado, terminal, integrada), accion in casos:
                try:
                    salida = rust_puente.llamar("motor", {
                        "op": "worktree.barrido", "estado": estado,
                        "terminal": terminal, "integrada": integrada})
                except Exception as exc:  # without the fix the double has no such op
                    self.fail(f"worktree.barrido has no unit double: {exc}")
                self.assertEqual(salida["accion"], accion)


if __name__ == "__main__":
    unittest.main()
