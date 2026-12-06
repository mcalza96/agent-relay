"""DEV-DETENIDO-DESPIERTA: a stopped dev declares what it waits for and the PM
gets exactly one [encargo] to resume it when that dependency closes.

Same doubles as `test_aviso_motor_una_vez`: no mailboxes on disk, no processes,
no real sleep; the motor clock and the PID liveness probe are patched.
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import board.launchable as lanzables
import worktree.engine as motor
import core.pid as pid_vivo
import messaging.routing as ruteo
import core.thresholds as umbrales
from worktree import state as nucleo
from integracion import integracion  # RUST-65: the resume decision runs in the binary
from worktree_fixture import lento

PID = "T-1--PM-test--001"
TICKET = "T-1"
DEP = "T-0"
PM = "PM-test"


@integracion
@lento('subprocess: the resume decision runs in relay motor (RUST-65)')
class StoppedDevResumesTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.gestion = str(base / "gestion")
        self.project = base / "proj"
        (self.project / ".agent-relay").mkdir(parents=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text(
            "motor = true\n", encoding="utf-8")
        # Sin `de` a mano: solo el llamador real del motor lo resuelve (M-2371).
        self.entry = {"id": PID, "pm": PM, "ticket": TICKET,
                      "project": str(self.project)}

        # Tablero simulado: T-1 depende de T-0, que arranca abierto.
        self.filas = [
            ["epic-x", TICKET, [f"{TICKET} title", "pm/test", "depende: T-0",
                                "open", PM, "-", "2026-12-01"]],
            ["epic-x", DEP, [f"{DEP} title", "pm/test", "—",
                             "open", PM, "-", "2026-12-01"]],
        ]

        self._status_en_disco()
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(motor, "despertar").start()
        patch.object(motor, "encendido", return_value=True).start()
        patch("worktree.engine_reconcile.aplica", return_value=False).start()
        patch("worktree.engine_integrate.aplica", return_value=False).start()
        patch("worktree.engine_register.aplica", return_value=False).start()
        patch("inbox._filas_status",
              side_effect=lambda *a, **k: [list(f) for f in self.filas]).start()
        patch("archivar._tickets_de_status", side_effect=lambda g: (set(), set())).start()
        self.tope = umbrales.POR_DEFECTO["detenido_min"]
        patch.object(umbrales, "leer", return_value={"detenido_min": self.tope}).start()
        patch.object(pid_vivo, "pid_vivo", return_value=False).start()
        self.enviados = []
        self.secuencia = [0]

        def enviar(root, clase, remitente, texto, **kw):
            self.secuencia[0] += 1
            self.enviados.append((clase, texto, kw))
            return f"M-{self.secuencia[0]}"

        patch.object(ruteo, "enviar", side_effect=enviar).start()
        self.ahora = [2_000_000.0]
        patch.object(motor.time, "time", side_effect=lambda: self.ahora[0]).start()
        self._escribir()

    def _escribir(self, **campos):
        datos = {"id": PID, "project": str(self.entry["project"]), "status": "lanzado",
                 "commit": None, "ticket": TICKET, "pm": PM, "session": "ses_muerta",
                 "created": self.ahora[0] - (self.tope * umbrales.SEG_POR_MIN + 1)}
        datos.update(campos)
        nucleo.receipt(self.root, PID).write_text(json.dumps(datos), encoding="utf-8")

    def _leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text(encoding="utf-8"))

    def _pasada(self):
        return motor.avanzar(self.root)

    def _status_en_disco(self):
        """The same board on disk: RUST-52 reads dependencies from STATUS.md, not the patch."""
        epica = Path(self.gestion) / "epic-x"
        epica.mkdir(parents=True, exist_ok=True)
        cabecera = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")
        filas = "".join("| " + " | ".join(c) + " |\n" for _, _, c in self.filas)
        (epica / "STATUS.md").write_text("# STATUS x\n\n" + cabecera + filas, encoding="utf-8")

    def _cerrar_dependencia(self):
        self.filas[1][2][3] = "closed"
        self._status_en_disco()
        self.entry["de"] = lanzables.dependencias_abiertas(self.gestion, TICKET)

    def test_board_resolves_the_open_dependency(self):
        self.assertEqual(lanzables.dependencias_abiertas(self.gestion, TICKET), [DEP])

    def test_real_caller_wires_dependency_and_resumes_once(self):
        """M-2371: entra por motor.avanzar, sin escribir entry['de'] a mano."""
        self.assertNotIn("de", self.entry)
        self._pasada()
        espera = self._leer()["espera"]
        self.assertEqual(espera["regla"], "resume")
        self.assertEqual(espera["tipo"], "ticket")
        self.assertEqual(espera["de"], DEP)
        self.assertEqual(espera["commit"], None)
        self.assertEqual(self.enviados, [])

        # Cerrar la dependencia en el tablero, sin tocar el entry a mano.
        self.filas[1][2][3] = "closed"
        self._status_en_disco()
        self._pasada()
        self.assertEqual(len(self.enviados), 1)
        clase, texto, kw = self.enviados[0]
        self.assertEqual(clase, "tecnico")
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertIn(PID, texto)
        self.assertIn(DEP, texto)
        self.assertEqual(kw["hecho"], "resume:retomar")
        self.assertEqual(kw["objeto"], PID)
        self.assertEqual(kw["head"], DEP)
        self.assertNotIn("espera", self._leer())
        self._pasada()
        self.assertEqual(len(self.enviados), 1)

    def test_dependencias_abiertas_uses_only_public_ports(self):
        """M-2354: the new function opens no private names from foreign modules."""
        import ast

        arbol = ast.parse(Path(lanzables.__file__).read_text(encoding="utf-8"))
        fn = next(n for n in arbol.body
                  if isinstance(n, ast.FunctionDef) and n.name == "dependencias_abiertas")
        privados = [(n.module, a.name) for n in ast.walk(fn)
                    if isinstance(n, ast.ImportFrom) and n.module in ("inbox", "archivar")
                    for a in n.names if a.name.startswith("_")]
        self.assertEqual(privados, [], "M-2354: no foreign privates here")

    def test_open_dependency_waits_without_notice(self):
        self.entry["de"] = lanzables.dependencias_abiertas(self.gestion, TICKET)
        self._pasada()
        espera = self._leer()["espera"]
        self.assertEqual(espera["regla"], "resume")
        self.assertEqual(espera["tipo"], "ticket")
        self.assertEqual(espera["de"], DEP)
        self.assertEqual(espera["commit"], None)
        self.assertEqual(espera["desde"], self.ahora[0])
        self.assertEqual(self.enviados, [])

    def test_closed_dependency_sends_one_notice_and_removes_wait(self):
        self.entry["de"] = lanzables.dependencias_abiertas(self.gestion, TICKET)
        self._pasada()
        self._cerrar_dependencia()
        self.assertEqual(self.entry["de"], [])
        self._pasada()

        self.assertEqual(len(self.enviados), 1)
        clase, texto, kw = self.enviados[0]
        self.assertEqual(clase, "tecnico")
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertIn(PID, texto)
        self.assertIn(DEP, texto)
        self.assertIn("cerrado", texto)
        self.assertIn("--retry", texto)
        self.assertIn("descartar", texto)
        self.assertEqual(kw["hecho"], "resume:retomar")
        self.assertEqual(kw["objeto"], PID)
        self.assertEqual(kw["head"], DEP)
        self.assertEqual(kw["pm"], PM)
        self.assertNotIn("espera", self._leer())
        self.assertEqual(self._leer()["resume_enviado"], DEP)

        self._pasada()
        self.assertEqual(len(self.enviados), 1)

    def test_without_open_dependency_notifies_once(self):
        self._cerrar_dependencia()
        self._pasada()
        self.assertEqual(self._leer()["espera"]["tipo"], "sin-causa")
        self.assertIsNone(self._leer()["espera"]["de"])
        self.assertEqual(len(self.enviados), 1)
        clase, texto, kw = self.enviados[0]
        self.assertEqual(clase, "tecnico")
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertIn("--retry", texto)
        self.assertIn("descartar", texto)
        self.assertEqual(kw["hecho"], "resume:sin-causa")
        self.assertEqual(kw["objeto"], PID)
        self.assertEqual(kw["head"], TICKET)
        self.assertEqual(kw["pm"], PM)
        self._pasada()
        self.assertEqual(len(self.enviados), 1)

    def test_live_dev_commit_or_too_soon_does_nothing(self):
        with patch.object(pid_vivo, "pid_vivo", return_value=True):
            self._pasada()
        self.assertNotIn("espera", self._leer())
        self.assertEqual(self.enviados, [])

        self._escribir(commit="a" * 40)
        self._pasada()
        self.assertNotIn("espera", self._leer())
        self.assertEqual(self.enviados, [])

        self._escribir(created=self.ahora[0] - self.tope * umbrales.SEG_POR_MIN + 1)
        self._pasada()
        self.assertNotIn("espera", self._leer())
        self.assertEqual(self.enviados, [])

    def test_terminal_receipts_do_nothing(self):
        for status in ("descartado", "delivered"):
            self._escribir(status=status)
            self._pasada()
            self.assertNotIn("espera", self._leer())
        self.assertEqual(self.enviados, [])

    def test_rule_is_registered_after_reconcile(self):
        nombres = [regla.__name__ for regla in motor.reglas()]
        self.assertIn("dw.motor_resume", nombres)
        self.assertGreater(nombres.index("dw.motor_resume"),
                           nombres.index("dw.motor_reconciliar"))


if __name__ == "__main__":
    unittest.main()
