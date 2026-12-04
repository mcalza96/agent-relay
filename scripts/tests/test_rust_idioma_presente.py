"""RUST-IDIOMA: renamed crate and command artifacts are present (RUST-10-R3)."""
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


class IdiomaInglesPresenteTest(unittest.TestCase):
    def test_english_crates_present(self):
        for name in ("notify", "request", "board", "rules", "engine"):
            manifest = REPO / "crates" / f"relay-{name}" / "Cargo.toml"
            self.assertTrue(manifest.is_file(), f"missing {manifest}")


if __name__ == "__main__":
    unittest.main()
