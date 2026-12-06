"""FILES-GLOB (M-2907): `## Decisiones fuera del ticket` de más de 600 caracteres no se recorta.

El glob de `## Files` sobre el diff es del binario desde RUST-60:
crates/relay-engine/tests/delivery_check.rs::a_glob_in_files_covers_a_crate_rename.
"""
import tempfile
import unittest
from pathlib import Path

from worktree import state as dw_estado  # noqa: E402


class FilesGlobTest(unittest.TestCase):
    def test_decisiones_largas_no_se_recortan(self):
        rutas = [f"crates/crate-{n:02d}/src/lib.rs" for n in range(34)]
        with tempfile.TemporaryDirectory() as tmp:
            reporte = Path(tmp) / "reporte.md"
            reporte.write_text(
                "# R\n\n## Decisiones fuera del ticket\n\n"
                + "\n".join(f"- `{r}`: rename" for r in rutas) + "\n",
                encoding="utf-8")
            texto = dw_estado._seccion(reporte, dw_estado.DECISIONES)
        self.assertIsNotNone(texto)
        self.assertGreater(len(texto), 600)
        for r in rutas:
            self.assertIn(r, texto)


if __name__ == "__main__":
    unittest.main()
