"""MERGE-CANDADOS-REINTENTO: candados 1-9, sin red, git, gh ni subprocesos.

Los dobles sustituyen a `mergear`, al hijo de la cola y a la firma; lo real son
`candados_ok_vigente`, `encolar_merge`, `_mergear_encolado`, `merge_si_cumple`,
`revisar`, `alarma_merge_rojo`, `_avisar` y el índice de hechos de `ruteo`.
"""
import ast
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # noqa: E402
sys.path.insert(0, str(Path(__file__).resolve().parent))  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import review as dw_revision  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
PR = 606
PID = "MERGE-CANDADOS--PM-x--001"
HEAD = "a" * 40
OTRO = "b" * 40


class Base(unittest.TestCase):
    def setUp(self):
        worktree_fixture.sin_precheck(self)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        directorio = str(base / ".scrum-worktrees" / "app" / PID)
        self.entry = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                      "base": "0" * 40, "gestion": str(self.gestion),
                      "directory": directorio, "session": "ses-mar", "pm": "PM-x",
                      "ticket": "MERGE-CANDADOS"}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        for parche in (patch.object(gate_cola, "_despertar", lambda g: None),
                       patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p))):
            parche.start()
            self.addCleanup(parche.stop)
        self._receipt()

    def _receipt(self, **cambios):
        datos = dict(self.entry, status="delivered", pr=PR, commit=HEAD,
                     pr_head=HEAD, ticket="MERGE-CANDADOS")
        datos.update(cambios)
        ruta = dw_nucleo.receipt(str(self.root), PID)
        ruta.write_text(json.dumps(datos), encoding="utf-8")
        return ruta

    def _datos(self):
        return json.loads(dw_nucleo.receipt(str(self.root), PID).read_text())

    def _pedidos_merge(self):
        return [p for p in gate_cola._leer(str(self.gestion)) if p.get("tipo") == "merge"]

    def _filas(self, buzon):
        return inbox.messages(str(self.root), buzon)

    def _pedido(self, **cambios):
        datos = {"id": "G-a", "tipo": "merge", "pr": PR, "quien": "PM-x",
                 "root": str(self.root), "head": HEAD, "sha": None,
                 "detalle": "candados sin autorización", "merge_auto": True}
        datos.update(cambios)
        return datos


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class CandadosOkReintentoTest(Base):
    # (a) 1
    def test_01_reintento_hereda_el_candados_ok_registrado(self):
        self._receipt(candados_ok="motivo M-1", candados_ok_head=HEAD,
                      pr_head=HEAD, linea="linea-x")
        with patch.object(dw_cierre, "_entry", return_value=self.entry):
            aprobaciones._mergear_encolado(str(self.root), None, PR, None)
        pedido = self._pedidos_merge()[-1]
        self.assertEqual(pedido["candados_ok"], "motivo M-1")

    # (a') 2
    def test_02_head_movido_no_hereda_y_recibo_previo_no_hereda(self):
        self._receipt(candados_ok="motivo M-1", candados_ok_head=HEAD,
                      pr_head=OTRO, linea="linea-x")
        with patch.object(dw_cierre, "_entry", return_value=self.entry):
            aprobaciones._mergear_encolado(str(self.root), None, PR, None)
        self.assertIsNone(self._pedidos_merge()[-1]["candados_ok"])
        self._receipt(candados_ok="motivo M-1", pr_head=HEAD, linea="linea-x")
        with patch.object(dw_cierre, "_entry", return_value=self.entry):
            aprobaciones._mergear_encolado(str(self.root), None, PR, None)
        self.assertIsNone(self._pedidos_merge()[-1]["candados_ok"])

    # (a'') 3
    def test_03_una_sola_lectura_y_una_sola_primitiva_en_los_dos_caminos(self):
        arbol = ast.parse((Path(__file__).resolve().parents[1]
                           / "worktree/approvals.py").read_text())
        # RUST-61: the bridge gathers receipts once in `candados_ok_vigente`
        # and the binary reads `candados_ok` there; no merge path reads the
        # key inline, and a single `request.candados` call site keeps the
        # one-read rule.
        lecturas = [n.lineno for n in ast.walk(arbol)
                    if isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute)
                    and n.func.attr == "get" and n.args
                    and isinstance(n.args[0], ast.Constant)
                    and n.args[0].value == "candados_ok"]
        self.assertEqual(lecturas, [], lecturas)
        sitios = [n.lineno for n in ast.walk(arbol)
                  if isinstance(n, ast.Constant) and n.value == "request.candados"]
        self.assertEqual(len(sitios), 1, sitios)
        spy = patch.object(gate_cola, "encolar", return_value={"id": "G-x"})
        with spy as encolar, patch.object(aprobaciones, "candados_ok_vigente",
                                          return_value="X"), \
             patch.object(aprobaciones, "_cumple", return_value=True), \
             patch.object(aprobaciones, "_ui_de_pr", return_value=True), \
             patch.object(inbox, "launch_records", return_value=[self.entry]), \
             patch.object(dw_cierre, "_entry", return_value=self.entry):
            aprobaciones.merge_si_cumple(str(self.root), PR, HEAD)
            aprobaciones._mergear_encolado(str(self.root), PID, PR, None)
        self.assertEqual([c.kwargs["candados_ok"] for c in encolar.call_args_list],
                         ["X", "X"])

    # (b) 4
    def test_04_revisar_ok_pasa_el_head_de_la_pr_no_el_del_dev(self):
        self._receipt(commit=HEAD, pr_head=OTRO)
        with patch.object(aprobaciones, "merge_si_cumple", return_value=None) as merge:
            dw_revision.revisar(str(self.root), PID, "ok", "", "PM-x")
        # MERGE-HEAD-DE-LA-PR: revisar ya no pasa sha; el head registrado (OTRO)
        # lo resuelve `registro.head_de_pr` dentro de `merge_si_cumple`.
        merge.assert_called_once_with(str(self.root), PR)
        self.assertNotIn(HEAD, merge.call_args.args)

    # (c) 5
    def test_05_rojo_sin_head_avisa_al_pm_y_al_rol_tecnico(self):
        pedido = self._pedido(head=None, sha=None)
        texto = aprobaciones.alarma_merge_rojo(str(self.root), pedido, "rojo",
                                                pedido["detalle"])
        self.assertIn("head sin fijar", texto)
        self.assertIn("mergear", texto)
        self.assertEqual(len(self._filas("PM-x")), 1)
        self.assertIn("{clase:tecnico}", self._filas("PM-x")[0].text)
        self.assertEqual(len(self._filas("claude")), 1)
        self.assertIn("{clase:autorizacion}", self._filas("claude")[0].text)
        self.assertIn("--candados-ok", self._filas("PM-x")[0].text)

    # (c') 6
    def test_06_error_no_de_candados_avisa_al_pm_y_al_estado_del_po(self):
        pedido = self._pedido(detalle="RuntimeError: boom inesperado")
        aprobaciones.alarma_merge_rojo(str(self.root), pedido, "error", pedido["detalle"])
        self.assertEqual(len(self._filas("PM-x")), 1)
        self.assertEqual(len(self._filas("claude")), 0)

    # (c'') 7
    def test_07_dos_rojos_iguales_dejan_una_fila_y_un_detalle_nuevo_otra(self):
        detalle = "candados sin autorización"
        aprobaciones.alarma_merge_rojo(
            str(self.root), self._pedido(id="G-a"), "rojo", detalle)
        aprobaciones.alarma_merge_rojo(
            str(self.root), self._pedido(id="G-b"), "rojo", detalle)
        self.assertEqual(len(self._filas("PM-x")), 1)
        self.assertEqual(len(self._filas("claude")), 1)
        self.assertEqual(sum(1 for m in self._filas("PM-x") if m.unread), 1)
        aprobaciones.alarma_merge_rojo(
            str(self.root), self._pedido(id="G-c"), "rojo", "otro motivo")
        self.assertEqual(len(self._filas("PM-x")), 2)
        aprobaciones.alarma_merge_rojo(
            str(self.root), self._pedido(id="G-d", head=OTRO), "rojo", detalle)
        self.assertEqual(len(self._filas("PM-x")), 3)

    # (c''') 8
    def test_08_con_reintento_pendiente_no_avisa(self):
        pedido = gate_cola.encolar(
            str(self.project), sha=HEAD, tipo="merge", pr=PR, root=str(self.root),
            db_path="", quien="PM-x", etapa="merge", head=HEAD,
            candados_ok=None, merge_auto=True)
        with gate_cola._bloqueo(str(self.gestion)):
            filas = gate_cola._leer(str(self.gestion))
            filas[0].update(estado="corriendo", dueno=99999999)
            gate_cola._escribir(str(self.gestion), filas)
        with patch("core.pid.pid_vivo", return_value=False), \
             patch.object(aprobaciones, "alarma_merge_rojo") as alarma, \
             patch.object(gate_cola, "_reintentar", return_value={"id": "G-nuevo"}):
            gate_cola.reclamar_huerfanos(str(self.gestion))
        alarma.assert_not_called()
        self.assertEqual(self._filas("PM-x"), [])
        self.assertEqual(self._filas("claude"), [])

    # 9
    def test_09_los_topes_no_suben(self):
        raiz = Path(__file__).resolve().parents[1]
        repo = raiz.parent
        rel = "scripts/gate/queue.py"
        self.assertLessEqual(frontera.lineas_de(repo, rel), frontera.tope_de(repo, rel))
        self.assertLessEqual(len((raiz / "frontera.txt").read_text().splitlines()),
                             frontera.tope_registro(repo))


if __name__ == "__main__":
    unittest.main()
