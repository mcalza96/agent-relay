"""POST-MERGE-FILA: el post-merge deja fila también con caché verde y el hijo
captura su stdout/stderr en un log.

Unitarios con dobles: ni un proceso real (ni git, ni el Popen del hijo).
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from dw import cierre as dw_cierre  # noqa: E402


class PostMergeFilaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.proyecto = "/tmp/proyecto-falso"  # git y _commit son dobles: no se toca

    def _git_doble(self, comunes):
        def git(*args):
            if args[1] == "rev-parse" and args[2].endswith("^{tree}"):
                return "ARBOL"
            if args[1] == "rev-parse" and "--git-common-dir" in args:
                return comunes
            raise AssertionError(f"git inesperado: {args}")
        return git

    def _correr_hijo(self, en_cache, efecto_gate):
        comunes = self.base / "comunes"
        comunes.mkdir()
        if en_cache:
            (comunes / "scrum-gate-verde").write_text("ARBOL\n")
        filas = []
        with patch.object(dw_cierre, "_commit", return_value="TIP"), \
             patch.object(dw_cierre, "git", side_effect=self._git_doble(str(comunes))), \
             patch.object(dw_cierre, "_carga_1m", return_value=0.0), \
             patch.object(dw_cierre, "_registrar_gate", side_effect=lambda p, f: filas.append(f)), \
             patch.object(dw_cierre, "gate_main_post_merge", side_effect=efecto_gate) as gate:
            dw_cierre._post_merge_en_hijo(self.proyecto, "SHA", ticket="T-1", pr=7,
                                          root="/tmp/buzon", pm="PM-test")
        return filas, gate

    def test_cache_verde_deja_una_fila_cache_y_no_corre_gate(self):
        # Candado: merge con caché verde → 1 fila main-post-merge con resultado cache.
        filas, gate = self._correr_hijo(True, AssertionError("no debe correr el gate"))
        self.assertEqual(len(filas), 1)
        fila = filas[0]
        self.assertEqual(fila["etapa"], "main-post-merge")
        self.assertEqual(fila["resultado"], "cache")
        self.assertEqual((fila["sha"], fila["tree"], fila["gate_base"]),
                         ("TIP", "ARBOL", "SHA"))
        gate.assert_not_called()

    def test_sin_cache_corre_gate_y_no_escribe_fila_cache(self):
        filas, gate = self._correr_hijo(False, lambda *a, **k: "ok")
        self.assertEqual(filas, [])
        gate.assert_called_once_with(self.proyecto, "SHA", ticket="T-1", pr=7,
                                     root="/tmp/buzon", pm="PM-test")

    def test_lanzador_captura_stdout_y_stderr_en_log(self):
        log = self.base / "post-merge.log"
        with patch.object(dw_cierre, "_ruta_log_post_merge", return_value=str(log)), \
             patch.object(dw_cierre.subprocess, "Popen") as popen:
            dw_cierre._lanzar_main_post_merge(self.proyecto, "SHA", "T-1", 7,
                                              "/tmp/buzon", "PM-test")
        self.assertTrue(log.exists())
        popen.assert_called_once()
        args, kw = popen.call_args
        self.assertIn("_post_merge_en_hijo", args[0][2])  # el código llama al cuerpo nuevo
        self.assertEqual(kw["stdin"], subprocess.DEVNULL)
        self.assertEqual(kw["stderr"], subprocess.STDOUT)
        self.assertTrue(kw["start_new_session"])
        salida = kw["stdout"]
        self.assertNotEqual(salida, subprocess.DEVNULL)
        self.assertEqual(salida.name, str(log))


if __name__ == "__main__":
    unittest.main()
