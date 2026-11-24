"""Candados LINEA-FILES-PUERTO: el chequeo del puerto evalúa cada ticket por su aporte.

En una PR de línea el diff `base...head` es de toda la línea, pero la
exigencia `adapters/*/harness.py` solo alcanza al ticket cuyo aporte toca
`scripts/harness.py` (M-1287: ANCLA-UNA-VEZ lo toca y lo declara; COSTO-* no
lo tocan y no deben declararlo).

- Rojo sin el fix: una línea con un tocador que declara + otro que no lo
  toca se rechaza con el código viejo (un solo entry); con el fix se registra.
- Una línea donde el tocador no lo declara se sigue rechazando.

Dobles: `dw_registro.git` (diff de línea con `...` y aportes por commit),
`dw_registro._entry` y `dw_registro._line_requests`; los tickets existen en
un directorio temporal con la forma que esperan `_ruta_ticket` y
`_archivos_ticket`.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dw import registro as dw_registro  # noqa: E402

MAIN = "c" * 40
HEAD = "b" * 40
PUERTO = "scripts/harness.py"
BASE_A = "a" * 40
BASE_B = "d" * 40
COMMIT_TOCA = "e" * 40
COMMIT_OTRO = "f" * 40


class LineaFilesPuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = Path(self.tmp.name) / "gestion"
        self.root = str(Path(self.tmp.name) / "inbox")

    def _ticket(self, nombre, declara: bool) -> dict:
        ruta = self.gestion / "epic-x" / "tickets" / f"{nombre}.md"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        lineas = "- `adapters/*/harness.py`\n" if declara else "- `docs/algo.md`\n"
        ruta.write_text(f"# {nombre}\n\n## Files\n\n{lineas}", encoding="utf-8")
        base = BASE_A if declara else BASE_B
        return {"id": f"{nombre}--PM-test--001", "project": "/repo",
                "ticket": nombre, "gestion": str(self.gestion),
                "linea": "pm-test", "base": base}

    def _git(self, linea):
        def falso(project, *args):
            if args[:2] == ("diff", "--name-only"):
                if isinstance(args[-1], str) and "..." in args[-1]:
                    return "\n".join(linea)
                commit = args[-1]
                if commit == COMMIT_TOCA:
                    return PUERTO
                return "docs/algo.md"
            raise AssertionError(f"git inesperado: {args}")
        return falso

    def _linea(self, e_toca, e_otro, commit_toca_ok: bool = True):
        tocador = dict(e_toca)
        otro = dict(e_otro)
        deliveries = [
            {"id": tocador["id"], "linea": "pm-test", "commit": COMMIT_TOCA,
             "status": "delivered", "linea_integrada": HEAD},
            {"id": otro["id"], "linea": "pm-test", "commit": COMMIT_OTRO,
             "status": "delivered", "linea_integrada": HEAD},
        ]
        por_id = {tocador["id"]: tocador, otro["id"]: otro}
        return deliveries, por_id

    def test_linea_tocador_declara_y_otro_no_toca_pasa(self):
        e_toca = self._ticket("T-TOC", True)
        e_otro = self._ticket("T-OTRO", False)
        deliveries, por_id = self._linea(e_toca, e_otro)
        with mock.patch.object(dw_registro, "git",
                               side_effect=self._git([PUERTO, "docs/algo.md"])), \
             mock.patch.object(dw_registro, "_line_requests", return_value=deliveries), \
             mock.patch.object(dw_registro, "_entry", side_effect=lambda r, i: por_id[i]):
            # Rojo sin el fix: el código viejo mira el diff de la línea y lo
            # exige en el entry que registra (el que no toca) → rechaza.
            with self.assertRaisesRegex(ValueError, r"sin adapters/\*/harness\.py en Files"):
                dw_registro._exigir_adapters_en_files(e_otro, "/repo", MAIN, HEAD)
            # Con el fix (root + línea): el que no toca no necesita declararlo.
            self.assertTrue(dw_registro._exigir_adapters_en_files(
                e_otro, "/repo", MAIN, HEAD, root=self.root))
            self.assertTrue(dw_registro._exigir_adapters_en_files(
                e_toca, "/repo", MAIN, HEAD, root=self.root))

    def test_linea_tocador_sin_declarar_se_rechaza(self):
        e_toca = self._ticket("T-TOC", False)
        e_otro = self._ticket("T-OTRO", False)
        deliveries, por_id = self._linea(e_toca, e_otro)
        with mock.patch.object(dw_registro, "git",
                               side_effect=self._git([PUERTO, "docs/algo.md"])), \
             mock.patch.object(dw_registro, "_line_requests", return_value=deliveries), \
             mock.patch.object(dw_registro, "_entry", side_effect=lambda r, i: por_id[i]):
            with self.assertRaisesRegex(ValueError, r"sin adapters/\*/harness\.py en Files"):
                dw_registro._exigir_adapters_en_files(
                    e_otro, "/repo", MAIN, HEAD, root=self.root)
            with self.assertRaisesRegex(ValueError, r"sin adapters/\*/harness\.py en Files"):
                dw_registro._exigir_adapters_en_files(
                    e_toca, "/repo", MAIN, HEAD, root=self.root)

    def test_pedido_suelto_sigue_igual(self):
        e = self._ticket("T-SOLO", False)
        e = dict(e)
        e.pop("linea", None)
        with mock.patch.object(dw_registro, "git", side_effect=self._git([PUERTO])):
            with self.assertRaisesRegex(ValueError, r"sin adapters/\*/harness\.py en Files"):
                dw_registro._exigir_adapters_en_files(e, "/repo", MAIN, HEAD, root=self.root)


if __name__ == "__main__":
    unittest.main()
