"""RUST-25-BORRA-ESCRITOR-PY (R2, actualizado en RUST-25B): el puente absorbio
al escritor y al lector, sin logica vendida.

Candado de regresion: `worktree/transition.py` y `worktree/state_store.py`
con sus tests dedicados ya no existen; la proyeccion vive en
`messaging.store.proyectar_recibo` (puente `relay request transition` via
`rust_puente`) y la lectura en `messaging.store.mostrar_recibo` (puente
`relay request show`), con las primitivas de la cola y sin TABLA.
Todo con asercion sobre el resultado esperado: en main falla el `assert`,
no el import.
"""
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[2]

BORRADOS = ("worktree/transition.py",)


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
        self.assertFalse(hasattr(puente, "TABLA"), "TABLA sigue en store")
        self.assertFalse(hasattr(puente, "transicionar"),
                         "transicionar sigue en store")

    def test_store_proyecta_por_el_puente(self):
        fuente = (SCRIPTS / "messaging" / "store.py").read_text(encoding="utf-8")
        self.assertIn('llamar("request transition"', fuente)

    def test_estado_sin_escritor(self):
        import worktree.state as estado
        self.assertFalse(hasattr(estado, "TABLA"), "TABLA sigue en state")
        self.assertFalse(hasattr(estado, "transicionar"),
                         "transicionar sigue en state")

    def test_lector_sigue_vivo(self):
        # RUST-25B: el [bloqueo] R2 se resolvió con `request show`; el lector
        # vive junto al puente y `state_store.py` queda borrado.
        for rel in ("worktree/state_store.py",):
            self.assertFalse((SCRIPTS / rel).exists(), f"{rel} sigue vivo")
        self.assertIn('llamar("request show"', (SCRIPTS / "messaging" / "store.py").read_text(
            encoding="utf-8"))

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
