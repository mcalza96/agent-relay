#!/usr/bin/env python3
"""REGISTRO-EXIGE-PARTES: un título que declara parte exige `## Partes` en el ticket.

Siete candados, todos con dobles: ni red ni reloj. Para la función pura no hay
fixture; para el registro se dobla `_pr_registration` con un `observado` (como
en `test_motor_registrar.py`) y se cuenta `gate_cola.encolar`.
"""
import contextlib
import json
import os
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import board.pr_close as cierre_pr  # noqa: E402
import board.focus as focus  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: declara_parte sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: declara_parte sale del binario

SCRIPTS = Path(__file__).resolve().parents[1]
TICKET = "MOTOR-X"
PID = "MOTOR-X--PM-test--001"
PR = 610
SHA = "a" * 40
HEAD = "d" * 40
RECHAZO = ("## Partes", "paso previo", "no se corre el gate")
TITULOS_USUALES = [
    "MOTOR-X",
    "MOTOR-X: descripción",
    "MOTOR-X R2",
    "MOTOR-X: arregla (main en rojo: test sin assert)",
    "pm/urgencias: MOTOR-X + OTRO-Y R2",
    "MOTOR-X + OTRO-Y",
    "buzon-relay: resolver la sesión",
]


class R:
    def __init__(self, returncode, stdout=""):
        self.returncode, self.stdout = returncode, stdout


@lento('declara_parte sale del binario relay de verdad')
@integracion  # RUST-64: `declara_parte` no tiene doble unitario (D-329)
class DeclaraParteTest(unittest.TestCase):
    """La función pura y el parseo único, sin montaje."""

    def test_titulos_usuales_registran_sin_partes(self):
        for titulo in TITULOS_USUALES:
            with self.subTest(titulo=titulo):
                self.assertIsNone(cierre_pr.declara_parte(titulo, TICKET))

    def test_id_prefijo_no_cuenta(self):
        self.assertIsNone(cierre_pr.declara_parte("MOTOR-XY (parcial)", TICKET))

    def test_un_solo_parseo_de_titulos(self):
        fuente = (SCRIPTS / "worktree/register.py").read_text(encoding="utf-8")
        self.assertEqual([l for l in fuente.splitlines()
                          if "re.compile(" in l and "parte" in l.lower()], [])
        self.assertNotIn(r"\(", fuente)

        sha = "1" * 40

        def mirar(titulo):
            pr2 = {"number": PR, "title": titulo, "mergeCommit": {"oid": sha}}
            ambito2 = types.SimpleNamespace(
                cierres_pr={os.path.realpath("/tmp/gestion"): [pr2]},
                cierres_partes={(os.path.realpath("/tmp/gestion"), TICKET): []})
            with patch.object(cierre_pr.cierra_trailer, "repo_de", return_value="owner/app"), \
                 patch.object(status, "_sha_en_main", return_value=True):
                return (cierre_pr.ganador(TICKET, "/tmp/gestion", ambito=ambito2,
                                          consultar=lambda repo, limite: [pr2]),
                        cierre_pr.declara_parte(titulo, TICKET))

        antes = mirar("MOTOR-X: avanza (parte 1/2)")
        self.assertIsNone(antes[0])
        self.assertEqual(antes[1], "parte 1/2")
        despues = mirar("MOTOR-X: puente")
        self.assertEqual(despues[0]["number"], PR)
        self.assertIsNone(despues[1])


class IdentidadTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.proj = os.path.join(self.tmp.name, "app")
        os.makedirs(self.proj)
        self.addCleanup(patch.stopall)

    def _pr(self, titulo):
        return {
            "number": PR, "title": titulo,
            "html_url": f"https://github.com/owner/app/pull/{PR}",
            "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
            "head": {"ref": "dev/MOTOR-X", "sha": HEAD,
                     "repo": {"full_name": "owner/app"}},
        }

    def _consultar(self, datos):
        def gh(repo, *args):
            if args[:2] == ("repo", "view"):
                return "owner/app\n"
            if args[:1] == ("api",):
                return json.dumps(datos)
            raise AssertionError(f"gh inesperado: {args}")
        return gh

    def test_pull_identity_trae_el_titulo(self):
        titulo = "MOTOR-X (paso previo): puente"
        with patch.object(pr_watch.subprocess, "run",
                          return_value=R(0, "git@github.com:owner/app.git\n")), \
             patch.object(pr_watch, "_gh", side_effect=self._consultar(self._pr(titulo))):
            identidad = pr_watch.pull_identity(self.proj, PR)
        self.assertEqual(identidad["pr_title"], titulo)
        for ausente in (None, "", "   ", 123, [], {}):
            with self.subTest(title=ausente):
                datos = self._pr(titulo)
                datos["title"] = ausente
                with patch.object(pr_watch.subprocess, "run",
                                  return_value=R(0, "git@github.com:owner/app.git\n")), \
                     patch.object(pr_watch, "_gh", side_effect=self._consultar(datos)):
                    with self.assertRaises(ValueError) as ctx:
                        pr_watch.pull_identity(self.proj, PR)
                self.assertEqual(str(ctx.exception), "PR sin título verificable")


@lento('declara_parte sale del binario relay de verdad')
@integracion  # RUST-64: `register_pr` alcanza `declara_parte` sin doble unitario (D-329)
class RegistroExigePartesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        self.entry = {"id": PID, "project": self.project, "branch": "dev/MOTOR-X",
                      "base": "b" * 40, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_MOTOR-X",
                      "ticket": TICKET, "pm": "PM-test"}
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(status="delivered", commit=SHA, ticket=TICKET, pm="PM-test")
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)
        self.encolados = []
        self.completados = []
        for parche in (patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)}),
                       patch("core.projects.suelto")):
            parche.start()
            self.addCleanup(parche.stop)
        self.addCleanup(patch.stopall)

    def ticket(self, contenido):
        ruta = self.gestion / "epic-x" / "tickets" / f"{TICKET}.md"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(f"# {TICKET}\n\n{contenido}\n", encoding="utf-8")
        return ruta

    def sin_partes(self):
        self.ticket("Sin partes declaradas.")

    def con_partes(self):
        self.ticket("## Partes\n\n- MOTOR-X-1\n- MOTOR-X-2\n")

    def _completar(self, *args, **kwargs):
        self.completados.append((args, kwargs))
        return {"status": "delivered", "pr_head": HEAD}

    def _encolar(self, *args, **kwargs):
        self.encolados.append((args, kwargs))
        return {"id": "gate-1"}

    @contextlib.contextmanager
    def _parches(self, titulo):
        observado = {"pr": PR, "pr_head": HEAD, "pr_branch": "dev/MOTOR-X",
                     "pr_repo": "owner/app", "pr_title": titulo}
        parches = [
            patch.object(registro, "_entry", return_value=self.entry),
            patch.object(registro, "_pedidos_de_pr", return_value=[]),
            patch.object(registro, "_pr_registration", return_value=observado),
            patch.object(registro, "git", side_effect=lambda repo, *a:
                         "git@github.com:owner/app.git\n" if a[:1] == ("config",) else ""),
            patch.object(registro, "_traer_revision", return_value=None),
            patch.object(registro, "_cambia_matriz_harness", return_value=False),
            patch.object(registro, "_rechazo_congela", return_value=None),
            patch.object(registro, "_exigir_frontera", return_value=None),
            patch.object(registro, "_ancestor", return_value=True),
            patch.object(registro, "_rojo_sin_fix", return_value=None),
            patch("board.status.frenar", return_value=("ok", "")),
            patch("worktree.pr_watch.pull_identity", return_value={"pr_head": HEAD}),
            patch.object(pr_watch, "_gh", side_effect=lambda repo, *a: "owner/app\n"
                         if a[:2] == ("repo", "view") else json.dumps([[]])),
            patch("worktree.deploy.cupo", return_value=1),
            patch.object(registro, "completar", side_effect=self._completar),
            patch("gate.queue.encolar", side_effect=self._encolar),
        ]
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            yield observado

    def test_calificativo_pegado_al_id_sin_partes_rechaza(self):
        self.sin_partes()
        with self._parches("MOTOR-X (paso previo): puente"), \
             self.assertRaises(ValueError) as ctx:
            registro.register_pr(self.root, PID, PR, SHA)
        mensaje = str(ctx.exception)
        for trozo in RECHAZO:
            self.assertIn(trozo, mensaje)
        self.assertEqual(self.encolados, [])

    def test_marca_de_parte_sin_partes_rechaza(self):
        self.sin_partes()
        with self._parches("MOTOR-X: avanza (parte 1/2)"), \
             self.assertRaises(ValueError) as ctx:
            registro.register_pr(self.root, PID, PR, SHA)
        mensaje = str(ctx.exception)
        for trozo in ("## Partes", "parte 1/2", "no se corre el gate"):
            self.assertIn(trozo, mensaje)
        self.assertEqual(self.encolados, [])

    def test_calificativo_con_partes_declaradas_registra(self):
        self.con_partes()
        titulo = "MOTOR-X (paso previo): puente"
        self.assertEqual(cierre_pr.declara_parte(titulo, TICKET), "paso previo")
        with self._parches(titulo) as observado:
            salida = registro.register_pr(self.root, PID, PR, SHA)
            self.assertNotIn("pr_title", observado)
        self.assertEqual(salida["status"], "delivered")
        self.assertEqual(len(self.completados), 1)
        self.assertEqual(self.encolados, [])


if __name__ == "__main__":
    unittest.main()
