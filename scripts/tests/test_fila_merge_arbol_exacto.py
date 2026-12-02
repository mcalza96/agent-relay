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

    def _main_avanza(self, nombre):
        """Alguien más empuja a main: origin/main se mueve."""
        _git(self.project, "checkout", "-q", "main")
        (self.project / nombre).write_text("otro\n", encoding="utf-8")
        _git(self.project, "add", "-A")
        _git(self.project, "commit", "-qm", "main avanza")
        _git(self.project, "push", "-q", "origin", "main")

    def _gate_que_deja_avanzar_main(self, probados, cuando):
        """Gate real que, tras la prueba número `cuando` (o siempre si es None), deja avanzar main."""
        real = dw_cierre.gate

        def gate(project, sha, *a, **k):
            probados.append(sha)
            resultado = real(project, sha, *a, **k)
            if cuando is None or len(probados) == cuando:
                self._main_avanza(f"ajeno{len(probados)}.txt")
            return resultado
        return gate

    def _padres_y_asunto(self, sha):
        return (_git(self.bare, "rev-parse", f"{sha}^1"), _git(self.bare, "rev-parse", f"{sha}^2"),
                _git(self.bare, "log", "-1", "--format=%s", sha), _git(self.bare, "rev-parse", f"{sha}^{{tree}}"))

    def _arbol_de(self, repo, sha):
        """Árbol de un commit que existe en `repo` (el F rancio solo vive en local)."""
        return _git(repo, "rev-parse", f"{sha}^{{tree}}")

    def _archivos_de(self, repo, sha):
        return _git(repo, "ls-tree", "-r", "--name-only", sha)

    def _filas_mergear_ok(self):
        filas = [json.loads(l) for l in (self.gestion / ".sesiones" / "gates.jsonl").read_text().splitlines()]
        return [f for f in filas if f.get("etapa") == "mergear" and f.get("resultado") == "ok"]

    def _hilo_merge(self, numero, buzon, estado):
        """Un merge de un buzón de PM; anota cuántos están dentro de la fusión a la vez."""
        def correr():
            try:
                estado["entradas"].append(
                    self._mergear(numero, post_merge={"root": f"{self.tmp.name}/{buzon}", "pm": buzon}))
            except ValueError as exc:  # la segunda puede salir roja; aquí importa solo el turno
                estado["errores"].append(str(exc))
        hilo = threading.Thread(target=correr)
        hilo.start()
        return hilo

    def _fusion_con_ventana(self, estado):
        real = fila_merge.fusion

        def fusion(*a, **k):
            with estado["lock"]:
                estado["dentro"] += 1
                estado["maximo"] = max(estado["maximo"], estado["dentro"])
            threading.Event().wait(0.4)  # ventana en la que el otro merge entraría sin candado de proyecto
            try:
                return real(*a, **k)
            finally:
                with estado["lock"]:
                    estado["dentro"] -= 1
        return fusion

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

    @lento("git real + gate sh: main avanza entre la prueba y el push")
    def test_main_avanza_entre_la_prueba_y_el_push_se_prueba_de_nuevo(self):
        self._pr(1, "de_a.txt")
        self._con_dobles()
        probados = []
        with patch.object(dw_cierre, "gate", side_effect=self._gate_que_deja_avanzar_main(probados, 1)):
            sha = self._mergear(1)
        self.assertEqual(len(probados), 2)  # el primer F no se empujó sin volver a probar
        self.assertNotEqual(probados[0], probados[1])
        self.assertEqual(sha, probados[1])
        self.assertEqual(self._main_remoto(), probados[1])
        self.assertNotEqual(self._main_remoto(), probados[0])

    @lento("git real + gate sh: avance externo rearma la cadena desde la primera F")
    def test_avance_externo_rearma_desde_la_primera_f_y_entra(self):
        """Sin reintento ciego: un avance externo rearma (una reprueba) y entra."""
        self._pr(1, "de_a.txt")
        self._con_dobles()
        probados = []
        with patch.object(dw_cierre, "gate", side_effect=self._gate_que_deja_avanzar_main(probados, 1)):
            sha = self._mergear(1)
        self.assertEqual(len(probados), 2)  # F sobre M0 y F' sobre el main avanzado
        self.assertNotEqual(probados[0], probados[1])
        arbol_viejo = self._arbol_de(self.project, probados[0])
        arbol_nuevo = self._arbol_de(self.project, probados[1])
        self.assertNotEqual(arbol_viejo, arbol_nuevo)
        # F' se rearmó sobre el main avanzado: trae el archivo ajeno.
        self.assertNotIn("ajeno1.txt", self._archivos_de(self.project, probados[0]))
        self.assertIn("ajeno1.txt", self._archivos_de(self.project, probados[1]))
        self.assertEqual(sha, probados[1])
        self.assertEqual(self._main_remoto(), probados[1])

    @lento("git real: dos merges de buzones distintos del mismo proyecto")
    def test_fusiones_en_paralelo_y_empuje_en_orden(self):
        """COLA-ANTICIPADA: las fusiones ya no se serializan; el empuje sigue en orden."""
        self._pr(1, "de_a.txt")
        self._pr(2, "de_b.txt")
        self._con_dobles()
        estado = {"dentro": 0, "maximo": 0, "lock": threading.Lock(),
                  "errores": [], "entradas": []}
        with patch.object(fila_merge, "fusion", side_effect=self._fusion_con_ventana(estado)):
            hilos = [self._hilo_merge(1, "buzon-a", estado), self._hilo_merge(2, "buzon-b", estado)]
            for h in hilos:
                h.join()
        self.assertEqual(estado["maximo"], 2)  # las dos fusiones corren a la vez
        # Una entró; la otra, rearmada sobre la primera, trae ambas marcas y sale roja.
        self.assertEqual(len(estado["entradas"]), 1)
        self.assertEqual(len(estado["errores"]), 1)
        self.assertIn("juntas", estado["errores"][0])
        self.assertEqual(self._main_remoto(), estado["entradas"][0])
        self.assertTrue((self.gestion / ".sesiones" / "merge.lock").is_file())

    @lento("el drenador lee y escribe la cola de la gestión en disco")
    def test_el_drenador_reclama_merges_en_paralelo_hasta_el_tope(self):
        gestion = str(self.gestion)
        base = {"id": "", "tipo": "merge", "sha": "s", "project": str(self.project)}
        pedidos = [dict(base, id="m1", estado="corriendo", pr=1), dict(base, id="m2", estado="encolado", pr=2),
                   dict(base, id="e1", tipo="entrega", estado="encolado")]
        with patch.object(gate_cola, "_leer", return_value=pedidos), patch.object(gate_cola, "_escribir"), \
                patch.object(gate_cola, "_concurrencia", return_value=2):
            self.assertEqual(gate_cola._reclamar(gestion)["id"], "m2")  # el 2.º merge ya no espera
            pedidos = [dict(base, id="m1", estado="corriendo", pr=1), dict(base, id="m2", estado="corriendo", pr=2),
                       dict(base, id="e1", tipo="entrega", estado="encolado")]
        with patch.object(gate_cola, "_leer", return_value=pedidos), patch.object(gate_cola, "_escribir"), \
                patch.object(gate_cola, "_concurrencia", return_value=2):
            self.assertEqual(gate_cola._reclamar(gestion)["id"], "e1")  # al tope, solo la entrega pasa
            pedidos = [dict(base, id="m1", estado="corriendo", pr=1), dict(base, id="m2", estado="corriendo", pr=2),
                       dict(base, id="m3", estado="encolado", pr=3)]
        with patch.object(gate_cola, "_leer", return_value=pedidos), patch.object(gate_cola, "_escribir"), \
                patch.object(gate_cola, "_concurrencia", return_value=2):
            self.assertIsNone(gate_cola._reclamar(gestion))  # al tope sin otra clase, nadie más


if __name__ == "__main__":
    unittest.main()
