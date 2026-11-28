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

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw import aprobaciones  # noqa: E402
from dw import cierre as dw_cierre  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
import gate_cola  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402
import worktree_fixture  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MERGE-AUTO--candado--1"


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
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        # GATE-PROCESO-POR-PEDIDO: los dobles del gate viven en este proceso.
        for parche in (patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p)),
                       patch.object(gate_cola, "_despertar", lambda g: None)):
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

    # 3/5/6 · regate y medición ----------------------------------------------
    def _dobles_merge(self, **Overrides):
        def git_doble(repo, *args):
            a = list(args)
            if a[0] == "fetch":
                return ""
            if a == ["rev-parse", "refs/remotes/origin/main"]:
                return self.nuevo
            if a and a[0] == "rev-parse" and a[1].endswith("^{commit}"):
                return a[1][:-9]
            if a and a[0] == "rev-parse" and a[1].endswith("^{tree}"):
                return self.tree
            raise AssertionError(f"git inesperado: {a!r}")

        def gh_doble(repo, *args):
            if args[:2] == ("pr", "merge"):
                merges.append(args)
                return ""
            if args[:2] == ("pr", "view"):
                return json.dumps({"state": "MERGED", "mergeCommit": {"oid": self.nuevo}}
                                  if merges else {"state": "OPEN", "mergeCommit": None})
            raise AssertionError(f"gh inesperado: {args!r}")

        merges = []
        parches = [
            patch.object(dw_cierre, "git", side_effect=git_doble),
            patch.object(dw_cierre, "_ancestor", return_value=False),
            patch.object(dw_cierre, "_previa_fusion", return_value=(True, 0.0, [])),
            patch.object(dw_cierre, "_traer_revision", return_value=None),
            patch.object(dw_cierre, "_candados_borrados", return_value=None),
            patch.object(dw_cierre, "_candados_globales_fusion", return_value=None),
            patch.object(pr_watch, "_gh", side_effect=gh_doble),
            patch.object(dw_cierre, "_actualizar_skill_instalada", return_value=self.nuevo),
            patch.object(dw_gate, "gate", side_effect=AssertionError("omitido: sin suite")),
            # SUITE-AL-MERGEAR: la completa se pide en el chokepoint de merge.
            patch.object(dw_cierre, "gate", return_value=self.sha),
        ]
        parches += [patch.object(dw_cierre, k, v) for k, v in Overrides.items()]
        return parches, merges

    def test_main_avanza_sin_solape_mergea_sin_gate_y_total_s_real(self):
        self._firma("tecnica")
        _, merges = None, None
        parches, merges = self._dobles_merge(
            _via_sin_regate=lambda *_a: (True, self.g, ""),
            _exigir_aprobacion=lambda *_a: [])
        with contextlib.ExitStack() as pila, \
             patch.object(dw_cierre, "close", return_value={"status": "closed"}), \
             patch.object(inbox, "send", return_value="M-1"):
            for parche in parches:
                pila.enter_context(parche)
            pila.enter_context(patch.object(dw_cierre, "_entry", side_effect=self._entry_doble))
            dw_cierre.mergear(str(self.root), PID, PR, ":memory:",
                              head=self.sha, merge_auto=True)
        self.assertEqual(len(merges), 1)
        total = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(total), 1)
        self.assertEqual((total[0]["resultado"], total[0]["regate"]), ("ok", "omitido"))
        print(json.dumps(total[0], ensure_ascii=False))
        self.assertGreater(total[0]["total_s"], 0)
        self.assertTrue(total[0]["etapas"])

    def test_main_avanza_con_solape_corre_gate_incremental(self):
        self._firma("tecnica")
        con_solape = lambda *_a: (False, "solapamiento", "comun.txt")
        parches, merges = self._dobles_merge(
            _via_sin_regate=con_solape,
            _gate_base_de=lambda *_a: self.g,
            _gate_regate=lambda *a, **kw: regates.append({"args": a, "kw": kw}),
            _exigir_aprobacion=lambda *_a: [])
        regates = []
        with contextlib.ExitStack() as pila, \
             patch.object(dw_cierre, "close", return_value={"status": "closed"}), \
             patch.object(inbox, "send", return_value="M-1"):
            for parche in parches:
                pila.enter_context(parche)
            pila.enter_context(patch.object(dw_cierre, "_entry", side_effect=self._entry_doble))
            resultado = dw_cierre.mergear(str(self.root), PID, PR, ":memory:",
                                          head=self.sha, merge_auto=True)
            # GATE-COLA: el regate se encola; el worker lo completa y mergear
            # retoma el cierre (el merge ya quedó hecho: no relanza).
            self.assertEqual(resultado["status"], "gate-encolado")
            hechos = gate_cola.avanzar(str(self.gestion))
            self.assertEqual(hechos, [(resultado["gate_pedido"], "ok")])
            dw_cierre.mergear(str(self.root), PID, PR, ":memory:",
                              head=self.sha, merge_auto=True)
        self.assertEqual(len(regates), 1)
        self.assertEqual(regates[0]["args"][5], "solapamiento")
        self.assertEqual(len(merges), 1)
        total = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        print(json.dumps(total[0], ensure_ascii=False))
        self.assertEqual((total[0]["regate"], total[0]["motivo"]),
                         ("requerido", "solapamiento"))
        self.assertGreater(total[0]["total_s"], 0)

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
