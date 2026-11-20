"""Candados MERGE-COLA (dueño M-306, vía claude): cola de merge en mergear.

El PR atrasado sin conflicto de texto entra: mergear fusiona main en una rama
temporal (merge, no rebase), gatea ESE árbol (caché scrum-gate-verde + tope) y si
está verde lo empuja a la rama del PR y mergea; lo probado es lo que entra. Con
conflicto no toca main ni la rama y devuelve al PM (reubicar / linea
sincronizar). Si el merge rompe el gate, queda rojo sin mergear. El cuarto test
es de cableado con mocks (declarado): _rojo_sin_fix y _candados_borrados corren
sobre el diff original del PR, no sobre el merge.
"""
import json
import os
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import dev_worktree as dw  # noqa: E402


@salta_en_rapido
class MergeColaTest(DevWorktreeFixture, unittest.TestCase):
    def mergea_con_rama_en_origin(self, entry, head):
        """mergear de pedido con la rama del PR subida a origin y merge simulado.

        El merge simulado fusiona el head que --match-head-commit trae (la fusión
        empujada por la cola), como GitHub: main queda en ese árbol.
        """
        self.git("push", "-q", "origin", entry["branch"])
        self.pr_sha = head
        merges = []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                self.match = args[-2:]
                self.git("merge", "-q", "--ff-only", args[-1])
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")}
                               if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw, "sync_main"):
            result = dw.mergear(str(self.root), entry["id"], None, str(self.database))
        return result, merges

    def entregar_atrasar(self, contenido_main, nombre="ajeno.txt"):
        """Entrega verde + main que avanza sin conflicto. Devuelve (entry, head, main)."""
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        (self.project / nombre).write_text(contenido_main)
        self.git("add", nombre)
        self.git("commit", "-qm", "main avanza")
        self.git("push", "-q", "origin", "main")
        return e, sha, self.git("rev-parse", "main")

    def test_atrasado_sin_conflicto_entra_gateado(self):
        e, sha, _ = self.entregar_atrasar("ajeno\n")
        result, merges = self.mergea_con_rama_en_origin(e, sha)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(merges), 1)
        empujado = self.match[1]
        self.assertEqual(self.match[0], "--match-head-commit")
        self.assertEqual(self.git("rev-parse", "main"), empujado)  # main quedó en lo probado
        self.assertNotEqual(empujado, sha)  # hubo fusión real, no fast-forward del head viejo
        self.assertEqual(self.git("rev-parse", f"origin/{e['branch']}"), empujado)  # se empujó a la rama
        corridas = (self.base / "gate.log").read_text().split()
        self.assertEqual(corridas, [sha, empujado])  # registrar-pr gateó el head; la cola, el fusionado
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")  # temporal retirada
        self.assertFalse(Path(e["directory"]).exists())
        self.assertIn("ajeno\n", (self.project / "ajeno.txt").read_text())
        self.assertIn("entrega\n", (self.project / "resultado.txt").read_text())

    def test_con_conflicto_no_toca_main_ni_rama(self):
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        (self.project / "resultado.txt").write_text("main\n")
        self.git("add", "resultado.txt")
        self.git("commit", "-qm", "main toca lo mismo")
        self.git("push", "-q", "origin", "main")
        main_antes = self.git("rev-parse", "main")
        self.git("push", "-q", "origin", e["branch"])
        self.pr_sha = sha
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), "")[1] if args[:2] == ("pr", "merge") \
            else json.dumps({"state": "MERGED" if merges else "OPEN",
                             "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})
        with patch.object(dw, "sync_main"):
            with self.assertRaisesRegex(ValueError, "conflictos de texto") as ctx:
                dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertIn("reubicar", str(ctx.exception))
        self.assertIn("linea sincronizar", str(ctx.exception))
        self.assertEqual(merges, [])
        self.assertEqual(self.git("rev-parse", "main"), main_antes)
        self.assertEqual(self.git("rev-parse", e["branch"]), sha)
        self.assertEqual(self.git("rev-parse", f"origin/{e['branch']}"), sha)
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")

    def test_merge_que_rompe_queda_rojo_sin_mergear(self):
        e, sha, _ = self.entregar_atrasar("ajeno\n")
        (self.base / "gate-red").touch()  # el gate pasa en el head y falla en el fusionado
        self.git("push", "-q", "origin", e["branch"])
        self.pr_sha = sha
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), "")[1] if args[:2] == ("pr", "merge") \
            else json.dumps({"state": "MERGED" if merges else "OPEN",
                             "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})
        main_antes = self.git("rev-parse", "main")
        with patch.object(dw, "sync_main"):
            with self.assertRaisesRegex(ValueError, "gate rojo sobre el árbol fusionado"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertEqual(merges, [])
        self.assertEqual(self.git("rev-parse", "main"), main_antes)
        self.assertEqual(self.git("rev-parse", f"origin/{e['branch']}"), sha)  # no se empujó
        corridas = (self.base / "gate.log").read_text().split()
        self.assertEqual(len(corridas), 2)
        self.assertEqual(corridas[0], sha)
        self.assertNotEqual(corridas[1], sha)  # el gate corrió sobre el fusionado y lo rechazó
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")
        (self.base / "gate-red").unlink()

    def test_atrasado_con_asercion_nueva_en_main_entra_sin_candados_ok(self):
        """M-508: main agrega una aserción en un test que el PR no toca; el PR
        atrasado entra sin --candados-ok y ambas comprobaciones usan el
        merge-base (no la punta de main)."""
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        (self.project / "test_ajeno.py").write_text("def test_x():\n    assert True\n")
        self.git("add", "test_ajeno.py")
        self.git("commit", "-qm", "main agrega aserción en un test que el PR no toca")
        self.git("push", "-q", "origin", "main")
        main = self.git("rev-parse", "main")
        base = self.git("merge-base", main, sha)
        self.assertNotEqual(base, main)  # main avanzó: el test discrimina
        vistos = {}
        real_rojo, real_candados = dw._rojo_sin_fix, dw._candados_borrados

        def registra_rojo(project, b, h, **kw):
            vistos["rojo"] = (b, h)
            return real_rojo(project, b, h)

        def registra_candados(project, b, h, motivo):
            vistos["candados"] = (b, h, motivo)
            return real_candados(project, b, h, motivo)
        with patch.object(dw, "_rojo_sin_fix", side_effect=registra_rojo), \
                patch.object(dw, "_candados_borrados", side_effect=registra_candados), \
                patch.dict(os.environ, {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}):
            result, merges = self.mergea_con_rama_en_origin(e, sha)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(merges), 1)
        self.assertEqual(vistos["candados"][:2], (base, sha))
        self.assertEqual(vistos["rojo"], (base, sha))

    def test_cola_trae_head_no_local_con_fetch_del_pr(self):
        """_cola reusa el fallback de _al_dia: si el head no está local, trae pull/N/head."""
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        falso = "f" * 40
        llamadas = []
        real_git = dw.git

        def espia(repo, *args):
            llamadas.append(args)
            return real_git(repo, *args)
        with patch.object(dw, "git", side_effect=espia):
            with self.assertRaisesRegex(ValueError, "pull/1/head"):
                dw._cola(str(self.project), 1, falso)
        self.assertIn(("fetch", "origin", "pull/1/head"), llamadas)

    def test_rojo_y_candados_corren_sobre_el_diff_original(self):
        """Cableado con mocks (declarado): el gate del fusionado es real; _rojo_sin_fix y
        _candados_borrados se observan con mocks para afirmar base y head exactos
        (M-508: la base es el merge-base, no la punta de main)."""
        e, sha, main = self.entregar_atrasar("ajeno\n")
        base = self.git("merge-base", main, sha)
        vistos = {}

        def registra_rojo(project, base, head, **kw):
            vistos["rojo"] = (base, head)

        def registra_candados(project, base, head, motivo):
            vistos["candados"] = (base, head, motivo)
            return None
        with patch.object(dw, "_rojo_sin_fix", side_effect=registra_rojo), \
                patch.object(dw, "_candados_borrados", side_effect=registra_candados):
            result, _ = self.mergea_con_rama_en_origin(e, sha)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(vistos["rojo"], (base, sha))  # diff original, no el merge
        self.assertEqual(vistos["candados"][:2], (base, sha))
        self.assertNotEqual(self.match[1], sha)  # el mergeado difiere del head observado


if __name__ == "__main__":
    unittest.main()
