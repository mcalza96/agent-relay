"""Candados MOTOR-REGISTRAR: integrado sin PR se registra solo, sin dobles de red reales.

Todo con dobles (protocolo-tests M-49): `git`, `pr_watch._gh`, `abrir_pr.asegurar`
y las funciones pesadas de `registro` son falsas; reales son `motor.avanzar`, las
dos reglas, `abrir_pr.asegurar` y `_gate_reutilizado` (lectura de gates.jsonl).
"""
import contextlib
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-64: declara_parte sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: declara_parte sale del binario

# Candado global: test_un_solo_creador_de_pr recorre scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

SCRIPTS = Path(__file__).resolve().parents[3]
SHA = "a" * 40
HEAD = "d" * 40
TREE = "e" * 40
PID = "T-1--PM-test--001"
CREAR = "create"  # literal suelto: el candado final exige un solo creador de PR


class MotorRegistrarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        config_local(self.project).write_text(f'gestion = "{self.gestion}"\n')
        (Path(self.project) / ".agent-relay").mkdir(exist_ok=True)
        (Path(self.project) / ".agent-relay" / "proyecto.toml").write_text("motor = true\n")
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": "b" * 40,
                      "gestion": str(self.gestion),
                      "directory": str(base / "linea-n"), "status": "open"}
        (Path(self.root) / ".lineas" / "n.json").write_text(json.dumps(self.linea))
        self.entry = {"id": PID, "project": self.project, "branch": "dev/T-1",
                      "base": "b" * 40, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_T-1",
                      "linea": "n", "ticket": "T-1", "pm": "PM-test"}
        self.github, self.creadas, self.pushes, self.registros = [], [], [], []
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(motor, "despertar").start()
        patch("core.projects.suelto").start()

    def _recibo(self, pid=PID, **campos):
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=pid, status="delivered", commit=SHA, linea="n",
                     ticket=self.entry["ticket"], pm=self.entry["pm"])
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)
        return datos

    def _leer(self, pid=PID):
        return json.loads(nucleo.receipt(self.root, pid).read_text())

    def _encargos(self):
        vistos = []
        for buzon in ("PO", self.entry["pm"]):
            ruta = Path(inbox.path_of(self.root, buzon))
            if ruta.exists():
                vistos += [m for m in inbox.parse(ruta.read_text())
                           if m.text.startswith("[encargo]")]
        return vistos

    def _git(self, repo, *args):
        if args[:1] == ("rev-parse",):
            if args[-1] == "HEAD":
                return HEAD
            if args[1].endswith("^{tree}"):
                return TREE
            if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
                return str(self.gitdir)
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"
        if args[:1] in (("fetch",), ("check-ref-format",)):
            return ""
        if args[:1] == ("rev-parse",) and args[1].startswith("refs/"):
            return "c" * 40
        if args[:1] == ("push",):
            self.pushes.append(args)
            return ""
        if args[:2] == ("diff", "--name-only"):
            return ""
        raise AssertionError(f"git inesperado: {args}")

    def _pr_abierta(self, numero=17, sha=HEAD):
        return {"number": numero, "state": "open", "draft": False, "title": "T-1",
                "html_url": f"https://github.com/owner/app/pull/{numero}",
                "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
                "head": {"ref": self.linea["branch"], "sha": sha,
                         "repo": {"full_name": "owner/app"}}}

    def _gh(self, repo, *args):
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:1] == ("api",) and any("pulls?" in a for a in args):
            return json.dumps([self.github])
        if len(args) > 1 and args[0] == "pr" and args[1] == CREAR:
            self.creadas.append(args)
            return "https://github.com/owner/app/pull/17\n"
        raise AssertionError(f"gh inesperado: {args}")

    def _registrar(self, root, pedido, numero, sha, *, via_linea=False):
        self.registros.append((pedido, numero, sha, via_linea))
        ruta = nucleo.receipt(root, pedido)
        datos = json.loads(ruta.read_text())
        datos.update(pr=numero, pr_head=sha)
        inbox.write_request(str(ruta), datos)
        return datos

    @contextlib.contextmanager
    def _parches(self):
        with patch.object(abrir_pr, "git", side_effect=self._git), \
                patch.object(pr_watch, "_gh", side_effect=self._gh), \
                patch.object(registro, "register_pr", side_effect=self._registrar), \
                patch("worktree.engine_integrate._espera", return_value=True):
            yield

    def test_integrado_sin_pr_se_registra_solo(self):
        self._recibo(linea_integrada=HEAD)
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(len(self.creadas), 1)
        self.assertEqual(self.pushes, [("push", "origin", "pm/n")])
        self.assertEqual(self.registros, [(PID, 17, HEAD, True)])
        self.assertEqual(self._leer()["pr"], 17)

    def test_pr_existente_no_se_duplica(self):
        self.github = [self._pr_abierta(23)]
        self._recibo(linea_integrada=HEAD)  # sin `pr` en el recibo: solo existe en GitHub
        with patch.object(abrir_pr, "git", side_effect=self._git), \
                patch.object(pr_watch, "_gh", side_effect=self._gh):
            self.assertEqual(abrir_pr.asegurar(self.root, "n"), (23, HEAD))
            self.assertEqual(abrir_pr.asegurar(self.root, "n"), (23, HEAD))
        datos = self._leer()
        datos["pr"] = 23
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)
        with patch.object(abrir_pr, "git", side_effect=self._git), \
                patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}):
            self.assertEqual(abrir_pr.asegurar(self.root, "n"), (23, HEAD))
        self.assertEqual(self.creadas, [])

    def test_pedido_en_vuelo_no_abre_pr(self):
        self._recibo(linea_integrada=HEAD)
        self._recibo("T-2--PM-test--002", linea_integrada=None)
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(self.creadas, [])
        self.assertEqual(self.registros, [])
        espera = self._leer()["espera"]
        self.assertEqual(espera["regla"], "registrar")
        self.assertIn("línea n con 1 pedido sin integrar", espera["motivo"])
        self.assertEqual(self._encargos(), [])

    def test_linea_cerrada_sin_pr_es_un_encargo(self):
        ruta_linea = Path(self.root) / ".lineas" / "n.json"
        linea = json.loads(ruta_linea.read_text())
        linea["status"] = "closed"
        ruta_linea.write_text(json.dumps(linea))
        self._recibo()  # entregado, sin integrar y sin PR en una línea cerrada
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
            self.assertFalse(motor.avanzar(self.root))
        espera = self._leer()["espera"]
        self.assertEqual(espera["regla"], "registrar")
        self.assertEqual(espera["motivo"], "línea n cerrada sin PR")
        avisos = self._encargos()
        self.assertEqual(len(avisos), 1)
        self.assertIn("T-1", avisos[0].text)
        self.assertTrue(any(cmd in avisos[0].text
                            for cmd in ("registrar-pr", "integrar", "descartar")))

    def test_idempotente(self):
        self._recibo(linea_integrada=HEAD)
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(len(self.creadas), 1)
        self.assertEqual(len(self.registros), 1)
        self.assertEqual(self._encargos(), [])

    def test_fallo_de_gh_es_una_excepcion(self):
        self._recibo(linea_integrada=HEAD)
        with patch.object(abrir_pr, "git", side_effect=self._git), \
                patch.object(pr_watch, "_gh", side_effect=ValueError("gh: red caída")), \
                patch.object(registro, "register_pr",
                             side_effect=AssertionError("sin PR no se registra")):
            motor.avanzar(self.root)
        self.assertEqual(self._leer()["excepcion"],
                         {"regla": "registrar", "motivo": "gh: red caída", "commit": SHA})
        self.assertEqual(len(self._encargos()), 1)

    @lento('declara_parte sale del binario relay de verdad')
    @integracion  # RUST-64: `register_pr` alcanza `trailer.declara_parte` sin doble unitario (D-329)
    def test_gate_de_entrega_se_reutiliza(self):
        self._recibo(linea_integrada=HEAD)
        (self.gestion / ".sesiones" / "gates.jsonl").write_text(json.dumps({
            "proyecto": "app", "pr": 17, "sha": SHA, "tree": TREE, "resultado": "ok",
            "etapa": "entrega", "gate_base": "b" * 40, "tests": {"corridos": 3},
        }) + "\n")
        (self.gitdir / "scrum-gate-verde").write_text(TREE + "\n")
        observado = {"pr": 17, "pr_repo": "owner/app",
                     "pr_branch": "pm/n", "pr_head": HEAD, "pr_title": "T-1"}
        parches = (patch.object(abrir_pr, "git", side_effect=self._git),
               patch.object(pr_watch, "_gh", side_effect=self._gh),
               patch.object(registro, "_entry", return_value=self.entry),
               patch.object(registro, "_exigir_linea_solo_codigo", return_value=None),
               patch.object(registro, "_pedidos_de_pr", return_value=[]),
               patch.object(registro, "_pr_registration", return_value=observado),
               patch.object(registro, "git", side_effect=self._git),
               patch.object(registro, "_traer_revision", return_value=None),
               patch.object(registro, "_cambia_matriz_harness", return_value=False),
               patch.object(registro, "_rechazo_congela", return_value=None),
               patch.object(registro, "_ancestor", return_value=True),
               patch.object(registro, "_rojo_sin_fix", return_value=None),
               patch("gate.queue.encolar", side_effect=AssertionError("no se encola otra suite")),
               patch("worktree.deploy.cupo", return_value=1),
               patch.object(pr_watch, "pull_identity", return_value=observado),
               patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()),
               patch("worktree.deploy.aviso", return_value=""),
               patch.object(registro, "_avisar_pr_al_po", return_value=None),
               patch("worktree.approvals.merge_si_cumple", return_value=None),
               patch("gate.runner.git", side_effect=self._git))
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(len(self.creadas), 1)
        self.assertEqual(self._leer().get("pr"), 17)

    def test_un_solo_creador_de_pr(self):
        patron = re.compile(r'["\']pr["\']\s*,\s*["\']' + CREAR + r'["\']')
        hallados = [str(ruta.relative_to(SCRIPTS))
                    for ruta in SCRIPTS.rglob("*.py")
                    if "tests" not in ruta.parts
                    and patron.search(ruta.read_text(encoding="utf-8"))]
        self.assertEqual(hallados, ["worktree/open_pr.py"])


if __name__ == "__main__":
    unittest.main()
