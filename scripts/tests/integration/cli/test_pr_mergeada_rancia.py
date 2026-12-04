"""PR-MERGEADA-RANCIA: un recibo cuya PR ya está mergeada no avisa pendiente y se cierra.

Candados:
- Rojo sin el fix: un recibo con `pr` de una PR MERGED (doble de `gh`) no
  genera «registrado sin merge» (el chequeo propone `mergear --pr`).
- `mergear --pr N` con la PR MERGED, sin rojo registrado y con el worktree en
  `pr_head` cierra el recibo y retira el worktree (sin revisar firmas, rojo,
  preview ni candados; sin segundo merge).
- `mergear --pr N` con la PR OPEN y sin rojo sigue rechazando igual que hoy.

Rework3: la lógica vive en `dw/pr_mergeada.py` (módulo propio sin deuda R5;
`cierre.py` e `inbox.py` están al tope de `frontera.txt`). Los dobles de
`gh` se parchan en `dw.pr_mergeada._vista_pr`, el único puerto de consulta.
"""
import datetime
import json
import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from integracion import salta_en_rapido

import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import merged_pr as dw_pr_mergeada  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402


class AvisoPrMergeadaTest(unittest.TestCase):
    """El chequeo propone el cierre en vez del aviso, con una sola consulta por PR."""

    def setUp(self):
        self.llamadas = []
        self.vista = {"state": "MERGED", "mergeCommit": {"oid": "m" * 40},
                      "headRefOid": "h" * 40}

    def doble(self, project, number):
        self.llamadas.append((project, number))
        return dict(self.vista)

    def aviso(self, datos, cache):
        with patch.object(dw_pr_mergeada, "_vista_pr", side_effect=self.doble):
            return dw_pr_mergeada._propuesta_mergeada("inbox", "PID-1", datos, "T-1", cache)

    def test_mergeada_propone_mergear_y_cachea_por_pr(self):
        datos = {"project": "/tmp/app", "pr": 91}
        cache = {}
        texto = self.aviso(datos, cache)
        self.assertIn("mergeada: PR #91", texto)
        self.assertIn("mergear inbox --pr 91", texto)
        self.assertNotIn("sin merge", texto)
        # Segunda pasada (u otro recibo con la misma PR): sin segunda consulta.
        self.assertEqual(self.aviso(datos, cache), texto)
        self.assertEqual(self.llamadas, [("/tmp/app", 91)])

    def test_abierta_no_propone_nada(self):
        self.vista = {"state": "OPEN", "mergeCommit": None, "headRefOid": "h" * 40}
        self.assertIsNone(self.aviso({"project": "/tmp/app", "pr": 91}, {}))
        self.assertEqual(len(self.llamadas), 1)

    def test_sin_red_no_inventa_merge_y_queda_el_aviso_viejo(self):
        with patch.object(dw_pr_mergeada, "_vista_pr", side_effect=ValueError("gh caído")):
            self.assertIsNone(
                dw_pr_mergeada._propuesta_mergeada("inbox", "PID-1",
                                                  {"project": "/tmp/app", "pr": 91}, "T-1", {}))

    def test_pr_invalida_no_consulta(self):
        for datos in ({"project": "/tmp/app", "pr": True},
                      {"project": "/tmp/app", "pr": 0},
                      {"project": "", "pr": 91},
                      {"project": "/tmp/app"}):
            with patch.object(dw_pr_mergeada, "_vista_pr",
                              side_effect=AssertionError("no debe consultar")):
                self.assertIsNone(dw_pr_mergeada._propuesta_mergeada("inbox", "PID-1", datos, "T-1", {}))

    def test_cierra_sin_alias_inbox_en_sys_modules(self):
        """Candado: el cierre no depende de que otro worker haya importado `inbox`."""
        import subprocess
        import sys
        raiz = Path(__file__).resolve().parents[4]
        codigo = (
            "import sys, unittest\n"
            "import integration.cli.test_pr_mergeada_rancia as m\n"
            "sys.modules.pop('inbox', None)\n"
            "nombres = ('test_mergeada_sin_rojo_y_worktree_en_pr_head_cierra_y_retira',\n"
            "           'test_abierta_sin_rojo_rechaza_igual_que_antes')\n"
            "suite = unittest.TestSuite(m.MergearPrMergeadaTest(n) for n in nombres)\n"
            "r = unittest.TextTestRunner(verbosity=0).run(suite)\n"
            "sys.exit(0 if r.wasSuccessful() else 1)\n"
        )
        entorno = dict(os.environ, PYTHONPATH=os.pathsep.join(
            str(raiz / ruta) for ruta in ("scripts", "scripts/tests", "adapters/gate")))
        proc = subprocess.run([sys.executable, "-c", codigo], capture_output=True,
                              text=True, env=entorno)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)


@salta_en_rapido
@lento('git real: push/fetch/merge y worktrees en PR head')
class CheckPrMergeadaTest(unittest.TestCase):
    """Por `_oportunidades`: la PR MERGED no genera «registrado sin merge»."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.vistas = {}
        self.consultas = []

    def recibo(self, pid, pr):
        path = self.root / ".lanzar" / f"{pid}.delivery"
        path.write_text(json.dumps({"id": pid, "project": str(self.temp.name) + "/app",
                                    "branch": "dev/" + pid, "status": "delivered", "pr": pr}))
        hace = time.time() - 31 * umbrales.SEG_POR_MIN
        os.utime(path, (hace, hace))
        return path

    def oportunidades(self):
        with patch.object(dw_pr_mergeada, "_vista_pr", side_effect=self.vista):
            return inbox._oportunidades(
                str(self.root), "", datetime.datetime.now().astimezone(),
                None, {}, {}, {}, lanz=[])

    def vista(self, project, number):
        self.consultas.append((project, number))
        return dict(self.vistas[number])

    def test_mergeada_no_avisa_sin_merge_y_propone_mergear(self):
        self.recibo("DREAM-F2b--PM-calidad--001", 91)
        self.vistas = {91: {"state": "MERGED", "mergeCommit": {"oid": "m" * 40},
                            "headRefOid": "h" * 40}}
        lineas, _ = self.oportunidades()
        texto = "\n".join(lineas)
        self.assertNotIn("sin merge", texto)
        self.assertIn("mergeada: PR #91", texto)
        self.assertIn("mergear", texto)

    def test_abierta_sigue_avisando_sin_merge(self):
        self.recibo("DREAM-F2b--PM-calidad--001", 91)
        self.vistas = {91: {"state": "OPEN", "mergeCommit": None,
                            "headRefOid": "h" * 40}}
        lineas, _ = self.oportunidades()
        self.assertTrue(any("registrado hace" in linea and "sin merge" in linea
                            for linea in lineas))

    def test_una_sola_consulta_por_pr_en_la_pasada(self):
        self.recibo("A--PM-x--001", 91)
        self.recibo("B--PM-x--002", 91)
        self.vistas = {91: {"state": "MERGED", "mergeCommit": {"oid": "m" * 40},
                            "headRefOid": "h" * 40}}
        lineas, _ = self.oportunidades()
        self.assertEqual(len(self.consultas), 1)
        self.assertEqual(sum("mergeada: PR #91" in linea for linea in lineas), 2)


@salta_en_rapido
@lento('git real: push/fetch/merge y worktrees en PR head')
class MergearPrMergeadaTest(DevWorktreeFixture, unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    """`mergear --pr` sobre PR MERGED cierra sin política; sobre OPEN rechaza."""
    prefijo = DevWorktreeFixture.prefijo
    prefijo_registrado = DevWorktreeFixture.prefijo_registrado

    def entregado_con_pr(self):
        import cli.dev_worktree as dw
        from worktree import delivery as dw_entrega; from worktree import state as dw_nucleo; from worktree import preview as dw_preview
        e, sha1 = self.prefijo_registrado()
        return e, sha1, dw, dw_nucleo

    def test_mergeada_sin_rojo_y_worktree_en_pr_head_cierra_y_retira(self):
        from worktree import delivery as dw_entrega  # noqa: F401 (el fixture ya entrega)
        e, sha1, dw, dw_nucleo = self.entregado_con_pr()
        sha2 = self.commit(e, "avance tras entregar")
        # El ticket: la PR se registró sin rojo y el head se reubicó tras entregar.
        path = dw_nucleo.receipt(str(self.root), e["id"])
        data = json.loads(path.read_text())
        data["pr_head"] = sha2
        data.pop("rojo", None)
        inbox.write_request(str(path), data)
        self.git_fixture("push", "-q", "origin", e["branch"])
        self.git_fixture("fetch", "-q", "origin", e["branch"])
        self.git_fixture("merge", "-q", "--ff-only", e["branch"])
        self.git_fixture("push", "-q", "origin", "main")
        main = self.git_fixture("rev-parse", "refs/remotes/origin/main")

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                raise AssertionError("la PR ya está mergeada: no debe mergear de nuevo")
            self.assertEqual(args[:3], ("pr", "view", "1"))
            return json.dumps({"state": "MERGED",
                               "mergeCommit": {"oid": main}, "headRefOid": sha2})
        self.gh_extra = gh_extra
        log = self.base / "gate.log"
        antes = log.read_text().split() if log.exists() else []
        with patch.object(dw_cierre, "_exigir_rojo_registrado",
                          side_effect=AssertionError("mergeada: no revisa el rojo")), \
             patch.object(dw_cierre, "_merge_pr",
                          side_effect=AssertionError("mergeada: no re-mergea")):
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(result["status"], "closed")
        self.assertFalse(Path(e["directory"]).exists())
        self.assertNotIn(e["branch"], self.git_fixture("branch", "--list"))
        # Sin suites en el atajo: las corridas del gate quedan en registrar-pr.
        despues = log.read_text().split() if log.exists() else []
        self.assertEqual(despues, antes)
        avisos = inbox.messages(str(self.root), "PM-test")
        self.assertTrue(any("integrado: PR #1 mergeado" in a.text for a in avisos))

    def test_abierta_sin_rojo_rechaza_igual_que_antes(self):
        e, sha1, dw, dw_nucleo = self.entregado_con_pr()
        path = dw_nucleo.receipt(str(self.root), e["id"])
        data = json.loads(path.read_text())
        data.pop("rojo", None)
        inbox.write_request(str(path), data)

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                raise AssertionError("rechazada: no debe mergear")
            return json.dumps({"state": "OPEN", "mergeCommit": None,
                               "headRefOid": data["pr_head"]})
        self.gh_extra = gh_extra
        with self.assertRaisesRegex(ValueError, "sin rojo"):
            dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertTrue(Path(e["directory"]).exists())
        recibo = json.loads(path.read_text())
        self.assertEqual(recibo["status"], "delivered")


if __name__ == "__main__":
    unittest.main()
