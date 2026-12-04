"""Candado CANDADOS-BASE-PR: mergear juzga los borrados contra el merge-base con origin/main.

Reproduce el rechazo fantasma de la PR 261: PR sincronizada con un main que
reescribió una aserción, gate registrado antes de sincronizar. La base vieja
(el main del gate, anterior a la sincronización) incluye en el diff lo que la
sincronización trajo de main y cuenta su reescritura como aserción borrada;
el merge-base no lista nada. El fix mueve la base al chokepoint:
`_candados_borrados` la calcula él mismo y ningún llamador se la pasa.

Todo con repos temporales del fixture; sin red ni checkout real.
"""
import ast
import inspect
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

from gate import runner as dw_gate  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402
from core import rust_puente  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
import repo_base as repo_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

TEST = "test('a', () => {\n  assert.ok(x > 0, 'positivo');\n  expect(y).toBe(1);\n});\n"
VIEJA = "expect(y).toBe(1);"


def _escaneo(repo, base, head):
    """(ruta, linea) del diff neto base..head: git + contrato + `relay gate`.

    Reemplazo del `locks.removed_net` borrado (RUST-41 R6): el mismo camino
    real que el chokepoint (`register.borrados_de_pr`), sin módulo Python.
    """
    diff = repo_fixture.ejecutar(repo, "diff", "--unified=3", base, head, "--")
    pruebas = contrato.pruebas_en_diff(diff, repo)
    if not pruebas:
        return []
    hallados = rust_puente.llamar("gate", {"op": "candado.escanear", "diff": diff,
                                           "referencia": head, "pruebas": pruebas})["hallados"]
    return [(h["ruta"], h["linea"]) for h in hallados]


def commit(repo, files, msg):
    for path, text in files.items():
        full = os.path.join(repo, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8") as f:
            f.write(text)
        repo_fixture.ejecutar(repo, "add", path)
    repo_fixture.ejecutar(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)
    return repo_fixture.ejecutar(repo, "rev-parse", "HEAD")


_PLANTILLA = None


def plantilla():
    """Plantilla perezosa del proceso: init + commit base en el primer uso.

    `setUpClass` corre fuera de un test y el vigilante de unitarios sigue
    apuntando al test que la carga (SinTemporalesTest): un `git init` ahí cae
    como proceso real de unitario. Construida dentro de un método de esta
    clase —marcada @integracion— el proceso queda en el test que lo permite.
    """
    global _PLANTILLA
    if _PLANTILLA is None or not os.path.isdir(_PLANTILLA[0]):
        repo = tempfile.mkdtemp()
        repo_fixture.ejecutar(repo, "init", "-q", "-b", "main")
        base = commit(repo, {"lib/a.test.ts": TEST}, "base")
        _PLANTILLA = (repo, base)
    return _PLANTILLA


def repo_nuevo(test):
    """Copia aislada de la plantilla perezosa: sin `git init` por test."""
    repo = tempfile.mkdtemp()
    test.addCleanup(shutil.rmtree, repo, True)
    origen, base = plantilla()
    repo_fixture.copiar(origen, repo)
    return repo, base


def fija_origin_main(repo, sha):
    """El mergear siempre trae origin/main: la ref existe al juzgar."""
    repo_fixture.ejecutar(repo, "update-ref", "refs/remotes/origin/main", sha)


@lento('repo git temporal: candados contra el merge-base de origin/main')
@salta_en_rapido
class CandadosBasePrTest(unittest.TestCase):
    @classmethod
    def tearDownClass(cls):
        global _PLANTILLA
        if _PLANTILLA is not None:
            shutil.rmtree(_PLANTILLA[0], True)
            _PLANTILLA = None

    def test_diagnostico_base_vieja_lista_lo_que_trajo_la_sincronizacion(self):
        # G = base del gate registrado antes de sincronizar; main1 reescribe
        # una aserción y el PR sincronizado la fusiona sin tocar ese test.
        repo, base = repo_nuevo(self)
        repo_fixture.ejecutar(repo, "checkout", "-qb", "pr")
        commit(repo, {"lib/nuevo.test.ts": "test('n', () => {\n  assert.ok(1);\n});\n"},
               "PR agrega test")
        repo_fixture.ejecutar(repo, "checkout", "-q", "main")
        main1 = commit(repo, {"lib/a.test.ts": TEST.replace("toBe(1)", "toBeDefined()")},
                       "main reescribe aserción")
        repo_fixture.ejecutar(repo, "checkout", "-q", "pr")
        repo_fixture.ejecutar(repo, "-c", "user.name=t", "-c", "user.email=t@t",
                              "merge", "-q", "-m", "sync con main", "main")
        head = repo_fixture.ejecutar(repo, "rev-parse", "HEAD")
        g = base  # lo que recibía `_candados_borrados` (el camino de mergear)
        vieja = _escaneo(repo, g, head)
        self.assertEqual(vieja, [("lib/a.test.ts", VIEJA)])
        mb = repo_fixture.ejecutar(repo, "merge-base", main1, head)
        self.assertEqual(mb, main1)
        self.assertEqual(_escaneo(repo, mb, head), [])

    def test_sincronizada_con_reescritura_de_main_no_rechaza(self):
        repo, _ = repo_nuevo(self)
        repo_fixture.ejecutar(repo, "checkout", "-qb", "pr")
        commit(repo, {"lib/nuevo.test.ts": "test('n', () => {\n  assert.ok(1);\n});\n"},
               "PR agrega test")
        repo_fixture.ejecutar(repo, "checkout", "-q", "main")
        main1 = commit(repo, {"lib/a.test.ts": TEST.replace("toBe(1)", "toBeDefined()")},
                       "main reescribe aserción")
        fija_origin_main(repo, main1)
        repo_fixture.ejecutar(repo, "checkout", "-q", "pr")
        repo_fixture.ejecutar(repo, "-c", "user.name=t", "-c", "user.email=t@t",
                              "merge", "-q", "-m", "sync con main", "main")
        head = repo_fixture.ejecutar(repo, "rev-parse", "HEAD")
        self.assertIsNone(dw_gate._candados_borrados(repo, head))

    def test_borrado_propio_rechaza_sin_sincronizar(self):
        repo, base = repo_nuevo(self)
        fija_origin_main(repo, base)
        repo_fixture.ejecutar(repo, "checkout", "-qb", "pr")
        commit(repo, {"lib/a.test.ts": TEST.replace("  expect(y).toBe(1);\n", "")},
               "PR borra aserción propia")
        head = repo_fixture.ejecutar(repo, "rev-parse", "HEAD")
        with self.assertRaisesRegex(ValueError, "candados"):
            dw_gate._candados_borrados(repo, head)
        self.assertEqual(dw_gate._candados_borrados(repo, head, "limpieza aprobada"),
                         "limpieza aprobada")

    def test_borrado_propio_rechaza_sincronizada(self):
        repo, base = repo_nuevo(self)
        repo_fixture.ejecutar(repo, "checkout", "-qb", "pr")
        commit(repo, {"lib/a.test.ts": TEST.replace("  expect(y).toBe(1);\n", "")},
               "PR borra aserción propia")
        repo_fixture.ejecutar(repo, "checkout", "-q", "main")
        main1 = commit(repo, {"lib/otro.test.ts": "test('o', () => {\n  assert.ok(2);\n});\n"},
                       "main agrega test ajeno")
        fija_origin_main(repo, main1)
        repo_fixture.ejecutar(repo, "checkout", "-q", "pr")
        repo_fixture.ejecutar(repo, "-c", "user.name=t", "-c", "user.email=t@t",
                              "merge", "-q", "-m", "sync con main", "main")
        head = repo_fixture.ejecutar(repo, "rev-parse", "HEAD")
        self.assertEqual(repo_fixture.ejecutar(repo, "merge-base", main1, head), main1)
        with self.assertRaisesRegex(ValueError, "candados"):
            dw_gate._candados_borrados(repo, head)
        self.assertEqual(dw_gate._candados_borrados(repo, head, "cambio de comportamiento"),
                         "cambio de comportamiento")

    def test_ningun_llamador_pasa_base(self):
        params = list(inspect.signature(dw_gate._candados_borrados).parameters)
        self.assertEqual(params, ["project", "head", "candados_ok"])
        raiz = Path(__file__).resolve().parents[3]
        for nombre in ("gate/runner.py", "worktree/close.py"):
            arbol = ast.parse((raiz / nombre).read_text(encoding="utf-8"))
            for nodo in ast.walk(arbol):
                if isinstance(nodo, ast.FunctionDef) and nodo.name == "_candados_borrados":
                    args = [a.arg for a in nodo.args.args]
                    self.assertNotIn("base", args, nombre)
                if isinstance(nodo, ast.Call) and getattr(nodo.func, "attr", "") == \
                        "_candados_borrados":
                    self.assertLessEqual(len(nodo.args), 3, nombre)
                    self.assertEqual(len(nodo.args), len(
                        [a for a in nodo.args if isinstance(a, ast.Name)]), nombre)


if __name__ == "__main__":
    unittest.main()
