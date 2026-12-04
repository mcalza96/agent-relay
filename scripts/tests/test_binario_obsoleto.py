"""BINARIO-OBSOLETO (M-2915): el puente no usa un binario más viejo que sus fuentes.

Un binario con mtime anterior a un `crates/*.rs` tocado no se ejecuta tal
cual: se recompila o se rechaza como viejo. La vía fresca no cambia.
"""
from __future__ import annotations

import os
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

RAIZ = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(RAIZ))

from core import rust_puente  # noqa: E402


class BinarioObsoletoTest(unittest.TestCase):
    def test_binario_anterior_a_crates_no_se_usa_y_fresco_sigue(self):
        # Rojo sin el fix: el binario viejo se ejecutaba tal cual.
        repo = Path(rust_puente.__file__).resolve().parent.parent.parent
        sellos = [f.stat().st_mtime_ns for f in (repo / "crates").rglob("*.rs")]
        self.assertTrue(sellos, "sin fuentes crates/*.rs no hay frescura que cuidar")
        with tempfile.TemporaryDirectory(prefix="binario-obsoleto-") as temporal:
            viejo = Path(temporal) / "relay"
            viejo.write_bytes(b"viejo")
            os.utime(viejo, ns=(0, 0))  # anterior a cualquier fuente real
            self.assertLess(viejo.stat().st_mtime_ns, min(sellos))
            with mock.patch.object(rust_puente, "_binario", return_value=viejo), \
                 mock.patch.object(rust_puente, "_ejecutar",
                                   return_value=SimpleNamespace(stdout="{}",
                                                                stderr="")) as ejecutar:
                with self.assertRaisesRegex(RuntimeError, "obsoleto"):
                    rust_puente.llamar("cualquiera", {})
                ejecutar.assert_not_called()
            fresco = Path(temporal) / "relay-fresco"
            fresco.write_bytes(b"nuevo")
            os.utime(fresco, ns=(max(sellos) + 10**9, max(sellos) + 10**9))
            self.assertGreater(fresco.stat().st_mtime_ns, max(sellos))
            with mock.patch.object(rust_puente, "_binario", return_value=fresco), \
                 mock.patch.object(rust_puente, "_ejecutar",
                                   return_value=SimpleNamespace(stdout='{"ok": true}',
                                                                stderr="")) as ejecutar:
                self.assertEqual(rust_puente.llamar("cualquiera", {}), {"ok": True})
                ejecutar.assert_called_once()


if __name__ == "__main__":
    unittest.main()
