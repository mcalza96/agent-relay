"""MOTOR-RECONCILIAR: un solo reconciliador cierra lo que ya está en origin/main.

Todo con dobles: ni git, ni gh, ni procesos, ni adapters. Los candados cubren
las nueve condiciones del ticket y los casos movidos de los reconciliadores
viejos (`_pending_closures` y `recoger_lineas`).
"""
import datetime
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[3]
import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
from worktree import close as cierre; from worktree import lines as lineas; from worktree import state as nucleo  # noqa: E402

SHA = "a" * 40
PID = "T-1--PM-test--001"
PID2 = "T-2--PM-test--002"


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class MotorReconciliarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        self.project = base / "proj"
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (self.project / ".agent-relay").mkdir(parents=True)
        self.entries = {
            PID: {"id": PID, "project": str(self.project), "ticket": "T-1",
                  "pm": "PO", "branch": f"dev/{PID}"},
            PID2: {"id": PID2, "project": str(self.project), "ticket": "T-2",
                   "pm": "PO", "branch": f"dev/{PID2}"},
        }
        self.en_main = {SHA, "b" * 40}
        self.cerrados, self.lineas_cerradas = [], []
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", side_effect=lambda root, rid: dict(self.entries[rid])).start()
        patch.object(nucleo, "_commit", side_effect=lambda project, value: value).start()
        patch.object(nucleo, "_ancestor",
                     side_effect=lambda project, older, newer: older in self.en_main).start()
        patch("worktree.engine_integrate.aplica", return_value=False).start()

    def _recibo(self, pid, **campos):
        datos = {"id": pid, "project": str(self.project), "status": "delivered",
                 "commit": "c" * 40, **campos}
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)

    def _leer(self, pid):
        return json.loads(nucleo.receipt(self.root, pid).read_text())

    def _cerrar(self, root, pid, sha, db):
        self.cerrados.append((root, pid, sha, db))
        datos = self._leer(pid)
        datos.update(status="closed", verified=sha)
        datos.pop("excepcion", None)
        inbox.write_request(str(nucleo.receipt(root, pid)), datos)
        return datos

    def _cerrar_linea(self, root, nombre, sha, db):
        self.lineas_cerradas.append((root, nombre, sha, db))
        self._cerrar(root, PID, sha, db)
        self._cerrar(root, PID2, sha, db)
        return {}

    def _encargos(self):
        path = Path(inbox.path_of(self.root, "PO"))
        return [m.text for m in inbox.parse(path.read_text()) if m.text.startswith("[encargo]")] \
            if path.exists() else []

    def test_pedido_suelto_mergeado_se_cierra(self):
        self._recibo(PID, pr_head=SHA)
        with patch.object(cierre, "close", side_effect=self._cerrar) as cerrar:
            self.assertTrue(motor.avanzar(self.root))
        cerrar.assert_called_once_with(self.root, PID, SHA, "")
        self.assertEqual(self._leer(PID)["status"], "closed")

    def test_linea_mergeada_se_cierra_entera(self):
        self.entries[PID]["linea"] = self.entries[PID2]["linea"] = "L"
        self._recibo(PID, pr_head=SHA, linea="L")
        self._recibo(PID2, commit="d" * 40, linea="L")
        with patch.object(lineas, "close_line", side_effect=self._cerrar_linea) as cerrar:
            self.assertTrue(motor.avanzar(self.root))
        cerrar.assert_called_once_with(self.root, "L", SHA, "")
        self.assertEqual(self._leer(PID)["status"], "closed")
        self.assertEqual(self._leer(PID2)["status"], "closed")

    def test_merge_hecho_y_cierre_pendiente_se_retoma(self):
        self._recibo(PID, pr_head=SHA)
        intentos = [ValueError("merge hecho (aaaaaaaaaaaa) pero el cierre quedó pendiente"), None]

        def cerrar(root, pid, sha, db):
            fallo = intentos.pop(0)
            if fallo:
                raise fallo
            return self._cerrar(root, pid, sha, db)

        with patch.object(cierre, "close", side_effect=cerrar):
            motor.avanzar(self.root)
            self.assertEqual(self._leer(PID)["excepcion"],
                             {"regla": "reconciliar",
                              "motivo": "merge hecho (aaaaaaaaaaaa) pero el cierre quedó pendiente",
                              "commit": "c" * 40})
            self.assertEqual(len(self._encargos()), 1)
            motor.avanzar(self.root)
        self.assertEqual(self._leer(PID)["status"], "closed")
        self.assertEqual(len(self._encargos()), 1)

    def test_corre_con_el_motor_apagado(self):
        self.entries[PID]["linea"] = self.entries[PID2]["linea"] = "L"
        self._recibo(PID, pr_head=SHA, linea="L")
        self._recibo(PID2, commit="d" * 40, linea="L")
        with patch.object(lineas, "integrate") as integra, \
                patch.object(lineas, "close_line", side_effect=self._cerrar_linea) as cerrar:
            self.assertTrue(motor.avanzar(self.root))
        integra.assert_not_called()
        cerrar.assert_called_once_with(self.root, "L", SHA, "")
        self.assertEqual(self._leer(PID)["status"], "closed")

    def test_fuera_de_main_no_se_toca(self):
        self._recibo(PID, commit="e" * 40)
        with patch.object(cierre, "close") as cerrar:
            self.assertFalse(motor.avanzar(self.root))
        cerrar.assert_not_called()
        self.assertEqual(self._leer(PID)["status"], "delivered")
        self.assertNotIn("excepcion", self._leer(PID))
        self.assertEqual(self._encargos(), [])

    def test_gracia_se_respeta(self):
        hace_un_momento = datetime.datetime.now(datetime.timezone.utc).isoformat()
        self._recibo(PID, pr_head=SHA, merged_at=hace_un_momento)
        with patch.object(cierre, "close") as cerrar:
            self.assertFalse(motor.avanzar(self.root))
        cerrar.assert_not_called()
        self._recibo(PID, pr_head=SHA, merged_at="2020-01-01T00:00:00Z")
        with patch.object(cierre, "close", side_effect=self._cerrar):
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(self.cerrados, [(self.root, PID, SHA, "")])

    def test_fallo_del_cierre_es_un_encargo(self):
        self._recibo(PID, pr_head=SHA)
        with patch.object(cierre, "close", side_effect=ValueError("worktree con cambios")):
            motor.avanzar(self.root)
            motor.avanzar(self.root)
        self.assertEqual(self._leer(PID)["excepcion"],
                         {"regla": "reconciliar", "motivo": "worktree con cambios",
                          "commit": "c" * 40})
        mensajes = self._encargos()
        self.assertEqual(len(mensajes), 1)
        self.assertIn("[encargo]", mensajes[0])

    def test_no_quedan_reconciliadores_viejos(self):
        raices = [SCRIPTS, SCRIPTS.parent / "adapters"]
        fuentes = [p for r in raices for p in r.rglob("*.py")
                   if "tests" not in p.relative_to(r).parts]
        for modulo in ("_pending_closures", "recoger_lineas"):
            hallados = [str(p) for p in fuentes if modulo in p.read_text(encoding="utf-8")]
            self.assertEqual(hallados, [], f"{modulo} sigue en {hallados}")

    def test_cierra_sin_el_adapter(self):
        fuente = (SCRIPTS / "worktree/engine_reconcile.py").read_text(encoding="utf-8")
        self.assertNotIn("adapters", fuente)
        antes = {m for m in sys.modules if m.startswith("adapters")}
        self._recibo(PID, pr_head=SHA)
        with patch.object(cierre, "close", side_effect=self._cerrar):
            motor.avanzar(self.root)
        self.assertEqual(self.cerrados, [(self.root, PID, SHA, "")])
        self.assertEqual({m for m in sys.modules if m.startswith("adapters")} - antes, set())

    def test_recibo_closed_no_se_toca(self):
        self._recibo(PID, pr_head=SHA, status="closed")
        with patch.object(cierre, "close") as cerrar:
            self.assertFalse(motor.avanzar(self.root))
        cerrar.assert_not_called()
        self.assertEqual(self._leer(PID)["status"], "closed")

    def test_solo_el_chokepoint_escribe_el_status(self):
        fuente = (SCRIPTS / "worktree/engine_reconcile.py").read_text(encoding="utf-8")
        for prohibido in ("transicionar", "escribir_estado", "write_request", "inbox"):
            self.assertNotIn(prohibido, fuente)
        self.assertIn("cierre.close(root,", fuente)
        self.assertIn("lineas.close_line(root,", fuente)

    def test_regla_descubierta_y_siempre(self):
        modulo = next(m for m in motor.reglas() if m.__name__ == "dw.motor_reconciliar")
        self.assertTrue(modulo.SIEMPRE)
        self.assertGreater(modulo.ORDEN, 10)
        for nombre in ("opencode", "codex", "claude"):
            self.assertNotIn(nombre,
                             (SCRIPTS / "worktree/engine_reconcile.py").read_text().lower())


if __name__ == "__main__":
    unittest.main()
