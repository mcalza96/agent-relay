"""RETRY-MISMA-PR: el retry trabaja en la rama de su PR; encolar merge es idempotente.

Todo con dobles: `git`, `pr_watch._gh`, `registro.register_pr` y `prepare` son
falsos; reales son `abrir_pr.reusar_rama`, `abrir_pr.asegurar`,
`entrega.prepare`, `aprobaciones.mismo_pedido` y `gate_cola.encolar`.
Sin git real nuevo, sin red y sin reloj.
"""
import contextlib
import inspect
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from dist import install  # noqa: E402
from core import installation  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
import worktree.pr_watch as pr_watch  # noqa: E402
import launcher.launch as launch  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import delivery as entrega; from worktree import engine_register as motor_registrar; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
TICKET = "T-1"
PR = 729
HEAD0 = "a" * 40
HEAD1 = "b" * 40
HEAD2 = "c" * 40
BASE = "0" * 40


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        self.root = raiz / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.gestion = raiz / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = raiz / "app"
        self.project.mkdir()
        config_local(self.project).write_text(f'gestion = "{self.gestion}"\n')
        (self.project / ".agent-relay").mkdir(exist_ok=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text("motor = true\n")
        self.gitdir = raiz / "gitdir"
        self.gitdir.mkdir()
        self.viejo = f"{TICKET}--PM-test--001"
        self.rama = f"dev/{self.viejo}"
        self.head = HEAD0
        self.llamadas, self.pushes, self.creadas, self.registros = [], [], [], []
        self.pulls = [{
            "number": PR, "state": "open", "draft": False, "title": TICKET,
            "html_url": f"https://github.com/owner/app/pull/{PR}",
            "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
            "head": {"ref": self.rama, "sha": HEAD0,
                     "repo": {"full_name": "owner/app"}},
        }]
        self.addCleanup(patch.stopall)

    def _recibo(self, pid, *, status="delivered", head=HEAD0, pr=None):
        directorio, _ = nucleo._location(str(self.project), pid)
        datos = {"id": pid, "project": str(self.project), "branch": self.rama,
                 "base": BASE, "gestion": str(self.gestion), "directory": directorio,
                 "session": "ses_" + pid, "status": status, "commit": head,
                 "ticket": TICKET, "pm": "PM-test"}
        if pr is not None:
            datos.update(pr=pr, pr_branch=self.rama, pr_head=head,
                         pr_repo="owner/app", pr_title=TICKET)
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)
        return datos

    def _lanzamiento(self, pid, *, retry=True):
        directorio, branch = nucleo._location(str(self.project), pid)
        entrada = {"id": pid, "ticket": TICKET, "pm": "PM-test", "retry": retry,
                   "project": str(self.project), "branch": branch, "base": BASE,
                   "directory": directorio, "gestion": str(self.gestion),
                   "session": "ses_" + pid}
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps(entrada) + "\n")
        return entrada

    def _comando(self, repo, *args):
        """Doble de git: ningún subproceso; crea la metadata del worktree falso."""
        self.llamadas.append((repo, args))
        if args[:1] == ("rev-parse",):
            if args[-1] == "HEAD":
                return self.head
            if args[1].startswith("refs/heads/"):
                return self.head
            if "--git-common-dir" in args:
                return str(self.gitdir)
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"
        if args[:1] in (("fetch",), ("check-ref-format",), ("diff",)):
            return ""
        if args[:2] == ("push", "origin"):
            self.pushes.append(args)
            self.head = args[-1] if len(args) > 3 and len(args[-1]) == 40 else self.head
            self.pulls[0]["head"]["sha"] = self.head
            return ""
        if args[:2] == ("worktree", "add"):
            directorio = next(a for a in args if ".scrum-worktrees" in a)
            Path(directorio).mkdir(parents=True)
            (Path(directorio) / ".git").write_text(f"gitdir: {self.gitdir}\n")
            return ""
        if args[:2] == ("worktree", "lock"):
            return ""
        raise AssertionError(f"git inesperado en el doble: {args}")

    def _gh(self, repo, *args):
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:1] == ("api",) and any("pulls?" in a for a in args):
            return json.dumps([self.pulls])  # una página, sin red
        if len(args) > 1 and args[0] == "pr" and args[1] == "create":
            self.creadas.append(args)
            return "https://github.com/owner/app/pull/999\n"
        raise AssertionError(f"gh inesperado en el doble: {args}")

    def _registrar(self, root, pedido, numero, sha, *, via_linea=False):
        self.registros.append((pedido, numero, sha, via_linea))
        ruta = nucleo.receipt(root, pedido)
        datos = json.loads(ruta.read_text())
        datos.update(pr=numero, pr_head=sha, pr_branch=self.rama, pr_repo="owner/app")
        inbox.write_request(str(ruta), datos)
        return datos

    def _parches_prepare(self):
        return (patch.object(entrega, "git", side_effect=self._comando),
                patch.object(entrega, "_binding", side_effect=lambda root, project: project),
                patch.object(entrega, "_main_fresco", return_value=BASE),
                patch.object(entrega, "_validar_base_consumidor", return_value=None),
                patch.object(entrega, "_exigir_predecesores_cerrados", return_value=None),
                patch.object(entrega, "_exigir_fila_lanzable", return_value=None),
                patch.object(entrega, "_estado", return_value=None),
                patch.object(installation, "instalar", return_value=[]),
                patch.object(installation, "modo_auto_hospedado", return_value=False))


class RetryRamaTest(Base):
    def test_lanzador_llama_a_la_primitiva_antes_de_prepare(self):
        fuente = inspect.getsource(launch._launch_entry)
        self.assertIn("abrir_pr.reusar_rama(root, entry)", fuente)
        self.assertLess(fuente.index("abrir_pr.reusar_rama(root, entry)"),
                        fuente.index("entrega.prepare(root, entry)"))

    def test_retry_reusa_la_rama_de_la_pr_abierta(self):
        self._recibo(self.viejo, pr=PR)
        entrada = self._lanzamiento("T-1--PM-test--002")
        with contextlib.ExitStack() as pila:
            for parche in self._parches_prepare():
                pila.enter_context(parche)
            abrir_pr.reusar_rama(str(self.root), entrada)
            datos = entrega.prepare(str(self.root), entrada)
        self.assertEqual(entrada["branch"], self.rama)
        self.assertEqual(entrada["rama_pr"], self.rama)
        self.assertEqual(entrada["pr_retry"], PR)
        self.assertEqual(datos["branch"], self.rama)
        self.assertEqual(datos["base"], HEAD0)
        altas = [a for _r, a in self.llamadas if a[:2] == ("worktree", "add")]
        self.assertEqual(len(altas), 1)
        self.assertIn("--force", altas[0])
        self.assertNotIn("-b", altas[0])
        self.assertEqual(altas[0][-1], self.rama)

    def test_sin_retry_crea_dev_id_nuevo(self):
        self._recibo(self.viejo, pr=PR)
        entrada = self._lanzamiento("T-1--PM-test--003", retry=False)
        self.assertIs(abrir_pr.reusar_rama(str(self.root), entrada), entrada)
        self.assertEqual(entrada["branch"], "dev/T-1--PM-test--003")
        self.assertNotIn("rama_pr", entrada)


class ReRegistroTest(Base):
    def test_el_motor_rerregistra_la_misma_pr_sobre_el_nuevo_head(self):
        self._recibo(self.viejo, pr=PR)
        entrada = self._lanzamiento("T-1--PM-test--002")
        datos = self._recibo("T-1--PM-test--002", head=HEAD1)
        self.head = HEAD1
        self.pulls[0]["head"]["sha"] = HEAD1
        with patch.object(nucleo, "_entry", return_value=entrada), \
                patch.object(abrir_pr, "git", side_effect=self._comando), \
                patch.object(pr_watch, "_gh", side_effect=self._gh), \
                patch.object(registro, "register_pr", side_effect=self._registrar), \
                patch.object(motor_registrar, "registro", registro):
            motor_registrar.avanzar(str(self.root), entrada, datos)
        self.assertEqual(self.registros, [("T-1--PM-test--002", PR, HEAD1, False)])
        self.assertEqual(self.creadas, [])
        self.assertEqual(self.pushes, [("push", "origin", self.rama)])
        self.assertEqual(json.loads(nucleo.receipt(
            self.root, "T-1--PM-test--002").read_text())["pr"], PR)


class ColaIdempotenteTest(Base):
    def setUp(self):
        super().setUp()
        patch.object(gate_cola, "_despertar", return_value=None).start()  # sin fondo

    def _encolar(self, *, head=None, sha=HEAD0, motivo="Reemplazos 1:1 del reporte"):
        return gate_cola.encolar(
            str(self.project), sha=sha, tipo="merge", ticket=TICKET, pr=PR,
            clase="mejora", quien="PM-urgencias", etapa="merge", root=str(self.root),
            candados_ok=motivo, head=head, merge_auto=False, sin_rojo=None,
            origen={"request_id": self.viejo, "pr": PR})

    def test_segundo_actor_recibe_el_gid_ya_encolado(self):
        primera = self._encolar(head=HEAD0, motivo="OK del dueño M-5098")
        fila = [json.loads(l) for l in (self.gestion / ".sesiones" /
                                        "gate-cola.jsonl").read_text().splitlines()]
        fila[0]["estado"] = "corriendo"
        (self.gestion / ".sesiones" / "gate-cola.jsonl").write_text(
            json.dumps(fila[0]) + "\n")
        segunda = self._encolar(head=None, sha=None, motivo="Reemplazos 1:1")
        self.assertEqual(primera["id"], "G-1")
        self.assertEqual(segunda["id"], primera["id"])
        self.assertEqual(len((self.gestion / ".sesiones" /
                              "gate-cola.jsonl").read_text().splitlines()), 1)

    def test_head_distinto_si_abre_otro_gate(self):
        primera = self._encolar(head=HEAD0)
        otra = self._encolar(head=HEAD1, sha=HEAD1)
        self.assertNotEqual(otra["id"], primera["id"])
        self.assertEqual(otra["id"], "G-2")


class DosRetriesTest(Base):
    def test_dos_retries_seguidos_dejan_una_sola_pr_abierta(self):
        self._recibo(self.viejo, pr=PR)
        for numero, head in ((2, HEAD1), (3, HEAD2)):
            pid = f"{TICKET}--PM-test--00{numero}"
            entrada = self._lanzamiento(pid)
            self.head = head
            self.pulls[0]["head"]["sha"] = head
            datos = self._recibo(pid, head=head)
            with contextlib.ExitStack() as pila:
                for parche in self._parches_prepare():
                    pila.enter_context(parche)
                pila.enter_context(patch.object(nucleo, "_entry", return_value=entrada))
                pila.enter_context(patch.object(abrir_pr, "git", side_effect=self._comando))
                pila.enter_context(patch.object(pr_watch, "_gh", side_effect=self._gh))
                pila.enter_context(patch.object(registro, "register_pr",
                                                side_effect=self._registrar))
                pila.enter_context(patch.object(motor_registrar, "registro", registro))
                abrir_pr.reusar_rama(str(self.root), entrada)
                preparado = entrega.prepare(str(self.root), entrada)
                motor_registrar.avanzar(str(self.root), {**entrada, **preparado}, datos)
        self.assertEqual(self.creadas, [])
        self.assertEqual(self.registros, [
            ("T-1--PM-test--002", PR, HEAD1, False),
            ("T-1--PM-test--003", PR, HEAD2, False)])
        prs = {json.loads(p.read_text()).get("pr")
               for p in (self.root / ".lanzar").glob("*.delivery")}
        self.assertEqual(prs, {PR})
        self.assertEqual([p["number"] for p in self.pulls], [PR])


if __name__ == "__main__":
    unittest.main()
