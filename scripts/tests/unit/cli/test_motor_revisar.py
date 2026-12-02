"""MOTOR-REVISAR: la revisión del PM se escribe; hoy solo `devuelve` frena.

Candados rojos sin el fix: `dw/revision.py` no existe, `exigir` no mira
revisiones, la CLI no tiene la acción `revisar` y la doctrina no nombra
el comando. MERGE-SIN-SEGUNDA-REVISION cambió los dos casos que exigían `ok`
por su par del nuevo criterio; los diez tests siguen siendo 1:1.
"""
import ast
from contextlib import redirect_stdout
import importlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

SHA = "a" * 40
SHA_NUEVO = "b" * 40
PEDIDO = "MOTOR-REVISAR--PM-calidad-tests--candado"
TICKET = "MOTOR-REVISAR"
PM = "PM-calidad-tests"
PO = "PO"
DEV = "dev-MOTOR-REVISAR"
PR = 7


class MotorRevisarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.project = self.base / "app"
        self.project.mkdir()
        self.gestion = self.base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        self.root.mkdir()
        (self.root / ".lanzar").mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n')
        self._firmas(SHA)
        self._firmas(SHA_NUEVO)
        self._recibo({"id": PEDIDO, "status": "delivered", "commit": SHA,
                      "pr": PR, "ticket": TICKET, "project": str(self.project)})
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": PEDIDO, "ticket": TICKET, "pm": PM,
                        "project": str(self.project)}) + "\n")
        (self.gestion / "epic-test" ).mkdir()
        (self.gestion / "epic-test" / "STATUS.md").write_text(
            "| Ticket | Título | PM | State | Depende | Notas | Updated |\n"
            "| --- | --- | --- | --- | --- | --- | --- |\n"
            f"| {TICKET} | revisión | {PM} | pending | — | | 2026-11-27 |\n")

    def tearDown(self):
        self.tmp.cleanup()

    def revision(self):
        try:
            return importlib.import_module("worktree.review")
        except ModuleNotFoundError:
            self.fail("sin el fix no existe dw/revision.py")

    def _firmas(self, sha):
        ruta = self.gestion / ".sesiones/aprobaciones.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a") as archivo:
            for rol in ("po", "tecnica"):
                archivo.write(json.dumps({"pr": PR, "sha": sha, "por": rol}) + "\n")

    def _recibo(self, datos):
        (self.root / ".lanzar" / f"{PEDIDO}.delivery").write_text(json.dumps(datos))

    def _datos(self):
        return json.loads((self.root / ".lanzar" / f"{PEDIDO}.delivery").read_text())

    def _exigir(self, sha=SHA):
        """('ok', firmas) o ('error', mensaje): en base la falla es de aserción."""
        try:
            return "ok", aprobaciones.exigir(str(self.project), str(self.root), PR, sha, ui=True)
        except ValueError as exc:
            return "error", str(exc)

    def _revisar(self, veredicto="ok", motivo="", por=PM, **resto):
        return self.revision().revisar(str(self.root), PEDIDO, veredicto, motivo, por, **resto)

    def test_sin_revision_no_bloquea(self):
        estado, firmas = self._exigir()
        self.assertEqual(estado, "ok", firmas)
        self.assertEqual({f["por"] for f in firmas}, {"po", "tecnica"})

    def test_revision_ok_vigente_deja_pasar(self):
        datos = self._datos()
        datos["revision"] = {"veredicto": "ok", "commit": SHA, "por": PM,
                             "motivo": "", "fecha": "2026-11-27T00:00:00+00:00"}
        self._recibo(datos)
        estado, firmas = self._exigir()
        self.assertEqual(estado, "ok", firmas)
        self.assertEqual({f["por"] for f in firmas}, {"po", "tecnica"})

    def test_devuelve_de_entrega_anterior_no_bloquea_la_nueva(self):
        datos = self._datos()
        datos["revision"] = {"veredicto": "devuelve", "commit": SHA, "por": PM,
                             "motivo": "viejo", "fecha": "2026-11-27T00:00:00+00:00"}
        datos["commit"] = SHA_NUEVO
        self._recibo(datos)
        estado, firmas = self._exigir(SHA_NUEVO)
        self.assertEqual(estado, "ok", firmas)
        self.assertEqual({f["por"] for f in firmas}, {"po", "tecnica"})

    def test_devuelve_exige_motivo(self):
        with self.assertRaisesRegex(ValueError, "motivo"):
            self._revisar("devuelve", "", PM)

    def test_devuelve_no_escribe_tablero(self):
        status = self.gestion / "epic-test" / "STATUS.md"
        antes = status.read_bytes()
        salida = io.StringIO()
        with redirect_stdout(salida):
            self._revisar("devuelve", "faltó evidencia", PM)
        revision = self._datos()["revision"]
        self.assertEqual((revision["veredicto"], revision["commit"], revision["por"]),
                         ("devuelve", SHA, PM))
        self.assertEqual(revision["motivo"], "faltó evidencia")
        self.assertEqual(status.read_bytes(), antes)
        self.assertIn(f'status.py marcar {self.gestion} {TICKET} returned '
                      f'--nota "faltó evidencia"', salida.getvalue().splitlines())

    def test_el_dev_no_se_revisa_a_si_mismo(self):
        with self.assertRaisesRegex(ValueError, "no puede revisar"):
            self._revisar("ok", "", DEV)

    def test_revisar_ok_dispara_el_merge_si_ya_hay_firmas(self):
        aprobaciones_mod = importlib.import_module("worktree.approvals")
        with patch.object(aprobaciones_mod, "merge_si_cumple",
                          return_value={"estado": "merge-encolado"}) as merge:
            resultado = self._revisar("ok", "", PM)
        self.assertEqual(merge.call_count, 1)
        self.assertEqual(merge.call_args.args, (str(self.root), PR))
        self.assertEqual(resultado["veredicto"], "ok")

    def test_cli_revisar(self):
        dev_worktree = importlib.import_module("cli.dev_worktree")
        revision_mod = self.revision()
        with patch.object(revision_mod, "revisar",
                          return_value={"id": PEDIDO, "veredicto": "ok"}) as revisar:
            dev_worktree.main(["revisar", PEDIDO, "ok", "--root", str(self.root)])
        self.assertEqual(revisar.call_count, 1)
        self.assertEqual(revisar.call_args.args[:4],
                         (str(self.root), PEDIDO, "ok", ""))

    def test_un_solo_juez(self):
        raiz = Path(__file__).resolve().parents[3]
        rutas = (sorted((raiz / "dw").glob("*.py"))
                 + sorted((raiz / "worktree").glob("*.py")) + sorted(raiz.glob("*.py")))
        halladas = []
        for ruta in rutas:
            arbol = ast.parse(ruta.read_text())
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.Call):
                    continue
                nombre = nodo.func.id if isinstance(nodo.func, ast.Name) else (
                    nodo.func.attr if isinstance(nodo.func, ast.Attribute) else "")
                if nombre == "devueltas":
                    halladas.append((ruta.name, nodo.lineno))
        self.assertEqual(len(halladas), 1, halladas)
        self.assertEqual(halladas[0][0], "approvals.py")
        exigir = next(n for n in ast.walk(ast.parse((raiz / "worktree/approvals.py").read_text()))
                      if isinstance(n, ast.FunctionDef) and n.name == "exigir")
        self.assertTrue(exigir.lineno <= halladas[0][1] <= exigir.end_lineno)

    def test_doctrina_nombra_el_comando(self):
        texto = (Path(__file__).resolve().parents[4] / "SKILL.md").read_text()
        regla = texto.split("2. **The PM verifies tests", 1)[1].split("3. **Verdict rule", 1)[0]
        self.assertIn("revisar <id> ok|devuelve", regla)


if __name__ == "__main__":
    unittest.main()
