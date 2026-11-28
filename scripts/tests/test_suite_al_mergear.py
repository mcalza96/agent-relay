"""Candados SUITE-AL-MERGEAR: la selección corre en registrar-pr, la completa en mergear.

- El worker de registro despacha la selección de la entrega sobre el head
  exacto y nunca pide la suite completa directo: un diff de un módulo
  ya no paga la suite completa, ni la paga un re-registro tras sincronizar main.
- `_merge_pr` corre la completa una vez sobre el head revisado, con `etapa=
  "mergear"` (el reuso por árbol lo hace `gate()`); en rojo no llama a
  `_ejecutar_merge`, así que la PR vuelve sin mergearse.

Unitarios con dobles: ni git, gate ni red reales.
"""
import contextlib
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
from dw import cierre as dw_cierre  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import registro as dw_registro  # noqa: E402

HEAD = "a" * 40
MAIN = "c" * 40


class RegistroSeleccionTest(unittest.TestCase):
    def _pedido(self, pr=7):
        return {"id": "G-1", "seq": 1, "project": "/tmp/app", "sha": HEAD,
                "ticket": "T-SUITE", "pr": pr, "clase": "mejora", "quien": "PM-test",
                "tipo": "registro", "etapa": None, "gate_base": None,
                "estado": "encolado", "root": "/tmp/gestion/inbox",
                "request_id": "T-SUITE--PM-test--001", "observado": {"pr_head": HEAD},
                "data": {}, "base_previo": None, "excepcion": None, "estado_ok": None}

    def _worker(self, pedido, *, seleccion=None):
        """Corre `_ejecutar_registro` con todo externo doblado; devuelve los mocks."""
        import despliegue
        import focus
        import pr_watch
        import status
        from dw import nucleo as dw_nucleo

        def git(repo, *args):
            if args[0] == "fetch":
                return ""
            if args == ("rev-parse", "refs/remotes/origin/main"):
                return MAIN
            raise AssertionError(f"git inesperado: {args!r}")

        def por_defecto(project, base, head, pr):
            return ("incremental", "b" * 40, ["test_foo"])

        with contextlib.ExitStack() as pila:
            pila.enter_context(patch.object(dw_gate, "git", side_effect=git))
            pila.enter_context(patch.object(status, "frenar", return_value=("ok", "")))
            sel = pila.enter_context(patch.object(dw_gate, "_seleccion_gate",
                                                  side_effect=seleccion or por_defecto))
            inc = pila.enter_context(patch.object(dw_gate, "_gate_incremental",
                                                  return_value=HEAD))
            completa = pila.enter_context(patch.object(
                dw_gate, "gate", side_effect=AssertionError("registro: sin suite completa")))
            pila.enter_context(patch.object(dw_nucleo, "_entry",
                                            return_value={"ticket": "T-SUITE"}))
            pila.enter_context(patch.object(dw_nucleo, "_ruta_ticket", return_value="/tmp/t"))
            pila.enter_context(patch.object(focus, "clase_ticket", return_value="mejora"))
            pila.enter_context(patch.object(pr_watch, "pull_identity",
                                            return_value={"pr_head": HEAD}))
            pila.enter_context(patch.object(dw_registro, "completar", return_value={}))
            pila.enter_context(patch.object(dw_registro, "_cambia_matriz_harness",
                                            return_value=False))
            # VEREDICTO-POR-ARBOL: sin árbol conocido el worker sigue con la selección.
            pila.enter_context(patch.object(dw_registro, "arbol_a_registrar", return_value=None))
            pila.enter_context(patch.object(despliegue, "cupo", return_value={"estado": "ok"}))
            estado = gate_cola._ejecutar_registro(pedido)
        return estado, sel, inc, completa

    def test_worker_registro_usa_seleccion_y_no_completa(self):
        # Rojo sin el fix: el worker llamaba a `gate()` directo aunque el diff
        # fuera de un módulo (`modo: completa`). Ahora despacha la selección.
        estado, sel, inc, completa = self._worker(self._pedido())
        self.assertEqual(estado, ("ok", ""))
        sel.assert_called_once()
        inc.assert_called_once()
        completa.assert_not_called()
        args, kw = inc.call_args
        self.assertEqual((args[1], args[2], args[3], kw.get("pr")),
                         (HEAD, ["test_foo"], "b" * 40, 7))

    def test_registro_sobre_el_head_exacto_no_pide_completa_tras_sync(self):
        # La selección se calcula sobre el head registrado; tras sincronizar
        # main sigue siendo incremental y el worker nunca pide la completa.
        def seleccion(project, base, head, pr):
            self.assertEqual((base, head, pr), (MAIN, HEAD, 7))
            return ("incremental", "b" * 40, ["test_foo"])

        estado, sel, inc, completa = self._worker(self._pedido(), seleccion=seleccion)
        self.assertEqual(estado, ("ok", ""))
        sel.assert_called_once()
        inc.assert_called_once()
        completa.assert_not_called()


class MergeCompletaTest(unittest.TestCase):
    def _merge(self, *, gate_efecto=None):
        """`_merge_pr` al día con el gate y el merge doblados."""
        merges = []
        con_gate = patch.object(dw_cierre, "gate", side_effect=gate_efecto,
                                return_value=HEAD if gate_efecto is None else None)

        def ejecutar(project, number, head, main, candados_ok, **kw):
            merges.append((head, main))
            return "merge-oid", None

        with patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                          return_value={"state": "OPEN"}), \
             patch.object(dw_cierre, "git", side_effect=lambda p, *a: MAIN), \
             patch.object(dw_cierre, "_traer_revision"), \
             patch.object(dw_cierre, "_ancestor", return_value=True), \
             con_gate as gate_mock, \
             patch.object(dw_cierre, "_ejecutar_merge", side_effect=ejecutar), \
             patch.object(dw_cierre, "_registrar_total"), \
             patch.object(dw_cierre, "_carga_1m", return_value=0.0):
            try:
                resultado = dw_cierre._merge_pr("/tmp/app", 7, lambda: HEAD, ticket="T-SUITE")
            except ValueError as exc:
                return exc, gate_mock, merges
        return resultado, gate_mock, merges

    def test_mergear_corre_la_completa_una_vez_sobre_el_head_revisado(self):
        # Rojo sin el fix: `_merge_pr` no corría ninguna suite. La completa va
        # en el chokepoint de merge, con `etapa="mergear"` para auditar la fila.
        sha, gate_mock, merges = self._merge()
        self.assertEqual(sha, "merge-oid")
        gate_mock.assert_called_once()
        args, kw = gate_mock.call_args
        self.assertEqual((args[1], kw.get("pr"), kw.get("gate_base"), kw.get("etapa")),
                         (HEAD, 7, MAIN, "mergear"))
        self.assertEqual(merges, [(HEAD, MAIN)])

    def test_completa_en_rojo_no_mergea_y_devuelve_la_pr(self):
        # La ValueError del gate sube al llamador (la PR vuelve al PM) y el
        # chokepoint de merge nunca se ejecuta.
        exc, gate_mock, merges = self._merge(
            gate_efecto=ValueError("gate en rojo: no se mergeó"))
        self.assertIsInstance(exc, ValueError)
        self.assertIn("gate en rojo", str(exc))
        gate_mock.assert_called_once()
        self.assertEqual(merges, [])


if __name__ == "__main__":
    unittest.main()
