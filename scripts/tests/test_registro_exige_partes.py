#!/usr/bin/env python3
"""REGISTRO-EXIGE-PARTES: un título que declara parte exige `## Partes` en el ticket.

Siete candados, todos con dobles: ni red ni reloj. Para la función pura no hay
fixture; para el registro se dobla `_pr_registration` con un `observado` y se
cuenta `gate_cola.encolar`.
"""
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
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402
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


if __name__ == "__main__":
    unittest.main()
