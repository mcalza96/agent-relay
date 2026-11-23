"""Candado REGISTRO-MERGE-BASE: los diffs de registro van contra el merge-base.

- `_exigir_adapters_en_files` (registro.py) y `_rechazo_congela` (registro.py)
  diffean `base...head` (tres puntos). Con dos puntos, un main que avanzó
  tocando `scripts/harness.py` lo muestra como revertido por la PR y la rechaza
  en falso «sin adapters/*/harness.py en Files» (M-2596, PR #212).
- Candado: una PR atrasada respecto de un main que tocó el puerto NO se
  rechaza; una PR que realmente revierte un archivo del puerto SÍ se rechaza,
  con el mismo mensaje de siempre.

Dobles: `dw_registro.git`, `dw_registro._congelado`; el ticket existe en un
directorio temporal con la forma que espera `_ruta_ticket`.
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

BASE = "a" * 40
MAIN = "c" * 40
HEAD = "b" * 40
PUERTO = "scripts/harness.py"
ADAPTER = "adapters/opencode/harness.py"
CONGELADO = "adapters/opencode/wake.py"


class RegistroMergeBaseTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = Path(self.tmp.name)
        ticket = self.gestion / "epic-x" / "tickets" / "T-MB.md"
        ticket.parent.mkdir(parents=True)
        ticket.write_text(
            "# T-MB\n\n## Files\n\n- docs/algo.md\n\n## Otro\n\nnada\n",
            encoding="utf-8",
        )
        self.entry = {"id": "T-MB--PM-test--001", "project": "/repo",
                      "ticket": "T-MB", "gestion": str(self.gestion)}

    @staticmethod
    def _es_tres_puntos(arg):
        return isinstance(arg, str) and "..." in arg

    def git(self, cambios_merge_base):
        """Solo responde al diff de tres puntos; el de dos puntos simula el falso revertido."""
        def falso(project, *args):
            if args[0] == "merge-base":
                return BASE
            if args[:2] == ("diff", "--name-only"):
                if self._es_tres_puntos(args[-1]):
                    return "\n".join(cambios_merge_base)
                # main avanzó: con dos puntos el puerto aparece como revertido.
                return "\n".join([PUERTO, ADAPTER])
            raise AssertionError(f"git inesperado: {args}")
        return falso

    def test_no_rechaza_falso_revertido_de_main_que_avanza(self):
        # PR atrasada: por merge-base solo tocó docs; main avanzó tocando el puerto.
        with mock.patch.object(dw_registro, "git", side_effect=self.git(["docs/algo.md"])):
            self.assertFalse(
                dw_registro._exigir_adapters_en_files(self.entry, "/repo", MAIN, HEAD))

    def test_rechaza_revertido_real_del_puerto(self):
        # La PR realmente revierte scripts/harness.py y no declara el adapter en Files.
        with mock.patch.object(dw_registro, "git", side_effect=self.git([PUERTO])):
            with self.assertRaisesRegex(
                    ValueError, r"sin adapters/\*/harness\.py en Files"):
                dw_registro._exigir_adapters_en_files(self.entry, "/repo", MAIN, HEAD)

    def test_pasa_adapter_sin_exigir_ticket(self):
        with mock.patch.object(dw_registro, "git", side_effect=self.git([ADAPTER])):
            self.assertTrue(
                dw_registro._exigir_adapters_en_files(self.entry, "/repo", MAIN, HEAD))

    def test_exige_forma_de_tres_puntos(self):
        with mock.patch.object(dw_registro, "git", side_effect=self.git([])) as g:
            dw_registro._exigir_adapters_en_files(self.entry, "/repo", MAIN, HEAD)
        g.assert_called_once_with("/repo", "diff", "--name-only", f"{MAIN}...{HEAD}")

    def test_congela_diffea_contra_merge_base(self):
        # main avanzó tocando un archivo congelado; por merge-base la PR no lo toca.
        def falso(project, *args):
            if args[0] == "merge-base":
                return BASE
            if args[:2] == ("diff", "--name-only"):
                if self._es_tres_puntos(args[-1]):
                    return "docs/algo.md"
                return CONGELADO
            raise AssertionError(f"git inesperado: {args}")

        def congelado_si_corresponde(g, archivos, t):
            return "CONGELADO" if CONGELADO in archivos else None

        with mock.patch.object(dw_registro, "git", side_effect=falso), \
                mock.patch.object(dw_registro, "_congelado",
                                  side_effect=congelado_si_corresponde):
            self.assertIsNone(
                dw_registro._rechazo_congela(self.entry, "/repo", MAIN, HEAD))


if __name__ == "__main__":
    unittest.main()
