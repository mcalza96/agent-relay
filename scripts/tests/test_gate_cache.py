"""Candado GATE-CACHE (dueño, vía claude M-266): registrar-pr corre el gate sobre el head
exacto y en rojo no registra; mergear reutiliza el verde por árbol (caché scrum-gate-verde):
mismo árbol = sin re-correr; head cambiado = gate de nuevo. QTEST-2 sigue sin caché."""
import json
import os
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import worktree_fixture  # noqa: E402
import _junit_falso  # noqa: E402
from dw import cierre as dw_cierre, entrega as dw_entrega, gate as dw_gate, lineas as dw_lineas, nucleo as dw_nucleo, preview as dw_preview  # noqa: E402


@salta_en_rapido
class GateCacheTest(DevWorktreeFixture, unittest.TestCase):
    def corridas(self):
        """Cuántas veces corrió de verdad el gate: cada corrida del script suma una línea."""
        log = self.base / "gate.log"
        return log.read_text().split() if log.exists() else []

    def mergea(self, entry):
        """mergear con el merge de GitHub simulado en local, como los tests de dev_worktree."""
        merges = []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                self.git("merge", "--ff-only", entry["branch"])
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")}
                               if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw_cierre, "sync_main"):
            return dw_cierre.mergear(str(self.root), None, 1, str(self.database))

    def abrir_linea(self, name="repost"):
        return dw_lineas.open_line(str(self.root), name, "PM-test", str(self.project))

    def entregar_en_linea(self, request, name="repost", text=None):
        e = self.launch(request, linea=name)
        sha = self.commit(e, text or request)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        return e, sha

    def test_registrar_pr_en_rojo_no_registra(self):
        """Defecto real: un head rojo no queda registrado; el aviso dice cómo re-verificar."""
        e = self.launch()
        sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        (self.base / "gate-red").touch()
        path = dw_nucleo.receipt(str(self.root), e["id"])
        with self.assertRaisesRegex(ValueError, "no registra.*gate en rojo.*vuelve a registrar"):
            self.register_pr(e, sha)
        self.assertNotIn("pr", json.loads(path.read_text()))
        self.assertEqual(self.corridas(), [sha])  # el gate sí corrió, y rechazó
        (self.base / "gate-red").unlink()
        self.assertEqual(self.register_pr(e, sha)["pr_head"], sha)
        self.assertEqual(self.corridas(), [sha, sha])

    def test_mergear_no_repite_gate_si_el_arbol_paso_en_registrar_pr(self):
        e = self.launch()
        sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        worktree_fixture.revisar_ok(str(self.root), e['id'], sha)
        self.register_pr(e, sha)
        self.assertEqual(self.corridas(), [sha])
        dw_preview.register_preview(str(self.root), e["id"], 1, None, None, None, None)
        self.assertEqual(self.mergea(e)["status"], "closed")
        self.assertEqual(self.corridas(), [sha])  # mergear y cerrar reutilizaron el verde

    def test_head_cambiado_corre_gate_de_nuevo(self):
        """El paso de gate de mergear (_al_dia) corre el gate si el head cambió; si el árbol
        ya está verde, reutiliza la caché."""
        e = self.launch()
        sha1 = self.commit(e)
        dw_entrega.deliver(str(self.root), e["id"], sha1, e["directory"])
        self.register_pr(e, sha1)
        self.assertEqual(self.corridas(), [sha1])
        sha2 = self.commit(e, "segunda")
        dw_cierre._al_dia(str(self.project), 1, sha2)
        self.assertEqual(self.corridas(), [sha1, sha2])
        dw_cierre._al_dia(str(self.project), 1, sha2)
        self.assertEqual(self.corridas(), [sha1, sha2])

    def test_registrar_pr_por_linea_corre_el_gate_una_vez(self):
        self.abrir_linea()
        e1, _ = self.entregar_en_linea("T-1--PM-test--001")
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        e2 = self.launch("T-2--PM-test--002", linea="repost")
        dw_entrega.deliver(str(self.root), e2["id"], self.commit(e2, "otro"), e2["directory"])
        dw_lineas.integrate(str(self.root), e2["id"], str(self.database))
        head = self.git("rev-parse", "pm/repost")
        self.register_pr(e1, head, branch="pm/repost", linea=True)
        self.register_pr(e2, head, branch="pm/repost", linea=True)
        self.assertEqual(self.corridas(), [head])  # un árbol, una corrida

    def test_rojo_por_par_base_head_usa_cache(self):
        """ROJO-EN-REGISTRO: el rojo acotado corre una vez por par (base, head);
        el segundo registro del mismo par hace 0 corridas. El gate sí cachea por árbol."""
        e = self.launch()
        (Path(e["directory"]) / "src.py").write_text("def f(): return 2\n")
        (Path(e["directory"]) / "test_det.py").write_text(
            "import unittest, src\nclass T(unittest.TestCase):\n"
            "    def test_f(self): self.assertEqual(src.f(), 2)\n")
        self.git("add", "src.py", "test_det.py", repo=e["directory"])
        self.git("commit", "-qm", "fix con test que lo detecta", repo=e["directory"])
        head = self.git("rev-parse", "HEAD", repo=e["directory"])
        conteo = self.base / "conteo-gate.log"
        with open(self.project / ".scrum.toml", "a", encoding="utf-8") as f:
            f.write(f'gate = \'{_junit_falso.comando()}; echo corrido >> "$CONTEO"; '
                    'python3 -m unittest -q >/dev/null 2>&1\'\n')
        with patch.dict(os.environ, {"CONTEO": str(conteo),
                                     "VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}):
            dw_gate._rojo_sin_fix(str(self.project), e["base"], head)
            dw_gate._rojo_sin_fix(str(self.project), e["base"], head)
            filas = [json.loads(linea) for linea in
                     (self.root.parent / ".sesiones" / "gates.jsonl").read_text().splitlines()
                     if json.loads(linea).get("etapa") == "rojo-sin-fix"]
            # ROJO-REUSO: el segundo par igual no re-corre pero deja fila auditable (exacta).
            self.assertEqual([(f["resultado"], f["cache"]) for f in filas],
                             [("rojo", None), ("rojo", "exacta")])
            dw_gate.gate(str(self.project), head)  # el gate sí cachea por árbol
            dw_gate.gate(str(self.project), head)
            self.assertEqual(conteo.read_text().split(), ["corrido"])


if __name__ == "__main__":
    unittest.main()
