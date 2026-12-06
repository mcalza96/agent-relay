#!/usr/bin/env python3
"""BUZON-ANIDADO-TRAS-MERGE: la raíz del buzón se resuelve una sola vez.

Siete candados sobre una gestión temporal `<G>/inbox`. Tras cada merge reaparecía
`<G>/inbox/inbox` porque la cola guardaba `root='inbox'` relativo y ningún
consumidor validaba que la raíz fuera un buzón.
"""
import ast
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.consumer as consumidor  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import core.config as gestion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import cli.relay as relay  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.G = base / "gestion"
        self.buzon = self.G / "inbox"
        self.buzon.mkdir(parents=True)
        config_local(self.G).write_text('gestion = "."\n', encoding="utf-8")
        (self.buzon / ".consumidores").mkdir()
        (self.buzon / "PM-x.md").write_text("", encoding="utf-8")
        anterior = os.getcwd()
        os.chdir(self.G)
        self.addCleanup(os.chdir, anterior)
        self.raiz = os.path.realpath(str(self.buzon))

    def pedido(self, root):
        """Un pedido viejo en la cola, con el root tal cual llegó del merge."""
        fila = {"id": "G-1", "seq": 1, "project": str(self.G), "sha": "a" * 40,
                "ticket": "T", "tipo": "merge", "estado": "encolado",
                "quien": "PM-x", "root": root, "encolado_ts": 1.0}
        with gate_cola._bloqueo(str(self.G)):
            gate_cola._escribir(str(self.G), [fila])


@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class BuzonAnidadoTest(Base):
    def test_1_en_curso_no_fabrica_buzon_anidado(self):
        anidado = self.buzon / "inbox"
        with contextlib.suppress(ValueError, SystemExit):
            with despertar._en_curso(str(anidado), "PM-x"):
                pass
        with contextlib.suppress(ValueError, SystemExit, OSError):
            despertar._marcar(str(anidado), "PM-x")
        self.assertFalse(anidado.exists(), "se fabricó <buzón>/inbox")

    def test_2_buzon_rechaza_anidado_aunque_exista(self):
        anidado = self.buzon / "inbox"
        anidado.mkdir()
        with self.assertRaises(ValueError):
            gestion.buzon(str(anidado))
        with contextlib.redirect_stderr(io.StringIO()):
            rc = despertar.main([str(anidado), "PM-x"])
        self.assertEqual(rc, 2)
        lanzados = []
        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(consumidor.subprocess, "Popen",
                               side_effect=lambda a, **k: lanzados.append(a)), \
             contextlib.redirect_stderr(io.StringIO()):
            consumidor.asegurar("motor", str(anidado), ["cmd"])
        self.assertEqual(lanzados, [])
        self.assertFalse((anidado / ".consumidores").exists())

    def test_3_encolar_merge_guarda_raiz_absoluta(self):
        # `encolar` no arranca drenador en el unitario (`despertar` es el
        # nombre que usa `encolar`; `_despertar`, el alias vecino).
        with mock.patch.object(gate_cola, "despertar", lambda g: None), \
             mock.patch.object(gate_cola, "_despertar", lambda g: None), \
             mock.patch("worktree.merge_precheck.prechequear", return_value=None):
            salida = aprobaciones.encolar_merge(
                {"id": "X", "gestion": str(self.G), "project": str(self.G),
                 "ticket": "T", "pm": "PM-x"},
                root="inbox", candados_ok=None, head="a" * 40, pr=1)
        fila = next(p for p in gate_cola._leer(str(self.G))
                    if p["id"] == salida["gate_pedido"])
        self.assertEqual(fila["root"], self.raiz)

    def test_4_pedido_viejo_relativo_se_resuelve_contra_la_gestion(self):
        # RUST-41 R6: `drenar` sirve el cupo por `relay gate`; este candado
        # prueba la resolución del root, no la regla (Rust `carril.rs`).
        def _primero(pedidos, conc, carril, clave=None):
            ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                               key=clave or (lambda p: p.get("seq", 0)))
            return ordenados[0] if ordenados else None
        for cwd in (self.G / ".sesiones", self.buzon):
            with self.subTest(cwd=str(cwd)):
                cwd.mkdir(parents=True, exist_ok=True)
                self.pedido("inbox")
                vistos = []
                anterior = os.getcwd()
                os.chdir(cwd)
                try:
                    with mock.patch("sweep.sweep.muestrear", return_value=None), \
                         mock.patch("gate.queue.relevar", return_value=False), \
                         mock.patch.object(gate_cola, "_reintentar", return_value=None), \
                         mock.patch.object(frontera, "cupo_carril", return_value=1), \
                         mock.patch.object(frontera, "reclamo_carril", side_effect=_primero), \
                         mock.patch.object(gate_cola, "_correr_hijo",
                                           return_value=("verde", "ok")), \
                         mock.patch.object(gate_cola, "_avisar",
                                           side_effect=lambda root, *a, **k: vistos.append(root)), \
                         mock.patch.object(consumidor, "correr",
                                           side_effect=lambda n, r, trabajar, **k: trabajar()):
                        gate_cola.drenar([str(self.G)])
                finally:
                    os.chdir(anterior)
                self.assertEqual(vistos, [self.raiz])

    def test_5_merge_simulado_no_deja_rastros_bajo_el_buzon(self):
        self.pedido("inbox")
        hijos = []

        def popen(argv, **kw):
            cwd = kw.get("cwd") or os.getcwd()
            anterior = os.getcwd()
            os.chdir(cwd)
            try:
                if argv[2] == "motor":
                    with contextlib.suppress(SystemExit, ValueError):
                        motor.main(argv[3:])
                elif argv[2] == "despertar":
                    with contextlib.suppress(SystemExit, ValueError):
                        despertar.main(argv[3:])
                hijos.append((argv[2], argv[3:], cwd))
            finally:
                os.chdir(anterior)

        prompt = Path(self.temp.name) / "prompt.md"
        prompt.write_text("TO: dev T\n haz", encoding="utf-8")
        os.chdir(self.buzon)  # cwd del hijo del gate, donde se fabricaba el anidado
        # CORTE-CAPAS-CORE: el dobla sigue al nombre a su casa nueva.
        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(despertar, "despertar", return_value=(0, "woke M-1")), \
             mock.patch.object(inbox.destino_valido, "validar", lambda root, to: None), \
             mock.patch.object(motor.nucleo, "recibos",
                               return_value=[(1, {"id": "R-1", "project": str(self.G),
                                                  "status": "open"}, "")]), \
             mock.patch.object(motor, "encendido", return_value=True), \
             mock.patch.object(consumidor, "invoca_consumidor",
                               side_effect=lambda mod, *args: ["python3", "relay.py", mod, *args]), \
             mock.patch.object(consumidor.subprocess, "Popen", side_effect=popen):
            root = gate_cola._leer(str(self.G))[0]["root"]
            with pm_sessions.locked(root):
                pass
            motor.despertar(root)
            inbox.send(root, "PM-x", "gate-cola", "[encargo] merge T integrado",
                       clase="estado")
        # MERGE-OK-SILENCIOSO: el aviso de merge ok va en `resultado`/`estado`
        # (modo silencioso/consultable), así que ya no suelta el evento `despertar`.
        # El hijo `motor` sigue: lo pide el recibo abierto, no el aviso del gate.
        self.assertEqual(hijos, [("motor", [self.raiz], self.raiz)])
        self.assertFalse((self.buzon / "inbox").exists())
        self.assertEqual([p for p in self.buzon.iterdir()
                          if p.is_dir() and (p / ".consumidores").exists()], [])
        self.assertTrue((self.buzon / ".pm-sessions.lock").exists())
        self.assertFalse((self.buzon / "inbox" / ".pm-sessions.lock").exists())

    def test_6_lanzar_usa_la_primitiva(self):
        prompt = Path(self.temp.name) / "prompt.md"
        prompt.write_text("TO: dev T\n haz", encoding="utf-8")
        with self.assertRaisesRegex(ValueError,
                                    "es el proyecto, no el buzón; ¿quisiste decir .*/inbox"):
            inbox.lanzar(str(self.G), "PM-x", "T", str(prompt))
        arbol = ast.parse(Path(inbox.__file__).read_text(encoding="utf-8"))
        definidas = {n.name for n in ast.walk(arbol)
                     if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
        self.assertNotIn("_is_repo_root", definidas)

    def test_7_pm_sessions_no_abre_lock_fuera_del_buzon(self):
        anidado = self.buzon / "inbox"
        anidado.mkdir()
        with self.assertRaises(ValueError):
            with pm_sessions.locked(str(anidado)):
                pass
        self.assertFalse((anidado / ".pm-sessions.lock").exists())


if __name__ == "__main__":
    unittest.main()
