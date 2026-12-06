"""Candado GATE-CACHE (dueño, vía claude M-266): registrar-pr no corre suite (REGISTRO-SIN-SUITE);
mergear corre el gate y reutiliza el verde por árbol (caché scrum-gate-verde):
mismo árbol = sin re-correr; head cambiado = gate de nuevo. QTEST-2 sigue sin caché."""
import json
import os
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

from dw_fixture import DevWorktreeFixture  # noqa: E402
import worktree_fixture  # noqa: E402
import _junit_falso  # noqa: E402
from worktree import close as dw_cierre; from worktree import delivery as dw_entrega; from gate import runner as dw_gate; from worktree import lines as dw_lineas; from worktree import state as dw_nucleo; from worktree import preview as dw_preview  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


@salta_en_rapido
@worktree_fixture.lento('gate real con junit y caché sobre repositorios del fixture')
class GateCacheTest(DevWorktreeFixture, unittest.TestCase):
    prefijo = DevWorktreeFixture.prefijo
    prefijo_entregado = DevWorktreeFixture.prefijo_entregado
    prefijo_registrado = DevWorktreeFixture.prefijo_registrado
    prefijo_linea = DevWorktreeFixture.prefijo_linea
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)

    def corridas(self):
        """Cuántas veces corrió de verdad el gate: cada corrida del script suma una línea."""
        log = self.base / "gate.log"
        return log.read_text().split() if log.exists() else []

    def mergea(self, entry):
        """mergear por la fila real (push de F al origin local), como los tests de dev_worktree."""
        return self.mergear_por_fila(self.git_fixture("rev-parse", entry["branch"]))

    def abrir_linea(self, name="repost"):
        return dw_lineas.open_line(str(self.root), name, "PM-test", str(self.project))

    def entregar_en_linea(self, request, name="repost", text=None):
        e = self.launch(request, linea=name)
        sha = self.commit(e, text or request)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        return e, sha

    def test_registrar_pr_en_rojo_no_registra(self):
        """REGISTRO-SIN-SUITE: el registro no corre la suite, así que un head rojo se registra
        igual (mergear lo rechaza). Nombre histórico: antes el gate de registro lo rechazaba."""
        e, sha = self.prefijo_entregado()
        (self.base / "gate-red").touch()
        path = dw_nucleo.receipt(str(self.root), e["id"])
        self.assertEqual(self.register_pr(e, sha)["pr_head"], sha)
        self.assertEqual(json.loads(path.read_text())["pr"], 1)
        self.assertEqual(self.corridas(), [])  # ninguna suite en el registro

    def test_mergear_no_repite_gate_si_el_arbol_paso_en_registrar_pr(self):
        e, sha = self.prefijo_registrado()
        self.assertEqual(self.corridas(), [])
        dw_preview.register_preview(str(self.root), e["id"], 1, None, None, None, None)
        self.assertEqual(self.mergea(e)["status"], "closed")
        self.assertEqual(self.corridas(), [self.main_remoto()])  # una sola vez, en mergear, sobre F

    def test_registrar_pr_por_linea_corre_el_gate_una_vez(self):
        _, e1, _ = self.prefijo_linea("repost", "T-1--PM-test--001", "T-1--PM-test--001", integrar=False)
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        e2 = self.launch("T-2--PM-test--002", linea="repost")
        dw_entrega.deliver(str(self.root), e2["id"], self.commit(e2, "otro"), e2["directory"])
        dw_lineas.integrate(str(self.root), e2["id"], str(self.database))
        head = self.git_fixture("rev-parse", "pm/repost")
        self.register_pr(e1, head, branch="pm/repost", linea=True)
        self.register_pr(e2, head, branch="pm/repost", linea=True)
        self.assertEqual(self.corridas(), [])  # el registro no corre suite

    def test_rojo_por_par_base_head_usa_cache(self):
        """ROJO-EN-REGISTRO: el rojo acotado corre una vez por head (la base no entra en la
        clave) y el segundo registro no deja otra fila. El gate sí cachea por árbol."""
        e = self.launch()
        (Path(e["directory"]) / "src.py").write_text("def f(): return 2\n")
        (Path(e["directory"]) / "test_det.py").write_text(
            "import unittest, src\nclass T(unittest.TestCase):\n"
            "    def test_f(self): self.assertEqual(src.f(), 2)\n")
        self.git_fixture("add", "src.py", "test_det.py", repo=e["directory"])
        self.git_fixture("commit", "-qm", "fix con test que lo detecta", repo=e["directory"])
        head = self.git_fixture("rev-parse", "HEAD", repo=e["directory"])
        conteo = self.base / "conteo-gate.log"
        with open(config_local(self.project), "a", encoding="utf-8") as f:
            f.write(f'gate = \'{_junit_falso.comando()}; echo corrido >> "{conteo}"; '
                    'python3 -m unittest -q >/dev/null 2>&1\'\n')
        with patch.dict(os.environ, {"CONTEO": str(conteo),
                                     "VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")}):
            dw_gate._rojo_sin_fix(str(self.project), e["base"], head)
            dw_gate._rojo_sin_fix(str(self.project), e["base"], head)
            filas = [json.loads(linea) for linea in
                     (self.root.parent / ".sesiones" / "gates.jsonl").read_text().splitlines()
                     if json.loads(linea).get("etapa") == "rojo-sin-fix"]
            # ROJO-UNA-VEZ: la segunda consulta no re-corre ni deja fila.
            self.assertEqual([(f["resultado"], f["cache"]) for f in filas], [("rojo", None)])
            dw_gate.gate(str(self.project), head)  # el gate sí cachea por árbol
            dw_gate.gate(str(self.project), head)
            self.assertEqual(conteo.read_text().split(), ["corrido"])


if __name__ == "__main__":
    unittest.main()
