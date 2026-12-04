"""RUST-25 y RUST-25B: el puente absorbió escritor y lector de recibos.

`relay request transition|show` vía `messaging.store`; sin TABLA. En main falla
el `assert`, no el import.
"""
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[2]

BORRADOS = ("worktree/transition.py", "worktree/state_store.py")


class PuenteRecibosTest(unittest.TestCase):
    def test_escritor_borrado(self):
        for rel in BORRADOS:
            self.assertFalse((SCRIPTS / rel).exists(), f"{rel} sigue vivo")

    def test_proyeccion_vive_en_store(self):
        import messaging.store as puente
        for nombre in ("proyectar_recibo", "escribir_estado",
                       "launch_lock_unico", "abrir_estado",
                       "crear_dir_estado", "mover_estado", "borrar_estado"):
            self.assertTrue(callable(getattr(puente, nombre, None)),
                            f"{nombre} falta en messaging.store")

    def test_store_proyecta_por_el_puente(self):
        fuente = (SCRIPTS / "messaging" / "store.py").read_text(encoding="utf-8")
        self.assertIn('llamar("request transition"', fuente)
        self.assertIn('llamar("request show"', fuente)

    def test_estado_sin_escritor(self):
        import messaging.store as puente
        import worktree.state as estado
        for modulo in (puente, estado):
            for nombre in ("TABLA", "transicionar"):
                self.assertFalse(hasattr(modulo, nombre), f"{nombre} sigue en {modulo.__name__}")

    def test_ningun_test_lee_un_borrado_como_dato(self):
        # G-2756: ningun test vivo puede leer como dato un archivo que este
        # ticket borra (el gate lo rechaza).
        for py in sorted((SCRIPTS / "tests").rglob("*.py")):
            if py.name == "test_rust25_borra_escritor.py":
                continue  # este candado: la lista de borrados, no una lectura
            texto = py.read_text(encoding="utf-8")
            for rel in BORRADOS:
                # Ruta repo-relativa completa (`scripts/...`): una lectura de
                # dato cita la ruta entera; el nombre suelto en docstrings o
                # conjuntos de exentos no cuenta.
                self.assertNotIn("scripts/" + rel, texto,
                                 f"{py.relative_to(SCRIPTS)} lee {rel}")


if __name__ == "__main__":
    unittest.main()
