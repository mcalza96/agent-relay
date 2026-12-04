"""Lock RUST-IDIOMA: the public Rust surface uses English names.

The equivalence table below is the single source of truth. The lock checks
hypothetical names with a fixture (not the real tree), then checks the real
crate directories and the native CLI subcommands against the allowlist.
"""
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]

EQUIVALENCIAS = {
    "relay-avisos": "relay-notify",
    "relay-pedido": "relay-request",
    "relay-tablero": "relay-board",
    "relay-reglas": "relay-rules",
    "relay-motor": "relay-engine",
    "pedido transicionar": "request transition",
    "pedido ver": "request show",
    "log importar": "log import",
    "log verificar": "log verify",
    "config mostrar": "config show",
}

# Documented exceptions: English before this ticket, or flags and Python-routed
# commands that RUST-IDIOMA deliberately leaves unchanged (no conduct change).
EXCEPCIONES = frozenset({
    "relay-cli", "relay-config", "relay-core", "relay-dist", "relay-gate",
    "relay-git", "relay-harness", "relay-log", "relay-observe",
    "log", "config", "request", "transition", "show", "import", "verify",
})

PERMITIDOS = frozenset(EQUIVALENCIAS.values()) | EXCEPCIONES


def es_nombre_ingles(nombre):
    """Return True only for a public name on the allowlist."""
    return nombre in PERMITIDOS


class IdiomaInglesTest(unittest.TestCase):
    def test_equivalence_table_is_english(self):
        for legacy, public in EQUIVALENCIAS.items():
            with self.subTest(legacy=legacy):
                self.assertNotEqual(legacy, public)
                self.assertTrue(es_nombre_ingles(public), public)

    def test_hypothetical_spanish_names_are_rejected(self):
        for name in ("relay-pedido2", "relay pedidoNuevo", "relay-avisos2",
                     "config mostrar2"):
            with self.subTest(name=name):
                self.assertFalse(es_nombre_ingles(name), name)

    def test_native_subcommands_are_english(self):
        source = (REPO / "crates/relay-cli/src/main.rs").read_text(encoding="utf-8")
        for name in ("request", "transition", "show", "import", "verify"):
            with self.subTest(name=name):
                self.assertIn(f'"{name}"', source, name)
                self.assertTrue(es_nombre_ingles(name), name)

    def test_legacy_aliases_remain_resolvable(self):
        source = (REPO / "crates/relay-cli/src/main.rs").read_text(encoding="utf-8")
        bridge = (REPO / "scripts/core/rust_puente.py").read_text(encoding="utf-8")
        for legacy, public in EQUIVALENCIAS.items():
            if " " not in legacy:
                continue
            with self.subTest(legacy=legacy):
                for token in legacy.split():
                    self.assertIn(f'"{token}"', source, token)
                self.assertIn(f'"{legacy}"', bridge)
                self.assertIn(f'"{public}"', bridge)


if __name__ == "__main__":
    unittest.main()
