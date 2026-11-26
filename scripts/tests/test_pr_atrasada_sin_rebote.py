"""PR-ATRASADA-SIN-REBOTE · un solo camino con solape en `_merge_pr`.

El `mergear` manual se comporta como el automático: con main avanzado y
solape o COMPARTIDOS (sin conflicto de texto) corre `_gate_regate`
incremental y sigue; el conflicto de texto sigue rechazando sin tocar main.
`merge_auto` ya no decide el solape (queda solo para la exigencia de
preview). Todo con dobles (protocolo-tests M-49): ni git ni gh ni suites
reales. Reales son `_merge_pr` y el registro en `gates.jsonl`.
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
from dw import cierre as dw_cierre  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
import pr_watch  # noqa: E402


class PrAtrasadaSinReboteTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest"\nmerge_autoriza = ["po"]\n'
            % self.gestion)
        self.sha, self.g, self.main, self.nuevo = "a" * 40, "b" * 40, "c" * 40, "d" * 40

    def _filas(self):
        import gestion
        gem = Path(gestion.raiz_gestion(self.project)) / ".sesiones" / "gates.jsonl"
        return [json.loads(l) for l in gem.read_text(encoding="utf-8").splitlines()]

    def _dobles(self, previa, via, regate=None):
        merges = []

        def git_doble(repo, *args):
            a = list(args)
            if a[0] == "fetch":
                return ""
            if a == ["rev-parse", "refs/remotes/origin/main"]:
                return self.nuevo if merges else self.main
            if a and a[0] == "rev-parse" and a[1].endswith("^{commit}"):
                return a[1][:-9]
            raise AssertionError(f"git inesperado: {a!r}")

        def gh_doble(repo, *args):
            if args[:2] == ("pr", "merge"):
                merges.append(args)
                return ""
            if args[:2] == ("pr", "view"):
                if merges:
                    return json.dumps({"state": "MERGED", "mergeCommit": {"oid": self.nuevo}})
                return json.dumps({"state": "OPEN", "mergeCommit": None})
            raise AssertionError(f"gh inesperado: {args!r}")

        parches = [
            patch.object(dw_cierre, "git", side_effect=git_doble),
            patch.object(dw_cierre, "_ancestor", return_value=False),
            patch.object(dw_cierre, "_previa_fusion", return_value=previa),
            patch.object(dw_cierre, "_traer_revision", return_value=None),
            patch.object(dw_cierre, "_via_sin_regate", return_value=via),
            patch.object(dw_cierre, "_exigir_aprobacion", return_value=[]),
            patch.object(dw_cierre, "_gate_base_de", return_value=self.g),
            patch.object(dw_cierre, "_candados_borrados", return_value=None),
            patch.object(dw_cierre, "_candados_globales_fusion", return_value=None),
            patch.object(pr_watch, "_gh", side_effect=gh_doble),
            patch.object(dw_cierre, "_actualizar_skill_instalada"),
            patch.object(dw_gate, "gate", side_effect=AssertionError("sin suite completa")),
            # SUITE-AL-MERGEAR: la completa la pide mergear (aquí doblada).
            patch.object(dw_cierre, "gate", return_value=self.sha),
        ]
        if regate is not None:
            parches.append(patch.object(dw_cierre, "_gate_regate", side_effect=regate))
        return parches, merges

    def _mergear_manual(self, parches):
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            # GATE-COLA: con solape el PM encola el regate y el worker lo
            # completa en linea con `_pedido`; este es ese camino, con dobles.
            return dw_cierre._merge_pr(self.project, 1, lambda: self.sha,
                                       ticket="T-1",
                                       post_merge={"root": "r", "pm": "PM-x"},
                                       _pedido={"espera_s": 0.0})

    def test_manual_con_solape_corre_regate_y_mergea(self):
        # Candado 1 (era rojo sin el fix: «re-registra: main avanzó»): PR
        # atrasada con solape y sin conflicto mergea por el camino manual,
        # con una fila de regate incremental.
        regates = []
        parches, merges = self._dobles(
            previa=(True, 0.0, []),
            via=(False, "solapamiento", "comun.txt"),
            regate=lambda *a, **kw: regates.append((a, kw)) or self.sha)
        sha = self._mergear_manual(parches)
        self.assertEqual(sha, self.nuevo)
        self.assertEqual(len(merges), 1)
        self.assertEqual(len(regates), 1)
        self.assertEqual(regates[0][0][5], "solapamiento")
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"], totales[0]["regate"]),
                         ("ok", "solapamiento", "requerido"))

    def test_manual_con_compartidos_corre_regate_y_mergea(self):
        # Candado 1, variante COMPARTIDOS: mismo camino único, mismo regate.
        regates = []
        parches, merges = self._dobles(
            previa=(True, 0.0, []),
            via=(False, "compartidos", "scripts/dev_worktree.py"),
            regate=lambda *a, **kw: regates.append((a, kw)) or self.sha)
        sha = self._mergear_manual(parches)
        self.assertEqual(sha, self.nuevo)
        self.assertEqual(len(merges), 1)
        self.assertEqual(regates[0][0][5], "compartidos")
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"], totales[0]["regate"]),
                         ("ok", "compartidos", "requerido"))

    def test_manual_con_conflicto_rechaza_sin_mergear(self):
        # Candado 2: el conflicto de texto sigue rechazando por el camino
        # manual, sin tocar main (sin merges) y sin regate.
        parches, merges = self._dobles(
            previa=(False, 0.0, ["comun.txt"]),
            via=None,
            regate=lambda *a, **kw: self.fail("conflicto: sin regate"))
        with self.assertRaisesRegex(ValueError, "conflictos de texto"):
            self._mergear_manual(parches)
        self.assertEqual(merges, [])
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"], totales[0]["regate"]),
                         ("error", "conflicto", "requerido"))

    def test_manual_sin_g_rechaza_sin_mergear(self):
        # Sin G registrado no hay vía rápida: re-registra como antes, con el
        # motivo sin-gate en el mensaje y en la fila.
        parches, merges = self._dobles(
            previa=(True, 0.0, []),
            via=(False, "sin-gate", "sin gate registrado para este head"))
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            with pila.enter_context(
                    patch.object(dw_cierre, "_gate_base_de", return_value=None)):
                with self.assertRaisesRegex(ValueError, r"re-registra: main avanzó.*sin-gate"):
                    dw_cierre._merge_pr(self.project, 1, lambda: self.sha, ticket="T-1",
                                        post_merge={"root": "r", "pm": "PM-x"})
        self.assertEqual(merges, [])
        totales = [f for f in self._filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]),
                         ("error", "sin-gate"))


if __name__ == "__main__":
    unittest.main()
