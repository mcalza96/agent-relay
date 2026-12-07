"""MOTOR-RECIBO-AISLADO: integrar una línea sin worktree falla con un mensaje claro.

Con dobles: `nucleo._entry` parchado y ningún git real. El aislamiento por recibo
de la pasada del motor vive en Rust (RUST-65): `relay-engine/src/avanzar.rs::pasar`
y `motor_reglas.rs::integrar_no_toca_linea_cerrada_ni_ticket_terminal`.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import messaging.mailbox as inbox  # noqa: E402
from worktree import lines as lineas; from worktree import state as nucleo  # noqa: E402

A = "A-1--PM-test--001"
SHA = "a" * 40


class MotorReciboAisladoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()
        self.gestion = str(base / "gestion")
        self.project = base / "proj"
        self.project.mkdir()
        self.muerto = base / "linea-muerta"  # nunca se crea
        self.entries = {}
        self.addCleanup(patch.stopall)
        entrada = lambda root, rid: dict(self.entries[rid])
        patch.object(nucleo, "_entry", side_effect=entrada).start()
        patch.object(lineas, "_entry", side_effect=entrada).start()

    def entry(self, pid, **campos):
        base = {"id": pid, "pm": "PO", "ticket": "T-" + pid[0],
                "project": str(self.project), "gestion": self.gestion,
                "branch": "dev/" + pid, "base": "b" * 40,
                "session": "ses-" + pid, "directory": str(self.project / ("wt-" + pid))}
        return dict(base, **campos)

    def linea(self, nombre, directory, status=None):
        data = {"id": "linea-" + nombre, "linea": nombre, "pm": "PO",
                "project": str(self.project), "branch": "pm/" + nombre,
                "base": "b" * 40, "gestion": self.gestion, "directory": str(directory)}
        if status:
            data["status"] = status
        (Path(self.root) / ".lineas" / (nombre + ".json")).write_text(json.dumps(data))

    def test_5_integrar_sin_destino_mensaje_claro(self):
        self.entries[A] = self.entry(A, linea="MUERTA")
        self.linea("MUERTA", self.muerto, status="closed")
        datos = dict(self.entries[A], status="delivered", commit=SHA)
        inbox.write_request(str(nucleo.receipt(self.root, A)), datos)
        patch.object(lineas, "git",
                     side_effect=ValueError("git rev-parse HEAD: fatal: cannot change to "
                                            f"'{self.muerto}'")).start()
        patch.object(lineas, "_commit", return_value=SHA).start()
        with self.assertRaises(ValueError) as salida:
            lineas.integrate(self.root, A, "")
        self.assertIn("ya no tiene worktree", str(salida.exception))
        self.assertNotIn("fatal: cannot change to", str(salida.exception))


if __name__ == "__main__":
    unittest.main()
