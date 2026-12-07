"""Regression lock EJEC-0C: the driver exposes the port contract.

RUST-54 retired the nucleus `stdlib-only` invariant: the nucleus now decides
through the binary (`despertar.*`) and the harness seam lives in
`relay-harness` (see `efecto_despertar_pasa_por_el_harness` in
`crates/relay-engine/tests/despertar.rs`). This keeps the lock on the driver
surface the live bridges still call.
"""
import unittest


class NucleoSinHarnessTest(unittest.TestCase):
    def test_driver_opencode_expone_las_tres_operaciones(self):
        import wakeup.wake_core as nucleo
        import cli.wake as wake
        for op in ("_encontrar_sesion", "_sesion_ocupada", "_entregar_aviso"):
            self.assertTrue(callable(getattr(wake, op, None)), f"driver sin {op}")
        self.assertTrue(callable(nucleo.bucle_despertar))
        # DESPERTAR-CON-MENSAJES: un solo constructor, en inbox; ni TEXT ni AVISO.
        import messaging.mailbox as inbox
        self.assertTrue(callable(inbox.aviso_wake))
        self.assertFalse(hasattr(wake, "TEXT"))
        self.assertFalse(hasattr(nucleo, "AVISO"))


if __name__ == "__main__":
    unittest.main()
