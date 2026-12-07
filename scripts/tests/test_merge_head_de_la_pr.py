"""MERGE-HEAD-DE-LA-PR · un solo head a mergear: el `pr_head` registrado.

C es el commit entregado por el dev; H es el head que registrar-pr dejó en el
recibo. Todo con dobles salvo el candado 3, que reproduce PR 611 con git real
y por eso está marcado como integración.
"""
import ast
from contextlib import redirect_stderr
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # noqa: E402
sys.path.insert(0, str(Path(__file__).resolve().parent))  # noqa: E402
from worktree import approvals as aprobaciones; from gate import merge_row as fila_merge; from worktree import register as registro; from worktree import review as revision  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import init_desde_plantilla, lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

C = "c" * 40  # commit del dev
H = "f" * 40  # pr_head registrado
H2 = "e" * 40
PR = 7
PEDIDO = "MERGE-HEAD--PM-x--001"
PEDIDO2 = "MERGE-HEAD--PM-x--002"
PM = "PM-x"
TICKET = "MERGE-HEAD-DE-LA-PR"


class Base(unittest.TestCase):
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
        (self.gestion / ".sesiones").mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["tecnica"]\n', encoding="utf-8")
        self.entry = {"id": PEDIDO, "project": str(self.project),
                      "branch": f"dev/{PEDIDO}", "base": "0" * 40,
                      "gestion": str(self.gestion),
                      "directory": str(base / ".scrum-worktrees" / "app" / PEDIDO),
                      "session": "ses-mh", "ticket": TICKET, "pm": PM}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        self._recibo()
        self._firma(H)

    def _recibo(self, pedido=PEDIDO, **campos):
        datos = dict(self.entry, id=pedido, status="delivered", commit=C, pr=PR, pr_head=H)
        datos.update(campos)
        datos.setdefault("revision", {"veredicto": "ok", "commit": datos["commit"],
                                      "por": PM, "motivo": "",
                                      "fecha": "2026-01-01T00:00:00+00:00"})
        (self.root / ".lanzar" / f"{pedido}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        return datos

    def _firma(self, sha):
        (self.gestion / ".sesiones" / "aprobaciones.jsonl").write_text(
            json.dumps({"pr": PR, "sha": sha, "por": "tecnica"}) + "\n", encoding="utf-8")

    def _exigir(self, sha):
        return aprobaciones.exigir(str(self.project), str(self.root), PR, sha, ui=True)

    def _repo_pr611(self):
        """PR 611 con el fixture común: B en origin/main, C hijo de B, H merge de C."""
        init_desde_plantilla(self.project)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["tecnica"]\n', encoding="utf-8")
        run = lambda *a: subprocess.run(
            ["git", "-C", str(self.project), *a], check=True, capture_output=True, text=True)
        run("config", "user.email", "fixture@example.test")
        run("config", "user.name", "Fixture")
        run("config", "commit.gpgsign", "false")
        base = run("rev-parse", "HEAD").stdout.strip()
        run("update-ref", "refs/remotes/origin/main", base)
        run("checkout", "-q", "-b", "dev/C")
        (self.project / "f.txt").write_text("cambio\n", encoding="utf-8")
        run("add", "f.txt")
        run("commit", "-qm", "C")
        c = run("rev-parse", "HEAD").stdout.strip()
        run("checkout", "-q", "-b", "pm/linea", base)
        run("merge", "--no-ff", "-qm", "integra C", c)
        h = run("rev-parse", "HEAD").stdout.strip()
        return c, h


@integracion  # RUST-61: revisar/exigir/merge_si_cumple deciden en el binario real
@lento("firma y revisión en el binario relay")
class MergeHeadDeLaPrTest(Base):
    def test_revisar_ok_encola_el_pr_head_no_el_commit_del_dev(self):
        with patch.object(aprobaciones, "encolar_merge",
                          return_value={"estado": "merge-encolado"}) as encolar:
            revision.revisar(str(self.root), PEDIDO, "ok", "", PM)
        encolar.assert_called_once()
        self.assertEqual(encolar.call_args.kwargs["head"], H)

    def test_merge_si_cumple_rechaza_sha_que_no_es_el_head(self):
        self._firma(C)  # firma exacta sobre C, pero el head registrado es H
        stderr = io.StringIO()
        with patch.object(aprobaciones, "encolar_merge") as encolar, redirect_stderr(stderr):
            resultado = aprobaciones.merge_si_cumple(str(self.root), PR, C)
        self.assertIsNone(resultado)
        encolar.assert_not_called()
        self.assertIn(C[:12], stderr.getvalue())
        self.assertIn(H[:12], stderr.getvalue())

    @lento("reproduce PR 611 con git real: mismo árbol fusionado entre C y H")
    @integracion
    def test_exigir_no_hereda_por_arbol_a_un_sha_que_no_es_el_head(self):
        c, h = self._repo_pr611()
        # PR 611: C y H tienen el mismo árbol fusionado contra origin/main; sin
        # el juez, la firma sobre H se heredaría al commit del dev.
        self.assertTrue(fila_merge.misma_fusion(str(self.project), c, h))
        self._firma(h)
        self._recibo(commit=c, pr_head=h)
        with self.assertRaisesRegex(ValueError, "no es el head registrado"):
            self._exigir(c)
        self.assertTrue(self._exigir(h))

    def test_head_de_pr_discrepante_falla_cerrado(self):
        self._recibo(PEDIDO2, pr_head=H2)
        with self.assertRaisesRegex(ValueError, "heads distintos"):
            registro.head_de_pr(str(self.root), PR)
        with patch.object(aprobaciones, "encolar_merge") as encolar:
            try:
                resultado = aprobaciones.merge_si_cumple(str(self.root), PR)
            except TypeError:
                self.fail("merge_si_cumple no acepta llamada sin sha: falta el fix")
            self.assertIsNone(resultado)
        encolar.assert_not_called()
        with self.assertRaisesRegex(ValueError, "heads distintos"):
            self._exigir(H)

    def test_sin_pr_head_registrado_exigir_sigue_igual(self):
        ruta = self.root / ".lanzar" / f"{PEDIDO}.delivery"
        datos = json.loads(ruta.read_text(encoding="utf-8"))
        datos.pop("pr_head")
        ruta.write_text(json.dumps(datos), encoding="utf-8")
        self._firma(C)
        self.assertTrue(self._exigir(C))  # conducta de hoy: firma exacta sobre C
        with patch.object(aprobaciones, "encolar_merge") as encolar:
            try:
                resultado = aprobaciones.merge_si_cumple(str(self.root), PR)
            except TypeError:
                self.fail("merge_si_cumple no acepta llamada sin sha: falta el fix")
            self.assertIsNone(resultado)
        encolar.assert_not_called()

    def test_un_solo_resolvedor_del_head(self):
        raiz = Path(__file__).resolve().parents[1]
        rutas = (sorted((raiz / "dw").glob("*.py"))
                 + sorted((raiz / "worktree").glob("*.py")) + sorted(raiz.glob("*.py")))

        def nombre(llamada):
            return (llamada.func.id if isinstance(llamada.func, ast.Name)
                    else getattr(llamada.func, "attr", ""))

        def llamadas(arbol, buscar):
            return [n for n in ast.walk(arbol)
                    if isinstance(n, ast.Call) and nombre(n) == buscar]

        definiciones = []
        for ruta in rutas:
            arbol = ast.parse(ruta.read_text(encoding="utf-8"))
            definiciones += [(ruta.relative_to(raiz).as_posix(), n.lineno)
                             for n in ast.walk(arbol)
                             if isinstance(n, ast.FunctionDef) and n.name == "head_de_pr"]
        self.assertEqual(len(definiciones), 1, definiciones)
        self.assertEqual(definiciones[0][0], "worktree/register.py")

        arbol_ap = ast.parse((raiz / "worktree/approvals.py").read_text(encoding="utf-8"))
        funciones = {n.name: n for n in arbol_ap.body
                     if isinstance(n, ast.FunctionDef)}
        # merge_si_cumple still resolves the registered head directly.
        self.assertTrue(llamadas(funciones["merge_si_cumple"], "head_de_pr"),
                        "merge_si_cumple")
        # RUST-61: exigir resolves through the bridge gather step (same
        # single resolver, no inline logic): exigir calls _juzgar, which
        # calls _sign_payload, which calls register.head_de_pr once.
        self.assertTrue(llamadas(funciones["exigir"], "_juzgar"), "exigir")
        self.assertTrue(llamadas(funciones["_juzgar"], "_sign_payload"), "_juzgar")
        self.assertTrue(llamadas(funciones["_sign_payload"], "head_de_pr"),
                        "_sign_payload")

        # The registration call moved to Rust with #1246
        # (registro_completar.rs -> merge_auto::merge_si_cumple).
        for archivo in ("worktree/review.py",):
            found = llamadas(ast.parse((raiz / archivo).read_text(encoding="utf-8")),
                             "merge_si_cumple")
            self.assertTrue(found, archivo)
            for nodo in found:
                self.assertEqual(len(nodo.args), 2, (archivo, nodo.lineno))
        for ruta in rutas:
            for nodo in llamadas(ast.parse(ruta.read_text(encoding="utf-8")),
                                 "merge_si_cumple"):
                self.assertNotIn("commit", {kw.arg for kw in nodo.keywords})


if __name__ == "__main__":
    unittest.main()
