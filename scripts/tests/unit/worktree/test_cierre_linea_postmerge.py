"""Candados CIERRE-LINEA-POSTMERGE: un test por punto de la Solución.

Unitarios puros: ni git, lsof ni CLI reales; cada proceso es un doble.
"""
from contextlib import ExitStack, nullcontext
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import messaging.mailbox as inbox
import worktree.preview_process as pp
from cli import dev_worktree as cli_dev
from worktree import close as dw_cierre; from worktree import lines as dw_lineas


class CierreLineaPostmergeTest(unittest.TestCase):
    SHA = "1" * 40
    HEAD = "2" * 40
    OTRO = "3" * 40

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.proyecto = str(self.root / "proj")
        (self.root / ".lineas").mkdir()
        self.estado = self.root / ".lineas" / "linea.json"
        self.directorio = self.root / "wt-inexistente"
        self._escribir_estado()

    def _escribir_estado(self):
        self.estado.write_text(json.dumps({
            "linea": "linea", "project": self.proyecto,
            "branch": "pm/linea", "directory": str(self.directorio),
        }))

    # ---- punto 1: identity() con cwd no observable -----------------------

    def test_cwd_no_observable_no_aborta_y_otro_error_de_lsof_si(self):
        # lsof no entrega la línea `n` del cwd (directorio borrado): el proceso
        # se trata como no-preview del pedido, sin ValueError.
        con_cwd_borrado = ["Sat Nov  7 23:42:58 2026\n", "p4242\nfcwd\n", "S"]
        with patch.object(pp, "_run", side_effect=con_cwd_borrado):
            try:
                observado = pp.identity(4242)
            except ValueError as exc:
                # Punto 1: en la base sin el fix, la guarda vieja rechaza el cwd
                # borrado con ValueError fuera de una aserción (ERROR de carga).
                # Se convierte en FAIL por aserción: el gate solo acepta rojo
                # legítimo si el test falla por aserción, no si revienta.
                self.fail(f"punto 1: cwd no observable, identity abortó: {exc}")
            self.assertIsNone(observado)
        # Un error real de lsof (código inesperado) sigue propagándose.
        con_error = ["Sat Nov  7 23:42:58 2026\n",
                     ValueError("no se pudo observar lsof: permiso denegado")]
        with patch.object(pp, "_run", side_effect=con_error):
            with self.assertRaisesRegex(ValueError, "no se pudo observar lsof"):
                pp.identity(4242)

    # ---- puntos 2 y 3: close_line ----------------------------------------

    def _close_line(self, *, ancestor=False, arbol_igual=True, sincronizar=False,
                    directorio_existe=False, avanzo=False, orden=None):
        """Corre `dw_lineas.close_line` con dobles; devuelve (resultado, cerrados)."""
        orden = [] if orden is None else orden
        cerrados = []
        entrega = {"id": "T-1--PM-x--001", "status": "delivered"}

        def git_falso(_proyecto, *args):
            if args == ("rev-list", "--parents", "-n", "1", self.SHA):
                return f"{self.SHA} padre1 padre2"  # --integrado es un merge commit
            if len(args) == 2 and args[0] == "rev-parse" and args[1].endswith("^{tree}"):
                orden.append("arbol")
                mismo = args[1] in (f"{self.HEAD}^{{tree}}", f"{self.SHA}^{{tree}}")
                return "ARBOL" if arbol_igual and mismo else "OTRO"
            raise AssertionError(f"git inesperado: {args!r}")

        def traer_falso(_proyecto):
            orden.append("sincronizar")
            return None

        pila = ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(patch.object(dw_lineas, "_line_path", return_value=self.estado))
        pila.enter_context(patch.object(dw_lineas, "line_requests", return_value=[entrega]))
        pila.enter_context(patch.object(dw_lineas, "_commit", side_effect=lambda _p, v: v))
        pila.enter_context(patch.object(dw_lineas, "git", side_effect=git_falso))
        pila.enter_context(patch.object(dw_lineas, "_ancestor",
                                        side_effect=lambda _p, _viejo, _nuevo: bool(ancestor)))
        pila.enter_context(patch.object(
            dw_lineas.subprocess, "run",
            return_value=SimpleNamespace(returncode=0, stdout=self.HEAD + "\n")))
        pila.enter_context(patch.object(dw_cierre, "_en_main", return_value=True))
        pila.enter_context(patch.object(dw_cierre, "_traer_main_con_aviso", side_effect=traer_falso))
        pila.enter_context(patch.object(dw_cierre, "close", side_effect=lambda *_a: (
            cerrados.append(entrega["id"]) or {"id": entrega["id"]})))
        pila.enter_context(patch.object(dw_lineas, "_vivos_tras_head", return_value=[]))
        pila.enter_context(patch.object(
            dw_lineas, "_on_line", return_value=self.OTRO if avanzo else self.HEAD))
        pila.enter_context(patch.object(
            dw_lineas, "_retirar_linea",
            side_effect=lambda *_a, **_k: {"linea": "linea", "closed": self.SHA,
                                           "cerrados": list(cerrados)}))
        pila.enter_context(patch.object(dw_lineas, "escribir_estado", side_effect=lambda *_a: None))
        pila.enter_context(patch.object(inbox, "launch_lock",
                                        side_effect=lambda _root: nullcontext()))
        if directorio_existe:
            self.directorio.mkdir(exist_ok=True)
        try:
            resultado = dw_lineas.close_line(
                str(self.root), "linea", self.SHA, "db-falsa", synchronize=sincronizar)
            return resultado, cerrados
        except ValueError as exc:
            return exc, cerrados

    def test_arbol_identico_no_aborta_y_se_comprueba_antes_de_sincronizar(self):
        orden = []
        resultado, _ = self._close_line(ancestor=False, arbol_igual=True,
                                        sincronizar=True, orden=orden)
        self.assertNotIsInstance(resultado, ValueError, resultado)
        # Integrado por árbol: no aborta. La rama sigue abierta, como exige el
        # candado LINEA-CIERRE-POR-PR-HEAD (punta adelantada solo por un sync).
        self.assertNotIn("closed", resultado)
        self.assertIn("arbol", orden)
        self.assertIn("sincronizar", orden)
        self.assertLess(orden.index("arbol"), orden.index("sincronizar"))

    def test_linea_avanzada_no_cierra_el_recibo_y_falla(self):
        resultado, cerrados = self._close_line(
            ancestor=True, directorio_existe=True, avanzo=True)
        self.assertIsInstance(resultado, ValueError, resultado)
        self.assertIn("avanzó", str(resultado))
        self.assertEqual(cerrados, [])  # recibo intacto: la línea no se retiró
        # El fallo se propaga al CLI: `cerrar` no termina en éxito.
        with patch.object(cli_dev._gestion, "buzon", return_value=None), patch.object(
                cli_dev._lineas, "close_line",
                side_effect=ValueError("la línea avanzó durante el cierre")):
            with self.assertRaises(SystemExit) as salida:
                cli_dev.main(["cerrar", str(self.root), "--linea", "linea",
                              "--integrado", self.SHA])
        self.assertNotEqual(salida.exception.code, 0)


if __name__ == "__main__":
    unittest.main()
