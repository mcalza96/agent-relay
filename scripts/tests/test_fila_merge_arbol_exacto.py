"""FILA-MERGE-ARBOL-EXACTO · el árbol que se prueba es el árbol que entra a main.

Candados de GATE-SIMPLE (reglas R1 a R3): la completa corre sobre el commit
fusionado F y ese mismo F se empuja; si main avanza se prueba de nuevo; un solo
candado por proyecto. Git real con un remoto bare local como `origin` y el gate
real sobre el ecosistema falso (`fixtures/eco_falso`); solo `gh` es un doble.
"""
import json
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import os
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(HERE))
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import repo_base  # noqa: E402
from worktree import close as dw_cierre; from gate import merge_row as fila_merge  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True  # recorre scripts/: lo exige el protocolo de tests
FIXTURA = HERE / "fixtures" / "eco_falso"


def _git(repo, *args):
    return repo_base.ejecutar(repo, *args)


@integracion
class FilaMergeArbolExactoTest(unittest.TestCase):

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="fila-merge-plantilla-")
        base = Path(cls.tmp_plantilla.name)
        project = base / "app"
        repo_base.clonar(project)
        repo_base.escribir_config(project, "[user]\n\temail = fixture@test\n\tname = Fixture\n")
        gate = f"sh {shlex.quote(str(FIXTURA / 'correr.sh'))} ."
        config_local(project).write_text(
            f'gestion = "{base / "gestion"}"\ngate = "{gate}"\njunit = "resultados.xml"\n',
            encoding="utf-8")
        shutil.copy(FIXTURA / "ejemplo_ok.prueba", project)
        # Verde en cada rama por separado; rojo si las dos marcas coexisten (sin archivos en común).
        (project / "juntas.prueba").write_text(
            "#!/bin/sh\nif [ -e de_a.txt ] && [ -e de_b.txt ]; then exit 1; fi\nexit 0\n", encoding="utf-8")
        repo_base.ejecutar(project, "add", ".")
        repo_base.ejecutar(project, "commit", "-qm", "base")
        bare = base / "origin.git"
        subprocess.run(["git", "init", "-q", "--bare", str(bare)], check=True, capture_output=True)
        repo_base.configurar_remote(project, str(bare))
        repo_base.ejecutar(project, "push", "-q", "origin", "main")
        cls.tpl_project = project
        cls.tpl_bare = bare

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.bare = base / "origin.git"
        repo_base.clonar(self.project, origen=self.tpl_project)
        repo_base.clonar(self.bare, origen=self.tpl_bare)
        repo_base.configurar_remote(self.project, str(self.bare))
        # El .scrum.toml de la plantilla apunta a su gestion: se reescribe a la de este test.
        gate = f"sh {shlex.quote(str(FIXTURA / 'correr.sh'))} ."
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\ngate = "{gate}"\njunit = "resultados.xml"\n', encoding="utf-8")
        _git(self.project, "add", ".agent-relay/local.toml")
        _git(self.project, "commit", "-qm", "gestion del test")
        self.heads = {}
        self.prs = {}

    def _pr(self, numero, archivo):
        """PR `numero` desde la base actual de main, con un solo archivo propio."""
        _git(self.project, "checkout", "-qb", f"pr{numero}", "origin/main")
        (self.project / archivo).write_text("x\n", encoding="utf-8")
        _git(self.project, "add", "-A")
        _git(self.project, "commit", "-qm", f"PR {numero}")
        head = _git(self.project, "rev-parse", "HEAD")
        _git(self.project, "push", "-q", "origin", f"pr{numero}")
        _git(self.project, "checkout", "-q", "main")
        self.heads[numero] = head
        return head

    def _main_remoto(self):
        return _git(self.bare, "rev-parse", "refs/heads/main")

    def _gh(self, repo, *args):
        if args[:2] != ("pr", "view"):
            raise AssertionError(f"gh inesperado: {args!r}")
        numero = int(args[2])
        head = self.heads[numero]
        mergeada = subprocess.run(["git", "-C", str(self.bare), "merge-base", "--is-ancestor", head, "refs/heads/main"]
                                  ).returncode == 0
        return json.dumps({"state": "MERGED" if mergeada else "OPEN",
                           "mergeCommit": {"oid": self._main_remoto()} if mergeada else None,
                           "headRefOid": head, "headRefName": f"pr{numero}",
                           "headRepositoryOwner": {"login": "dueno"}, "title": f"Titulo {numero}"})

    def _mergear(self, numero, **extra):
        head = self.heads[numero]
        return dw_cierre._merge_pr(str(self.project), numero, lambda: head, ticket=f"T-{numero}", **extra)

    def _padres_y_asunto(self, sha):
        return (_git(self.bare, "rev-parse", f"{sha}^1"), _git(self.bare, "rev-parse", f"{sha}^2"),
                _git(self.bare, "log", "-1", "--format=%s", sha), _git(self.bare, "rev-parse", f"{sha}^{{tree}}"))

    def _filas_mergear_ok(self):
        filas = [json.loads(l) for l in (self.gestion / ".sesiones" / "gates.jsonl").read_text().splitlines()]
        return [f for f in filas if f.get("etapa") == "mergear" and f.get("resultado") == "ok"]

    def _con_dobles(self):
        import contextlib
        pila = contextlib.ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(patch.object(pr_watch, "_gh", side_effect=self._gh))
        pila.enter_context(patch.object(dw_cierre, "_exigir_aprobacion", return_value=[]))
        pila.enter_context(patch.object(dw_cierre, "_actualizar_skill_instalada", return_value=None))
        pila.enter_context(patch.object(fila_merge, "ESPERA_CONFIRMACION_S", 0.0))
        return pila

    @lento("git real + gate sh: dos PR sin archivos en común que juntas rompen")
    def test_dos_pr_sin_archivos_comunes_que_juntas_rompen_la_segunda_sale_roja(self):
        """Hoy la PR atrasada sin solape prueba su head (verde) y GitHub fabrica un árbol sin probar."""
        self._pr(1, "de_a.txt")
        self._pr(2, "de_b.txt")
        self._con_dobles()
        sha = self._mergear(1)
        self.assertEqual(sha, self._main_remoto())
        antes = self._main_remoto()
        with self.assertRaises(ValueError) as ctx:
            self._mergear(2)  # atrasada: su head es verde, la fusión con la PR 1 no
        self.assertIn("eco > juntas", str(ctx.exception))
        self.assertEqual(self._main_remoto(), antes)  # R2: nada sin completa verde sube a main

    @lento("git real + gate sh: F es el commit probado y el que entra a main")
    def test_el_commit_probado_es_el_que_entra_con_mensaje_y_padres_de_github(self):
        head = self._pr(1, "de_a.txt")
        self._con_dobles()
        main_antes = self._main_remoto()
        sha = self._mergear(1)
        padre_main, padre_pr, asunto, arbol = self._padres_y_asunto(sha)
        self.assertEqual(self._main_remoto(), sha)
        self.assertEqual((padre_main, padre_pr), (main_antes, head))
        self.assertEqual(asunto, "Merge pull request #1 from dueno/pr1")
        self.assertEqual([f["tree"] for f in self._filas_mergear_ok()], [arbol])

    @lento("el drenador lee y escribe la cola de la gestión en disco")
    def test_el_drenador_reclama_merges_en_paralelo_hasta_el_tope(self):
        gestion = str(self.gestion)
        base = {"id": "", "tipo": "merge", "sha": "s", "proyecto": str(self.project), "seq": 0}
        cola = os.path.join(gestion, ".sesiones", "gate-cola.jsonl")
        os.makedirs(os.path.dirname(cola), exist_ok=True)

        def reclama(*pedidos):
            with open(cola, "w", encoding="utf-8") as f:
                f.writelines(json.dumps(dict(base, seq=i, **p)) + "\n" for i, p in enumerate(pedidos))
            with patch.object(gate_cola, "_concurrencia", return_value=2), \
                    patch.object(gate_cola, "_carga_alta", return_value=False):
                fila = gate_cola._reclamar(gestion)
            return fila and fila["id"]

        self.assertEqual(reclama(dict(id="m1", estado="corriendo", pr=1), dict(id="m2", estado="encolado", pr=2),
                                 dict(id="e1", tipo="entrega", estado="encolado")), "m2")  # el 2.º merge ya no espera
        self.assertEqual(reclama(dict(id="m1", estado="corriendo", pr=1), dict(id="m2", estado="corriendo", pr=2),
                                 dict(id="e1", tipo="entrega", estado="encolado")), "e1")  # al tope, solo la entrega pasa
        self.assertIsNone(reclama(dict(id="m1", estado="corriendo", pr=1), dict(id="m2", estado="corriendo", pr=2),
                                  dict(id="m3", estado="encolado", pr=3)))  # al tope sin otra clase, nadie más

if __name__ == "__main__":
    unittest.main()
