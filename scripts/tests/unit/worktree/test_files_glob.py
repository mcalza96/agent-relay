"""FILES-GLOB (M-2907): los comodines de `## Files` cubren el diff y Decisiones no se recorta.

Rojo hoy: un ticket con `crates/relay-*/Cargo.toml` y un diff que renombra un
crate se rechaza porque `_files_vs_decisiones` compara rutas exactas; y una
`## Decisiones fuera del ticket` de más de 600 caracteres se recorta en
`_seccion`, así que el dev no puede nombrar las rutas aunque quiera.
"""
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from worktree import delivery as dw_entrega  # noqa: E402
from worktree import state as dw_estado  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40


class FilesGlobTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        gestion = raiz / "gestion"
        (gestion / "epic-x" / "tickets").mkdir(parents=True)
        (gestion / "epic-x" / "tickets" / "T-GLOB.md").write_text(
            "# T-GLOB\n\n## Files\n\n- `crates/relay-*/Cargo.toml`\n", encoding="utf-8")
        self.gestion = str(gestion)
        self.entry = {"id": "T-GLOB--PM-test--001", "project": str(raiz / "app"),
                      "ticket": "T-GLOB", "base": BASE, "gestion": self.gestion,
                      "directory": str(raiz / "wt")}
        self.propios = []
        parche = mock.patch.object(
            dw_entrega, "git",
            side_effect=lambda project, *args: "\n".join(self.propios))
        parche.start()
        self.addCleanup(parche.stop)

    def test_glob_en_files_cubre_rename_de_crate(self):
        self.propios = ["crates/relay-nuevo/Cargo.toml"]
        try:
            dw_entrega._files_vs_decisiones(self.entry, HEAD, self.gestion)
        except ValueError as exc:
            self.fail(f"el glob de Files no cubrió el rename del crate: {exc}")

    def test_decisiones_largas_no_se_recortan(self):
        rutas = [f"crates/crate-{n:02d}/src/lib.rs" for n in range(34)]
        reporte = Path(self.tmp.name) / "reporte.md"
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
