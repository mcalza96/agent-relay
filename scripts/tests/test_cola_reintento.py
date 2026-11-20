"""Candados COLA-REINTENTO (dueño vía claude M-691): reintento del merge tras push.

Tras el push de la cola, un fallo de `gh merge` dejaba el PR sin reintento ni
re-registro (caso real PR 114: la cola empujó el merge pero `gh merge` falló
con `Base branch was modified` y el recibo quedó con el head viejo). Chokepoint:
(a) `_cola` registra en el recibo el head empujado (lo gateado); reintentar
`mergear` es seguro. (b) `_merge_pr` reintenta con espera corta solo ante
`Base branch was modified`. Vale para PR de línea y por pedido (mismo
chokepoint).
"""
import json
import os
import sys
import unittest
from integracion import salta_en_rapido
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import dev_worktree as dw  # noqa: E402


@salta_en_rapido
class ColaReintentoTest(DevWorktreeFixture, unittest.TestCase):
    def atrasar_y_subir_rama(self, entry, head):
        """Main avanza sin conflicto y la rama del PR queda subida a origin."""
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza")
        self.git("push", "-q", "origin", "main")
        self.git("push", "-q", "origin", entry["branch"])
        self.pr_sha = head

    def test_fallo_base_branch_tras_push_segundo_mergear_pasa(self):
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        self.atrasar_y_subir_rama(e, sha)
        fallos, merges = {"n": 0}, []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                if fallos["n"] < 2:
                    fallos["n"] += 1
                    raise ValueError("gh pr merge 1: Base branch was modified")
                self.match = args[-2:]
                self.git("merge", "-q", "--ff-only", args[-1])
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")}
                               if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw, "sync_main"), \
                patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}), \
                patch("time.sleep") as dormir:
            with self.assertRaisesRegex(ValueError, "Base branch was modified"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
            self.assertEqual(fallos["n"], 2)  # intento + reintento con espera corta
            esperas = [c.args[0] for c in dormir.call_args_list]
            self.assertEqual(len(esperas), 1)
            self.assertLessEqual(esperas[0], 30)
            empujado = self.git("rev-parse", f"origin/{e['branch']}")
            self.assertNotEqual(empujado, sha)  # la cola sí empujó la fusión gateada
            recibo = json.loads(dw.receipt(str(self.root), e["id"]).read_text())
            self.assertEqual(recibo["pr_head"], empujado)  # (a) el recibo trae lo empujado
            self.pr_sha = empujado  # GitHub ya muestra lo empujado tras el push
            result = dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(merges), 1)  # el segundo mergear mergeó sin registrar-pr
        self.assertEqual(self.git("rev-parse", "main"), empujado)
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")

    def test_otro_error_de_gh_no_reintenta(self):
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        self.atrasar_y_subir_rama(e, sha)
        fallos, merges = {"n": 0}, []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                fallos["n"] += 1
                raise ValueError("gh pr merge 1: algo distinto falló")
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")}
                               if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw, "sync_main"), \
                patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}), \
                patch("time.sleep") as dormir:
            with self.assertRaisesRegex(ValueError, "algo distinto"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
            self.assertEqual(fallos["n"], 1)  # solo ante Base branch was modified
            dormir.assert_not_called()


if __name__ == "__main__":
    unittest.main()
