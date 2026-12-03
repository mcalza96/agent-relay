"""DREAM-F6: tablero HTML estatico de avances y metricas (solo lectura, stdlib).

Fixtures por fuente (STATUS con fila que espera al dueno, metricas con firmas
por clase, wakes/bloqueos de ejemplo, PR abiertos simulados) + ausente por
fuente (quitar la fuente: la vista la marca ausente en vez de romperse).

Rojo sin el cambio: sin `scripts/tablero_dream.py` este modulo no importa y
todos los tests fallan en coleccion. Cada ausente es rojo si el codigo levanta
en vez de marcar ausente (verificado: el primer run fue sin el modulo).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from unittest.mock import patch
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.join(HERE, "..", "..")
import worktree.pr_watch as pr_watch  # noqa: E402
import observe.dream_board as tablero_dream  # noqa: E402
from core.paths import ruta_vieja  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
STATUS_OK = (
    CABECERA
    + "| DREAM-F6 vista HTML | archivo | DREAM-F3 closed | reported | dev DREAM-F6 | epic-dream/reports/DREAM-F6.md | 2026-11-18 |\n"
    + "| DREAM-F4 evaluacion | archivo | DREAM-F3 closed | in progress | dev DREAM-F4 | epic-dream/prompts/DREAM-F4-dev.md | 2026-11-18 |\n"
    + "| DREAM-F1 archivo | archivo | - | closed 2026-11-18 | dev DREAM-F1 | epic-dream/reports/DREAM-F1.md | 2026-11-18 |\n"
)
USO_CLI = {"clase": "uso_cli", "clave": "dev_worktree.py entregar", "n": 1}
REP = {"clase": "repeticion", "clave": "pytest <wt> obs:abcd1234", "n": 4}
WAKES = ("2026-11-18 22:32 -0300 PM-calidad woke ses_abc for M-83 M-84\n"
         "2026-11-18 22:33 -0300 PO woke ses_def for M-182\n")
BLOQUEOS = ('2026-11-19T01:32:45.873Z ses_aaa "git stash -u" git-stash checkout principal\n'
            '2026-11-19T01:33:03.842Z ses_bbb "sleep 120 && tail x" sleep-umbral sleep 120 > 5\n')


def _pull(number=7, sha="c" * 40):
    return {"number": number, "state": "open", "draft": False,
            "title": "Tablero visible",
            "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
            "head": {"sha": sha},
            "html_url": f"https://github.com/owner/app/pull/{number}"}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.repo = os.path.join(self.tmp.name, "app")
        os.makedirs(os.path.join(self.gestion, "epic-dream"))
        os.makedirs(self.repo)
        subprocess.run(["git", "init", "-q", self.repo], check=True)
        subprocess.run(["git", "-C", self.repo, "remote", "add", "origin",
                        "https://github.com/owner/app.git"], check=True)
        self.repo_art = os.path.join(self.tmp.name, "salida.html")

    def status(self, texto=STATUS_OK):
        with open(os.path.join(self.gestion, "epic-dream", "STATUS.md"),
                  "w", encoding="utf-8") as f:
            f.write("# STATUS epica DREAM\n\n" + texto)

    def metricas(self, filas):
        base = os.path.join(self.gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "metricas.jsonl"), "a",
                  encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def wakes(self, texto=WAKES):
        os.makedirs(os.path.join(self.gestion, "inbox"), exist_ok=True)
        with open(os.path.join(self.gestion, "inbox", ".wakes.log"),
                  "w", encoding="utf-8") as f:
            f.write(texto)

    def bloqueos(self, texto=BLOQUEOS):
        os.makedirs(os.path.join(self.gestion, "inbox"), exist_ok=True)
        with open(os.path.join(self.gestion, "inbox", ".bloqueos.log"),
                  "w", encoding="utf-8") as f:
            f.write(texto)

    def fila(self, sid, ticket, firmas):
        return {"gen_ai.conversation.id": sid, "titulo": f"dev {ticket}",
                "rol": "dev", "ticket": ticket,
                "inicio": "2026-11-18T09:33:06-03:00", "firmas": firmas,
                "archivo": f".sesiones/2026-11/{sid}.jsonl.gz", "esquema": 1}

    def gh_ok(self):
        def fake(repo, *args):
            if args[0] == "repo":
                return "owner/app\n"
            return json.dumps([[ _pull() ]])
        return patch.object(pr_watch, "_gh", side_effect=fake)

    def todo_ok(self):
        self.status()
        self.metricas([self.fila("ses_a", "DREAM-F1", [USO_CLI]),
                       self.fila("ses_b", "DREAM-F2", [USO_CLI, REP])])
        self.wakes()
        self.bloqueos()

    def sin_origin(self):
        """Quita el remote del fixture (git del helper, no del test: regla T1)."""
        subprocess.run(["git", "-C", self.repo, "remote", "remove", "origin"],
                       check=True)

    def generar(self, repo=None):
        with self.gh_ok():
            return tablero_dream.generar(
                self.gestion, self.repo if repo is None else repo,
                self.repo_art)

    def html(self):
        with open(self.repo_art, encoding="utf-8") as f:
            return f.read()


@salta_en_rapido
@lento('git y gh simulados: genera el tablero sobre un repo temporal')
class PositivoTest(Base):
    def test_status_muestra_lineas_y_espera_al_dueno(self):
        self.todo_ok()
        self.generar()
        texto = self.html()
        self.assertIn("DREAM-F6", texto)
        self.assertIn("reported", texto)
        self.assertIn("espera al due\u00f1o", texto)
        self.assertIn("in progress", texto)

    def test_metricas_agrega_firmas_por_clase(self):
        self.todo_ok()
        self.generar()
        texto = self.html()
        self.assertIn("uso_cli", texto)
        self.assertIn("dev_worktree.py entregar", texto)
        self.assertIn("repeticion", texto)

    def test_wakes_recientes(self):
        self.todo_ok()
        self.generar()
        texto = self.html()
        self.assertIn("PM-calidad", texto)
        self.assertIn("woke ses_abc for M-83 M-84", texto)

    def test_bloqueos_recientes(self):
        self.todo_ok()
        self.generar()
        texto = self.html()
        self.assertIn("git-stash", texto)
        self.assertIn("ses_aaa", texto)

    def test_prs_abiertos_simulados(self):
        self.todo_ok()
        self.generar()
        texto = self.html()
        self.assertIn("pull/7", texto)
        self.assertIn("Tablero visible", texto)


@salta_en_rapido
@lento('git real: quita fuentes del repo temporal y genera el tablero')
class AusenteTest(Base):
    def test_sin_status_marca_ausente_y_no_rompe(self):
        self.todo_ok()
        os.unlink(os.path.join(self.gestion, "epic-dream", "STATUS.md"))
        self.generar()
        self.assertIn("ausente", self.html().lower())

    def test_sin_metricas_marca_ausente_y_no_rompe(self):
        self.status()
        self.wakes()
        self.bloqueos()
        self.generar()
        self.assertIn("ausente", self.html().lower())

    def test_sin_wakes_marca_ausente_y_no_rompe(self):
        self.todo_ok()
        os.unlink(os.path.join(self.gestion, "inbox", ".wakes.log"))
        self.generar()
        self.assertIn("ausente", self.html().lower())

    def test_sin_bloqueos_marca_ausente_y_no_rompe(self):
        self.todo_ok()
        os.unlink(os.path.join(self.gestion, "inbox", ".bloqueos.log"))
        self.generar()
        self.assertIn("ausente", self.html().lower())

    def test_sin_gh_marca_ausente_y_no_rompe(self):
        self.todo_ok()
        with patch.object(pr_watch, "_gh", side_effect=ValueError("GitHub 503")):
            tablero_dream.generar(self.gestion, self.repo, self.repo_art)
        self.assertIn("ausente", self.html().lower())

    def test_sin_origin_no_consulta_red_y_marca_ausente(self):
        self.todo_ok()
        self.sin_origin()
        self.generar()
        self.assertIn("ausente", self.html().lower())


@salta_en_rapido
@lento('CLI real: intérprete hijo invoca tablero_dream con --repo y --salida')
class CliTest(Base):
    def _cli(self):
        """CLI del tablero en intérprete hijo (git/CLI del helper, no del test)."""
        return subprocess.run(
            [sys.executable, str(ruta_vieja("relay")), "tablero_dream",
             self.gestion, "--repo", self.repo, "--salida", self.repo_art],
            capture_output=True, text=True, cwd=RAIZ, timeout=60)

    def test_cli_escribe_salida_y_resume(self):
        self.todo_ok()
        with self.gh_ok():
            r = self._cli()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("tablero:", r.stdout)
        self.assertTrue(os.path.isfile(self.repo_art))


if __name__ == "__main__":
    unittest.main()
