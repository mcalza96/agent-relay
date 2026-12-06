"""MERGE-AUTO · candados del merge con la última firma y de la decisión UI (fail closed).

Todo con dobles (protocolo-tests M-49): ni git ni gh ni suites reales. Reales
son `aprobar`, `exigir`, `politica`, `mergear`, `_merge_pr` y el registro en
`gates.jsonl`/`aprobaciones.jsonl`.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MERGE-AUTO--candado--1"


@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class MergeAutoTest(unittest.TestCase):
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
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        # GATE-PROCESO-POR-PEDIDO: los dobles del gate viven en este proceso.
        # RUST-41 R6: el cupo lo sirve `relay gate`; estos candados prueban
        # el flujo de firmas, no la regla (Rust `carril.rs`): el seam se dobla
        # con el primero encolado, sin procesos. `despertar` es el nombre que
        # usa `encolar`; `_despertar`, el alias vecino.
        def _primero(pedidos, conc, carril, clave=None):
            ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                               key=clave or (lambda p: p.get("seq", 0)))
            return ordenados[0] if ordenados else None
        for parche in (patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p)),
                       patch.object(gate_cola, "despertar", lambda g: None),
                       patch.object(gate_cola, "_despertar", lambda g: None),
                       patch.object(frontera, "cupo_carril", return_value=1),
                       patch.object(frontera, "reclamo_carril", side_effect=_primero)):
            parche.start()
            self.addCleanup(parche.stop)
        self.sha, self.otro = "a" * 40, "b" * 40
        self.g, self.main, self.nuevo = "c" * 40, "d" * 40, "e" * 40
        self.tree = "f" * 40
        self.directorio = str(base / ".scrum-worktrees" / "app" / PID)
        self._lanzamiento()
        # Default del candado: `--sin-preview` explícito. Los tests que prueban
        # UI deben escribir el recibo sin la clave `preview` a propósito.
        self._receipt(preview=None)

    def _lanzamiento(self):
        fila = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                "base": "0" * 40, "gestion": str(self.gestion),
                "directory": self.directorio, "session": "ses-candado"}
        (self.root / ".lanzar" / "log").write_text(json.dumps(fila) + "\n", encoding="utf-8")

    def _receipt(self, *, preview="__ausente__", linea=None, head=None):
        datos = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                 "base": "0" * 40, "gestion": str(self.gestion),
                 "directory": self.directorio, "session": "ses-candado",
                 "pr": PR, "pr_head": head or self.sha, "status": "delivered",
                 "rojo": {"head": head or self.sha}}
        if preview != "__ausente__":
            datos["preview"] = preview
        if linea is not None:
            datos["linea"] = linea
        (self.root / ".lanzar" / f"{PID}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        worktree_fixture.revisar_ok(self.root, PID, head or self.sha)
        return datos

    def _firma(self, por, sha=None):
        ruta = self.gestion / ".sesiones" / "aprobaciones.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps({"pr": PR, "sha": sha or self.sha, "por": por}) + "\n")

    def _firmar(self, buzon, sha=None):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, sha or self.sha)

    def _entry_doble(self, root, pedido):
        return {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                "base": "0" * 40, "gestion": str(self.gestion),
                "directory": self.directorio, "session": "ses-candado",
                "pm": "PM-x", "ticket": "MERGE-AUTO"}

    def _filas(self):
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        return [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]

    def _pedidos_merge(self):
        return [p for p in gate_cola._leer(str(self.gestion)) if p.get("tipo") == "merge"]

    def _worker(self):
        """El drenador en este proceso: `_correr_hijo` ya está doblado en setUp."""
        return gate_cola.avanzar(str(self.gestion))

    # 1 · última firma -------------------------------------------------------
    def test_ultima_firma_encola_y_las_anteriores_no(self):
        # MERGE-EN-COLA: `aprobar` no corre suite ni merge; el worker completa.
        self._receipt(preview={"pid": 1, "port": 3000, "sha": self.sha})
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as mergear:
            self._firmar("PO")
            self.assertEqual(mergear.call_count, 0)
            self.assertEqual(self._pedidos_merge(), [])
            fila = self._firmar("claude")
        pedidos = self._pedidos_merge()
        self.assertEqual(len(pedidos), 1)
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        self.assertEqual(fila["merge_auto"]["gate_pedido"], pedidos[0]["id"])
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as mergear:
            self._worker()
        mergear.assert_called_once()
        args, kw = mergear.call_args
        self.assertEqual(args[:3], (str(self.root), PID, PR))
        self.assertEqual(kw["head"], self.sha)
        self.assertTrue(kw["merge_auto"])
        firmas = (self.gestion / ".sesiones" / "aprobaciones.jsonl").read_text().splitlines()
        self.assertEqual([json.loads(f)["por"] for f in firmas], ["po", "tecnica"])

    def test_una_firma_repetida_no_vuelve_a_mergear(self):
        self._firma("po")
        self._firma("tecnica")
        # Caso real tras el merge: el `mergear` llama a `close`, que deja la
        # entrega en `closed`; `_pedidos_de_pr` ya no la lista y la guarda
        # frena la firma repetida (contrato opción (a) M-3282).
        ruta = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(ruta.read_text(encoding="utf-8"))
        datos["status"] = "closed"
        ruta.write_text(json.dumps(datos), encoding="utf-8")
        with patch.object(dw_cierre, "mergear", return_value={}) as mergear:
            self._firmar("claude")
            self.assertEqual(self._pedidos_merge(), [])
            self._worker()
        mergear.assert_not_called()

    def test_mergear_por_firma_cierra_la_linea_en_el_mismo_comando(self):
        self._receipt(linea="linea-x")
        self._firma("tecnica")
        con_linea = lambda root, pid: {**self._entry_doble(root, pid), "linea": "linea-x"}
        with patch.object(dw_cierre, "_entry", side_effect=con_linea), \
             patch.object(dw_cierre, "_merge_pr", return_value=self.nuevo), \
             patch.object(dw_cierre, "close_line", return_value={
                 "cerrados": [PID], "sin_integrar": []}) as cerrar, \
             patch.object(inbox, "send", return_value="M-1"):
            resultado = dw_cierre.mergear(str(self.root), None, PR, ":memory:",
                                          head=self.sha, merge_auto=True)
        cerrar.assert_called_once()
        self.assertEqual(cerrar.call_args[0][1], "linea-x")
        self.assertEqual(resultado["cerrados"], [PID])

    # 2 · política por dato del PR ------------------------------------------
    def test_sin_ui_exige_solo_tecnica_y_no_pide_preview(self):
        self.assertEqual(aprobaciones.politica(str(self.project), ui=False), ["tecnica"])
        self.assertEqual(aprobaciones.politica(str(self.project), ui=True), ["po", "tecnica"])
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as mergear:
            fila = self._firmar("claude")
            self._worker()
            mergear.assert_called_once()
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        with self.assertRaisesRegex(ValueError, "no exigida"):
            self._firmar("PO")

    def test_preview_ausente_falla_cerrado_y_solo_tecnica_no_mergea(self):
        self._receipt()  # sin clave `preview`: estado de toda PR con UI
        with patch.object(dw_cierre, "mergear") as mergear:
            self._firmar("claude")
        mergear.assert_not_called()
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po"):
            aprobaciones.exigir(str(self.project), str(self.root), PR, self.sha)

    def test_sin_preview_registrado_con_tecnica_mergea(self):
        self._receipt(preview=None)  # --sin-preview: clave presente en null
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as mergear:
            fila = self._firmar("claude")
            self._worker()
            mergear.assert_called_once()
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")

    def test_preview_real_con_tecnica_sin_po_no_mergea(self):
        self._receipt(preview={"pid": 9, "port": 3111, "sha": self.sha})
        with patch.object(dw_cierre, "mergear") as mergear:
            self._firmar("claude")
        mergear.assert_not_called()
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po"):
            aprobaciones.exigir(str(self.project), str(self.root), PR, self.sha)

    def test_mergear_sin_preview_no_rechaza_en_modo_auto(self):
        with patch.object(dw_cierre, "_entry", side_effect=self._entry_doble), \
             patch.object(dw_cierre, "_merge_pr", return_value=self.nuevo) as merge_pr, \
             patch.object(dw_cierre, "close", return_value={"status": "closed"}) as close, \
             patch.object(inbox, "send", return_value="M-1"):
            dw_cierre.mergear(str(self.root), PID, PR, ":memory:",
                              head=self.sha, merge_auto=True)
        merge_pr.assert_called_once()
        close.assert_called_once()
        self.assertTrue(merge_pr.call_args.kwargs["merge_auto"])

    def test_con_preview_real_vuelve_a_exigir_po(self):
        self._receipt(preview={"pid": 1, "port": 3000, "sha": self.sha})
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as mergear:
            self._firmar("claude")
            mergear.assert_not_called()  # falta la PO: ni siquiera se encola
            self.assertEqual(self._pedidos_merge(), [])
            self._firmar("PO")
            self._worker()
            mergear.assert_called_once()

    # 3/5/6 · fila de merge y medición ----------------------------------------
    def _dobles_merge(self, **Overrides):
        """La fila doblada (FILA-MERGE-ARBOL-EXACTO): el gate y el push de F son los puntos observables."""
        empujes = []
        parches = [
            patch.object(dw_cierre, "git", side_effect=lambda repo, *a: self.nuevo),
            patch.object(dw_cierre, "_traer_revision", return_value=None),
            patch.object(dw_cierre, "_candados_borrados", return_value=None),
            patch.object(dw_cierre, "_exigir_frontera", return_value=None),
            patch.object(dw_cierre.pr_mergeada, "_vista_pr",
                         return_value={"state": "OPEN", "headRefOid": self.sha}),
            patch.object(dw_cierre.fila_merge, "candado", return_value=contextlib.nullcontext()),
            patch.object(dw_cierre.fila_merge, "traer_main", return_value=self.main),
            patch.object(dw_cierre.fila_merge, "fusion", return_value=self.nuevo),
            patch.object(dw_cierre.fila_merge, "empujar",
                         side_effect=lambda project, f, main: empujes.append(f)),
            patch.object(dw_cierre.fila_merge, "confirmar"),
            patch.object(dw_cierre, "_actualizar_skill_instalada", return_value=self.nuevo),
            patch.object(dw_gate, "gate", side_effect=AssertionError("omitido: sin suite")),
            # SUITE-AL-MERGEAR: la completa se pide en la fila, sobre F.
            patch.object(dw_cierre, "gate", side_effect=lambda proyecto, commit, **k: commit),
        ]
        parches += [patch.object(dw_cierre, k, v) for k, v in Overrides.items()]
        return parches, empujes

    def test_merge_empuja_f_y_deja_total_s_real(self):
        self._firma("tecnica")
        parches, empujes = self._dobles_merge(_exigir_aprobacion=lambda *_a: [])
        with contextlib.ExitStack() as pila, \
             patch.object(dw_cierre, "close", return_value={"status": "closed"}), \
             patch.object(inbox, "send", return_value="M-1"):
            for parche in parches:
                pila.enter_context(parche)
            pila.enter_context(patch.object(dw_cierre, "_entry", side_effect=self._entry_doble))
            dw_cierre.mergear(str(self.root), PID, PR, ":memory:",
                              head=self.sha, merge_auto=True)
        self.assertEqual(empujes, [self.nuevo])
        total = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(total), 1)
        self.assertEqual((total[0]["resultado"], total[0]["motivo"]), ("ok", "arbol-exacto"))
        print(json.dumps(total[0], ensure_ascii=False))
        self.assertGreater(total[0]["total_s"], 0)
        self.assertTrue(total[0]["etapas"])

    # 4 · firma sobre otro delta --------------------------------------------
    def test_firma_sobre_otro_sha_con_delta_distinto_no_dispara_el_merge(self):
        self._receipt(preview={"pid": 1, "port": 3000, "sha": self.sha})
        with patch.object(dw_cierre, "mergear") as mergear:
            self._firmar("claude", sha=self.otro)
        mergear.assert_not_called()
        ruta = (self.gestion / ".sesiones" / "aprobaciones.jsonl").read_text()
        self.assertEqual(json.loads(ruta)["sha"], self.otro)

    # 1 · bloqueo ------------------------------------------------------------
    def test_merge_fallido_en_worker_deja_firma_y_aviso_al_pm_de_la_linea(self):
        # MERGE-EN-COLA: el bloqueo y su aviso los produce el worker, no `aprobar`.
        enviados = []
        with patch.object(dw_cierre, "mergear", side_effect=ValueError("gh murió")), \
             patch.object(inbox, "send", side_effect=lambda r, to, fr, txt: enviados.append((to, txt)) or "M-1"):
            fila = self._firmar("claude")
            self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
            self.assertEqual(self._worker(), [(fila["merge_auto"]["gate_pedido"], "rojo")])
        # RUTEO-POR-CLASE: el PM de la línea corrige el gate; los firmantes ya no lo reciben.
        self.assertEqual([to for to, _ in enviados], ["claude"])
        # Sin PM resoluble el rojo va por al-dueño (RUTEO-POR-CLASE, candado 8).
        self.assertTrue(all(("[bloqueo]" in txt or "[al-dueño]" in txt)
                            for _, txt in enviados))
        firmas = (self.gestion / ".sesiones" / "aprobaciones.jsonl").read_text().splitlines()
        self.assertEqual(len(firmas), 1)


if __name__ == "__main__":
    unittest.main()
