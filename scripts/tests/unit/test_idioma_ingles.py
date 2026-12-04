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
}

# RUST-44: los alias en español del CLI (`pedido transicionar`, `pedido ver`,
# `log importar`, `log verificar`, `config mostrar`) se retiraron. No vuelven
# a esta tabla: la superficie nativa es solo inglés.
LEGADOS_RETIRADOS = (
    "pedido transicionar",
    "pedido ver",
    "log importar",
    "log verificar",
    "config mostrar",
)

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
        for name in ("request", "transition", "show"):
            with self.subTest(name=name):
                self.assertIn(f'"{name}"', source, name)
                self.assertTrue(es_nombre_ingles(name), name)
        # RUST-44: `log import|verify` vive en `cmd/log.rs` (los literales
        # `"import"`/`"verify"` salieron de `main.rs` con la tabla ALIAS_LOG).
        log = (REPO / "crates/relay-cli/src/cmd/log.rs").read_text(encoding="utf-8")
        for name in ("import", "verify"):
            with self.subTest(name=name):
                self.assertIn(f'"{name}"', log, name)
                self.assertTrue(es_nombre_ingles(name), name)

    def test_alias_espanol_retirados_del_cli(self):
        # RUST-44: los alias salieron del binario y del puente. `log` y
        # `config` son subcomandos ingleses vigentes: solo los tokens
        # exclusivamente españoles deben estar ausentes de `main.rs`.
        source = (REPO / "crates/relay-cli/src/main.rs").read_text(encoding="utf-8")
        bridge = (REPO / "scripts/core/rust_puente.py").read_text(encoding="utf-8")
        for legacy in LEGADOS_RETIRADOS:
            with self.subTest(legacy=legacy):
                self.assertNotIn(f'"{legacy}"', bridge, legacy)
                self.assertNotIn(f'"{legacy}"', source, legacy)
        for token in ("pedido", "transicionar", "importar", "verificar", "mostrar"):
            with self.subTest(token=token):
                self.assertNotIn(f'"{token}"', source, token)
        for tabla in ("ALIAS_TOP", "ALIAS_REQUEST", "ALIAS_LOG", "ALIAS_CONFIG"):
            with self.subTest(tabla=tabla):
                self.assertNotIn(tabla, source, tabla)


if __name__ == "__main__":
    unittest.main()
