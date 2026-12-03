"""CIERRE-COMANDO-HERRAMIENTA: los comandos sugeridos salen de _contrato.HERRAMIENTA.

Doble doble: el path del comando es la resolución de la constante (nunca
`__file__`), y el comando sugerido corre `--help` (argparse no ejecuta la
acción) en vez de caer con `ModuleNotFoundError: No module named core`.
"""
from __future__ import annotations

import json
import os
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

TESTS = Path(__file__).resolve().parent
SCRIPTS = TESTS.parent
sys.path.insert(0, str(SCRIPTS))

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

import messaging.mailbox as inbox  # noqa: E402
from core import receipt_contract as _contrato  # noqa: E402
from core.paths import script  # noqa: E402 -- el comando se corre donde vive su fuente hoy
from worktree import lines as dw_lineas  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402

FUENTES = ("worktree/state.py", "worktree/register.py", "worktree/lines.py")
MARCADORES = ("cerrar", "registrar-pr", "descartar", "INTERPRETE", "HERRAMIENTA", "shlex.join")


class ComandoHerramientaTest(unittest.TestCase):
    def _corre_ayuda(self, comando: str) -> None:
        """El comando sugerido corre: --help lo detiene antes de la acción."""
        argv = shlex.split(comando)
        self.assertEqual(argv[0], _contrato.INTERPRETE)
        self.assertEqual(argv[1], _contrato.HERRAMIENTA)
        self.assertNotIn(str(Path(dw_nucleo.__file__).resolve()), comando)
        self.assertNotIn("__file__", comando)
        # El `--help` corre en la carpeta de la fuente; el PYTHONPATH relativo
        # de la suite ya no alcanza `core` desde ahí, así que se absolutiza.
        entorno = dict(os.environ)
        entorno["PYTHONPATH"] = os.pathsep.join(
            [str(SCRIPTS), entorno.get("PYTHONPATH", "")]).strip(os.pathsep)
        resultado = subprocess.run([*argv, "--help"], cwd=str(script("dev_worktree").parent),
                                   env=entorno, capture_output=True, text=True, timeout=60)
        self.assertEqual(resultado.returncode, 0, resultado.stdout + resultado.stderr)
        self.assertIn("usage:", resultado.stdout)
        self.assertNotIn("ModuleNotFoundError", resultado.stderr)
        self.assertNotIn("Traceback", resultado.stderr)

    @integracion
    @lento('subprocess: dev_worktree.py cerrar --help en intérprete nuevo')
    def test_close_command_sale_de_la_constante_y_correa(self):
        comando = dw_nucleo.close_command("/tmp/inbox", "T-1", "a" * 40)
        self.assertIn(f"{_contrato.INTERPRETE} {_contrato.HERRAMIENTA} cerrar", comando)
        self._corre_ayuda(comando)

    @integracion
    @lento('subprocess: dev_worktree.py cerrar --sin-merge --help en intérprete nuevo')
    def test_close_sin_merge_command_sale_de_la_constante_y_correa(self):
        comando = dw_nucleo.close_sin_merge_command("/tmp/inbox", "T-1", "/tmp/reporte.md")
        self.assertIn(f"{_contrato.INTERPRETE} {_contrato.HERRAMIENTA} cerrar", comando)
        self._corre_ayuda(comando)

    @integracion
    @lento('subprocess: dev_worktree.py registrar-pr --help en intérprete nuevo')
    def test_mensaje_registro_pedido_en_linea_sale_de_la_constante(self):
        entrada = {"linea": "calidad", "id": "T-1"}
        with patch.object(dw_registro, "_entry", return_value=entrada):
            with self.assertRaises(ValueError) as contexto:
                dw_registro.register_pr("/tmp/inbox", "T-1", 7, "a" * 40)
        mensaje = str(contexto.exception)
        self.assertNotIn("__file__", mensaje)
        self.assertIn(f"{_contrato.INTERPRETE} {_contrato.HERRAMIENTA} registrar-pr", mensaje)
        inicio = mensaje.index(f"{_contrato.INTERPRETE} {_contrato.HERRAMIENTA} registrar-pr")
        self._corre_ayuda(mensaje[inicio:])

    @integracion
    @lento('subprocess: dev_worktree.py descartar --help en intérprete nuevo')
    def test_mensaje_lineas_descarte_sale_de_la_constante(self):
        with tempfile.TemporaryDirectory() as temporal:
            root = Path(temporal)
            registro = root / "calidad.json"
            registro.write_text(json.dumps({"linea": "calidad", "status": "open"}), encoding="utf-8")
            recibo = {"id": "P-1", "ticket": "T-1", "status": "delivered",
                      "linea": "calidad", "linea_integrada": "b" * 40}
            with patch.object(dw_lineas, "leer_recibos", return_value=[("P-1", recibo, None)]), \
                 patch.object(dw_lineas, "_line_path", return_value=registro), \
                 patch.object(dw_lineas, "_pr_de_linea", return_value=7), \
                 patch.object(inbox, "_linea_activa", return_value=True):
                texto = dw_lineas.quieto_en_linea(str(root), "T-1")
        self.assertNotIn("__file__", texto)
        self.assertIn(f"{_contrato.INTERPRETE} {_contrato.HERRAMIENTA} descartar", texto)
        inicio = texto.index(f"{_contrato.INTERPRETE} {_contrato.HERRAMIENTA} descartar")
        self._corre_ayuda(texto[inicio:].split(" (vía descartar")[0])

    def test_ningun_comando_sugerido_arma_rutas_con_file(self):
        culpables = []
        for nombre in FUENTES:
            texto = (SCRIPTS / nombre).read_text(encoding="utf-8")
            for numero, linea in enumerate(texto.splitlines(), 1):
                if "__file__" in linea and any(m in linea for m in MARCADORES):
                    culpables.append(f"{nombre}:{numero}: {linea.strip()}")
        self.assertEqual(culpables, [], "__file__ en un comando sugerido")


if __name__ == "__main__":
    unittest.main()
