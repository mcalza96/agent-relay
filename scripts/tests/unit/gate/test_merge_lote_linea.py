"""MERGE-LOTE-LINEA · el merge automático de una PR de lote usa una sola fuente de línea.

El recibo manda (el lote lo escribe al entregar) y el lanzamiento solo cubre
el hueco; `continuar_merge`, `merge_si_cumple` y `_encolar_cli` resuelven por
ahí, y el lote sin UI mergea por línea sin exigir preview (#994).

Semillas del ticket Rust equivalente: FuenteUnica (recibo-manda /
lanzamiento-cubre / sin-línea), ContinuarMergeEncuentraPedido,
MismaLineaEnAutoYEnCli, LoteSinUiSinPreview, LoteConUiExigePreview.

Todo con dobles (protocolo-tests M-49): ni git ni gh ni suites reales. Reales
son `linea_del_pedido`, `continuar_merge`, `merge_si_cumple`, `_encolar_cli`
y `_mergear_linea` (con turno, fusión y cierre doblados).
"""
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gate.queue as gate_cola  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import batch as lote  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import register as registro  # noqa: E402
from worktree import state as nucleo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: ui/merge deciden en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: ui/merge deciden en el binario real

PR = 994
LINEA = "lote-pm-x"
PID1 = "LOTELINEA--pm-x--1"
PID2 = "LOTELINEA--pm-x--2"
SHA = "a" * 40
NUEVO = "e" * 40


class BaseLinea(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir(parents=True)
        self._config("")
        self.addCleanup(patch.stopall)

    def _config(self, extra):
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n' + extra,
            encoding="utf-8")

    def _recibo(self, pid, **extra):
        datos = {"id": pid, "project": str(self.project),
                 "gestion": str(self.gestion), "pr": PR, "pr_head": SHA,
                 "status": "delivered", "rojo": {"head": SHA},
                 "linea": LINEA}
        datos.update(extra)
        if "linea" in extra and extra["linea"] is None:
            del datos["linea"]
        (self.root / ".lanzar" / f"{pid}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        return datos

    def _sin_linea_en_lanzamiento(self, *pids):
        """El lanzamiento no trae línea (caso #994): dobla solo `_entry`."""
        por_id = {pid: {"id": pid} for pid in pids}
        patch.object(nucleo, "_entry",
                     side_effect=lambda root, i: dict(por_id[i])).start()


class FuenteUnicaTest(BaseLinea):
    def test_recibo_manda_sobre_el_lanzamiento(self):
        self._recibo(PID1)
        patch.object(nucleo, "launch_records",
                     return_value=[{"id": PID1, "linea": "otra"}]).start()
        self.assertEqual(lote.linea_del_pedido(str(self.root), PID1), LINEA)

    def test_lanzamiento_cubre_el_recibo_sin_linea(self):
        self._recibo(PID1, linea=None)
        patch.object(nucleo, "launch_records",
                     return_value=[{"id": PID1, "linea": LINEA}]).start()
        self.assertEqual(lote.linea_del_pedido(str(self.root), PID1), LINEA)

    def test_lanzamiento_se_lee_sin_validar_el_worktree(self):
        """En la firma no abre procesos: `_entry` valida con git; no se llama."""
        self._recibo(PID1, linea=None)
        patch.object(nucleo, "launch_records",
                     return_value=[{"id": PID1, "linea": LINEA}]).start()
        patch.object(nucleo, "_entry",
                     side_effect=AssertionError("valida el worktree con git")).start()
        self.assertEqual(lote.linea_del_pedido(str(self.root), PID1), LINEA)

    def test_sin_linea_en_ninguno_es_none(self):
        self._recibo(PID1, linea=None)
        patch.object(nucleo, "launch_records", return_value=[]).start()
        self.assertIsNone(lote.linea_del_pedido(str(self.root), PID1))
        self.assertIsNone(lote.linea_del_pedido(str(self.root), "INEXISTENTE--x--9"))


class ContinuarMergeEncuentraPedidoTest(BaseLinea):
    """Criterio 1 (#994): recibo `delivered` con `pr` y `linea`, `_entry`
    sin línea → `continuar_merge` encuentra el pedido."""

    def test_encuentra_el_pedido_con_linea_solo_en_el_recibo(self):
        self._recibo(PID1)
        self._sin_linea_en_lanzamiento(PID1)
        pedido = {"id": "G-9", "root": str(self.root), "pr": PR,
                  "db_path": ":memory:", "head": SHA, "merge_auto": True,
                  "origen": {"linea": LINEA, "pr": PR}}
        with patch.object(dw_cierre, "turno_fila", return_value=None), \
             patch.object(dw_cierre, "_mergear_linea",
                          return_value={"estado": "ok"}) as mergear, \
             patch.object(dw_cierre.pr_mergeada, "constancia_pedido",
                          return_value=None):
            res = gate_cola.continuar_merge(pedido)
        self.assertEqual(res, {"estado": "ok"})
        mergear.assert_called_once()
        args, _ = mergear.call_args
        self.assertEqual((args[0], args[1], args[2], args[3]),
                         (str(self.root), LINEA, [PID1], PR))


@integracion  # RUST-61: merge_si_cumple/_encolar_cli leen ui del binario real
@lento("ui de la PR en el binario relay")
class MismaLineaEnAutoYEnCliTest(BaseLinea):
    """Criterio 2: `merge_si_cumple` y `_encolar_cli` resuelven la misma
    línea ante el mismo caso (recibo con línea, lanzamiento sin ella)."""

    def _dobles_auto_y_cli(self):
        self._recibo(PID1)
        self._sin_linea_en_lanzamiento(PID1)
        patch.object(inbox, "launch_records",
                     return_value=[{"id": PID1,
                                    "project": str(self.project)}]).start()
        patch.object(aprobaciones, "_cumple", return_value=True).start()
        encolar = patch.object(aprobaciones, "encolar_merge",
                               return_value={"estado": "merge-encolado"}).start()
        return encolar

    def test_los_dos_resuelven_la_linea_del_recibo(self):
        encolar = self._dobles_auto_y_cli()
        aprobaciones.merge_si_cumple(str(self.root), PR)
        auto = dict(encolar.call_args.kwargs)
        self.assertEqual(auto.get("linea"), LINEA)
        self.assertIsNone(auto.get("request_id"))
        encolar.reset_mock()
        with patch.object(dw_cierre, "_pedidos_de_pr",
                          return_value=[PID1]), \
             patch.object(dw_cierre, "_entry",
                          return_value={"id": PID1, "project": str(self.project)}), \
             patch.object(dw_cierre, "_pedido_de_pr",
                          side_effect=AssertionError("debió ir por línea")):
            aprobaciones._encolar_cli(str(self.root), None, PR, None, head=SHA)
        cli = dict(encolar.call_args.kwargs)
        self.assertEqual(cli.get("linea"), LINEA)
        self.assertIsNone(cli.get("request_id"))
        self.assertEqual(cli.get("linea"), auto.get("linea"))


@integracion  # RUST-61: _mergear_linea lee ui del binario real
@lento("ui de la PR en el binario relay")
class LoteSinUiTest(BaseLinea):
    """Criterio 3: el lote sin UI mergea por línea sin exigir preview."""

    def _recibos_sin_preview(self):
        self._recibo(PID1)
        datos = self._recibo(PID2)
        for pid in (PID1, PID2):
            ruta = self.root / ".lanzar" / f"{pid}.delivery"
            leido = json.loads(ruta.read_text(encoding="utf-8"))
            leido.pop("preview", None)
            ruta.write_text(json.dumps(leido), encoding="utf-8")
        return datos

    def _dobles_merge_linea(self):
        patch.object(dw_cierre, "_entry",
                     side_effect=lambda root, i: {"id": i, "project": str(self.project),
                                                  "pm": "PM-x", "ticket": "T-1"}).start()
        patch.object(dw_cierre, "_merge_pr", return_value=NUEVO).start()
        cerrar = patch.object(dw_cierre, "close_line",
                              return_value={"cerrados": [PID1, PID2],
                                            "sin_integrar": []}).start()
        patch.object(ruteo, "enviar", return_value="M-1").start()
        return cerrar

    def test_sin_ui_mergea_sin_preview(self):
        self._config("ui = false\n")
        self._recibos_sin_preview()
        cerrar = self._dobles_merge_linea()
        res = dw_cierre._mergear_linea(str(self.root), LINEA, [PID1, PID2], PR,
                                       ":memory:", head=SHA, merge_auto=False,
                                       _pedido={"id": "G-9"})
        cerrar.assert_called_once()
        self.assertEqual(res["cerrados"], [PID1, PID2])

    def test_con_ui_sigue_exigiendo_preview(self):
        self._recibos_sin_preview()  # sin `ui = false`: UI asumida (fail closed)
        self._dobles_merge_linea()
        with self.assertRaisesRegex(ValueError, "registra el preview"):
            dw_cierre._mergear_linea(str(self.root), LINEA, [PID1, PID2], PR,
                                     ":memory:", head=SHA, merge_auto=False,
                                     _pedido={"id": "G-9"})


if __name__ == "__main__":
    unittest.main()
