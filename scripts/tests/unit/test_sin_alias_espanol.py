"""RUST-44: la superficie nativa del CLI es solo inglés, sin alias en español.

Candado de regresión: `ALIAS_TOP`/`ALIAS_REQUEST`/`ALIAS_LOG`/`ALIAS_CONFIG`
se retiraron de `relay-cli` y la tabla `LEGACY_SUBCOMMANDS` de `rust_puente`;
el único llamador productivo (`worktree.transition`) y el doble de tests usan
`request transition`. Si un alias vuelve, estos `assertNotIn`/`assertIn` fallan
con aserción, no con excepción.
"""
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]

LEGADOS = (
    "pedido transicionar",
    "pedido ver",
    "log importar",
    "log verificar",
    "config mostrar",
)
TABLAS = ("ALIAS_TOP", "ALIAS_REQUEST", "ALIAS_LOG", "ALIAS_CONFIG")


class SinAliasEspanolTest(unittest.TestCase):
    def test_cli_sin_tablas_de_alias(self):
        """Las 4 tablas de alias ya no existen en el binario nativo."""
        source = (REPO / "crates/relay-cli/src/main.rs").read_text(encoding="utf-8")
        for tabla in TABLAS:
            with self.subTest(tabla=tabla):
                self.assertNotIn(tabla, source, tabla)

    def test_cli_sin_nombres_en_espanol(self):
        """Ningún literal en español llega al `clap` del binario nativo."""
        source = (REPO / "crates/relay-cli/src/main.rs").read_text(encoding="utf-8")
        for token in ("pedido", "transicionar", "importar", "verificar", "mostrar"):
            with self.subTest(token=token):
                self.assertNotIn(f'"{token}"', source, token)

    def test_puente_sin_tabla_legacy(self):
        """El puente ya no mapea: el subcomando que recibe es el que ejecuta."""
        bridge = (REPO / "scripts/core/rust_puente.py").read_text(encoding="utf-8")
        self.assertNotIn("LEGACY_SUBCOMMANDS", bridge)
        for legacy in LEGADOS:
            with self.subTest(legacy=legacy):
                self.assertNotIn(f'"{legacy}"', bridge, legacy)

    def test_llamador_productivo_en_ingles(self):
        """El único `llamar` productivo usa el nombre inglés."""
        fuente = (REPO / "scripts/worktree/transition.py").read_text(encoding="utf-8")
        self.assertIn('llamar("request transition"', fuente)
        for legacy in LEGADOS:
            with self.subTest(legacy=legacy):
                self.assertNotIn(legacy, fuente, legacy)

    def test_doble_en_ingles(self):
        """El doble común emula el subcomando inglés, no el alias."""
        doble = (REPO / "scripts/tests/puente_doble.py").read_text(encoding="utf-8")
        self.assertIn('"request transition"', doble)
        for legacy in LEGADOS:
            with self.subTest(legacy=legacy):
                self.assertNotIn(legacy, doble, legacy)


if __name__ == "__main__":
    unittest.main()
