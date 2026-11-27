"""Candados GATE-DOS-NIVELES: la entrega corre lo rápido y lo afectado; el merge corre todo.

- La entrega con diff de un módulo corre solo sus tests (fila `modo:
  incremental` con los `modulos`); el registro corre la misma selección sobre
  el head exacto (SUITE-AL-MERGEAR) y la completa la corre mergear.
- La entrega que toca COMPARTIDOS o un no-.py corre completa.
- Ningún camino encola `tipo="post-merge"`: el tipo ya no existe en NIVEL,
  `encolar` lo rechaza y no quedan lectores del gate de main.
- El último verde de main lee la fila completa del registro o del retoque
  cuyo árbol es el de main; si no la hay, lo dice.
- La fila de caché por árbol la escribe el gate, no el post-merge (reemplazo
  del candado 1 de test_post_merge_fila.py) y `scrum-gate-verde` se marca en
  un solo punto de scripts/dw (reemplazo del candado 2).

Unitarios con dobles: ni un proceso real (git, el gate y Popen son dobles).
"""
import ast
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import gate_cola  # noqa: E402
import _junit_falso  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from dw import gate as dw_gate  # noqa: E402

CANDADO_GLOBAL = True  # AST de scripts/dw


def _proyecto_descubrimiento(base: Path):
    """(project, gestion): proyecto falso con gate por descubrimiento."""
    project = str(base / "app")
    os.makedirs(project, exist_ok=True)
    gest = str(base / "gestion")
    os.makedirs(gest, exist_ok=True)
    Path(project, ".scrum.toml").write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gest)
    return project, gest


class GitDoble:
    """git falso para la selección: un prod cambiado y dos tests, uno afectado."""

    def __init__(self, cambiados, contenidos, desde="b" * 40, arbol="e" * 40):
        self.cambiados = cambiados
        self.contenidos = contenidos
        self.desde = desde
        self.arbol = arbol

    def __call__(self, project, *args):
        a = list(args)
        if a[:2] == ["rev-parse", "refs/remotes/origin/main"]:
            return "c" * 40
        if a[0] == "rev-parse" and len(a) == 2 and a[1].endswith("^{commit}"):
            return a[1][:-9]
        if a[0] == "rev-parse" and len(a) == 2 and a[1].endswith("^{tree}"):
            return self.arbol
        if a[0] == "merge-base":
            return self.desde
        if a[:3] == ["diff", "--name-only", "--no-renames"]:
            return "\n".join(self.cambiados) + ("\n" if self.cambiados else "")
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return "\n".join(sorted(self.contenidos)) + "\n"
        if a[0] == "show":
            ref, _, ruta = a[1].partition(":")
            try:
                return self.contenidos[ruta]
            except KeyError:
                raise AssertionError(f"show inesperado: {a!r}")
        raise AssertionError(f"git inesperado: {a!r}")


CONTENIDOS_UN_MODULO = {
    "prod_foo.py": "VALOR = 1\n",
    "tests/test_foo.py": "import unittest\nimport prod_foo\n",
    "tests/test_otro.py": "import unittest\n",
    "scripts/tests/__init__.py": "",
}


class SeleccionTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)

    @contextlib.contextmanager
    def _seleccion(self, cambiados):
        project, _ = _proyecto_descubrimiento(Path(self.temp.name))
        git = GitDoble(cambiados, CONTENIDOS_UN_MODULO)
        compartidos = {"scripts/dev_worktree.py", "scripts/tests/__init__.py",
                       "scripts/tests/integracion.py", "scripts/verificar-commit.sh", ".scrum.toml"}
        from dw import contrato
        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(contrato, "compartidos", return_value=compartidos), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s):
            yield project

    def test_entrega_un_modulo_corre_solo_sus_tests(self):
        # Rojo sin el fix: la entrega con diff de un módulo corría la suite
        # completa; ahora la selección es incremental con los módulos.
        with self._seleccion(["prod_foo.py"]) as project:
            seleccion = dw_gate._seleccion_gate(project, None, "a" * 40, None)
        self.assertEqual(seleccion[0], "incremental")
        self.assertEqual(seleccion[2], ["test_foo"])

    def test_entrega_compartidos_o_no_py_corre_completa(self):
        # COMPARTIDOS y los no-.py son invisibles al grafo: suite completa.
        for cambiados, motivo in ((["scripts/dev_worktree.py"], "el diff toca COMPARTIDOS"),
                                  (["docs/nota.md"], "el diff toca no-.py")):
            with self._seleccion(cambiados) as project:
                self.assertEqual(dw_gate._seleccion_gate(project, None, "a" * 40, None),
                                 ("completa", motivo))

    def test_gate_registro_de_entrega_despacha_incremental(self):
        # La entrega usa `_seleccion_gate`: con un módulo, incremental con sus
        # módulos y sin llamar al gate completo.
        with self._seleccion(["prod_foo.py"]) as project:
            with patch.object(dw_gate, "gate",
                              side_effect=AssertionError("entrega: sin suite completa")) as completa, \
                 patch.object(dw_gate, "_gate_incremental",
                              return_value="a" * 40) as incremental:
                dw_gate._gate_registro(project, "a" * 40, None, ticket="T-1")
        completa.assert_not_called()
        incremental.assert_called_once()
        self.assertEqual(incremental.call_args[0][2], ["test_foo"])

    def test_gate_registro_de_entrega_compartidos_despacha_completa(self):
        # Con COMPARTIDOS la entrega cae a la suite completa.
        with self._seleccion(["scripts/dev_worktree.py"]) as project:
            with patch.object(dw_gate, "gate", return_value="a" * 40) as completa, \
                 patch.object(dw_gate, "_gate_incremental",
                              side_effect=AssertionError("compartidos: sin incremental")) as incremental:
                dw_gate._gate_registro(project, "a" * 40, None, ticket="T-1")
        incremental.assert_not_called()
        completa.assert_called_once()

    def test_incremental_no_marca_el_verde_del_arbol(self):
        # El verde por árbol se reserva a la suite completa: si el incremental
        # lo marcara, el registro reutilizaría el verde sin correr completa.
        base = Path(self.temp.name)
        project = str(base / "app")
        os.makedirs(project)
        Path(project, ".scrum.toml").write_text(
            'gate = "python3 -m unittest discover -s tests"\n'
            'junit = "reports/junit.xml"\n')
        gitdir = base / "gitdir"
        gitdir.mkdir()

        def git(repo, *args):
            a = list(args)
            if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
                return "e" * 40
            if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
                return str(gitdir)
            raise AssertionError(f"git inesperado: {a!r}")

        def corre(*_a, **_k):
            return 0, "Ran 1 test in 0.001s\n\nOK\n", (_junit_falso.resumen(), [])

        filas = []
        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: filas.append(f)), \
             patch.object(dw_gate, "_correr_en_temporal", side_effect=corre), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            dw_gate._gate_incremental(project, "a" * 40, ["test_a"], "b" * 40)
        self.assertEqual(filas[-1]["modo"], "incremental")
        self.assertFalse((gitdir / "scrum-gate-verde").is_file())


class WorkerTest(unittest.TestCase):
    def _pedido(self, tipo, **kw):
        pedido = {"id": "G-1", "seq": 1, "project": "/tmp/app", "sha": "a" * 40,
                  "ticket": "T-1", "pr": None, "clase": "mejora", "quien": "PM-x",
                  "tipo": tipo, "etapa": "entrega" if tipo == "entrega" else None,
                  "gate_base": None, "estado": "encolado", "root": "/tmp/gestion/inbox",
                  "request_id": "T-1--PM-x--001",
                  "observado": {"pr_head": "a" * 40}, "data": {},
                  "base_previo": None, "excepcion": None}
        pedido.update(kw)
        return pedido

    def test_entrega_del_worker_usa_seleccion_y_no_completa(self):
        # El worker de entrega corre `_gate_registro`, no el gate completo.
        with patch.object(dw_gate, "_gate_registro",
                          return_value="a" * 40) as registro, \
             patch.object(dw_gate, "con_main", side_effect=lambda p, sha: sha), \
             patch.object(dw_gate, "gate",
                          side_effect=AssertionError("entrega: sin suite completa")), \
             patch.object(dw_entrega, "completar",
                          return_value={"status": "delivered"}), \
             patch.object(dw_entrega, "pedido_vivo", return_value={}):
            self.assertEqual(gate_cola._ejecutar_entrega(self._pedido("entrega")), ("ok", ""))
        registro.assert_called_once()

    def test_registro_del_worker_corre_seleccion_aunque_difiera_un_modulo(self):
        # SUITE-AL-MERGEAR: el registro pasa por `_gate_registro` (selección de
        # la entrega sobre el head exacto); la completa la corre mergear.
        import despliegue
        import focus
        import pr_watch
        from dw import nucleo as dw_nucleo
        from dw import registro as dw_registro
        pedido = self._pedido("registro", pr=7)
        pedido["etapa"] = None

        def git(repo, *args):
            a = list(args)
            if a[0] == "fetch":
                return ""
            if a == ["rev-parse", "refs/remotes/origin/main"]:
                return "c" * 40
            raise AssertionError(f"git inesperado: {a!r}")

        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(dw_gate, "_seleccion_gate",
                          return_value=("incremental", "b" * 40, ["test_foo"])) as seleccion, \
             patch.object(dw_gate, "_gate_incremental",
                          return_value="a" * 40) as incremental, \
             patch.object(dw_gate, "gate",
                          side_effect=AssertionError("registro: sin suite completa")), \
             patch.object(dw_nucleo, "_entry", return_value={"ticket": "T-1"}), \
             patch.object(dw_nucleo, "_ruta_ticket", return_value="/tmp/t"), \
             patch.object(focus, "clase_ticket", return_value="mejora"), \
             patch.object(pr_watch, "pull_identity",
                          return_value={"pr_head": "a" * 40}), \
             patch.object(dw_registro, "completar", return_value={}), \
             patch.object(dw_registro, "_cambia_matriz_harness", return_value=False), \
             patch.object(despliegue, "cupo", return_value={"estado": "ok"}):
            self.assertEqual(gate_cola._ejecutar_registro(pedido), ("ok", ""))
        seleccion.assert_called_once()
        incremental.assert_called_once()
        args, kw = incremental.call_args
        self.assertEqual((args[1], args[2], args[3], kw.get("pr")),
                         ("a" * 40, ["test_foo"], "b" * 40, 7))


class SinPostMergeTest(unittest.TestCase):
    def test_nivel_sin_post_merge(self):
        self.assertEqual(gate_cola.NIVEL, {"merge": 0, "registro": 1, "entrega": 2})

    def test_encolar_rechaza_post_merge(self):
        with self.assertRaisesRegex(ValueError, "tipo de gate desconocido"):
            gate_cola.encolar("/tmp/app", sha="a" * 40, tipo="post-merge")

    def test_sin_caminos_al_gate_de_main(self):
        # Borrado con reemplazo: ya no hay lanzador ni lector del gate de main,
        # y ningún literal de código nombra el tipo o la etapa del post-merge
        # (la prosa histórica de docstrings y comentarios no cuenta; el
        # parámetro `post_merge` que sigue lleva root/pm para la skill y la
        # aprobación, no un gate).
        import dev_worktree  # noqa: F401
        from dw import cierre as dw_cierre
        for modulo, nombre in ((dw_cierre, "_lanzar_main_post_merge"),
                               (dw_gate, "gate_main_post_merge"),
                               (dw_gate, "_avisar_rojo_en_main"),
                               (gate_cola, "_ejecutar_post_merge")):
            self.assertFalse(hasattr(modulo, nombre), nombre)
        raiz = Path(gate_cola.__file__).resolve().parent
        candidatos = []
        for ruta in [raiz / "gate_cola.py", *sorted((raiz / "dw").glob("*.py"))]:
            for i, linea in enumerate(ruta.read_text(encoding="utf-8").splitlines(), 1):
                pelada = linea.split("#", 1)[0]
                if '"post-merge"' in pelada or "'post-merge'" in pelada:
                    candidatos.append(f"{ruta.name}:{i}: {linea.strip()}")
        self.assertEqual(candidatos, [])

    def test_cache_por_arbol_la_escribe_el_gate(self):
        # Reemplazo del candado 1 de test_post_merge_fila.py: con el árbol ya
        # verde, el gate deja una fila `cache` con la etapa pedida (entrega).
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        comunes = Path(temp.name) / "comunes"
        comunes.mkdir()
        (comunes / "scrum-gate-verde").write_text("ARBOL\n")
        filas = []

        def git(*args):
            if args[2].endswith("^{tree}"):
                return "ARBOL"
            if "--git-common-dir" in args:
                return str(comunes)
            if args[1:3] == ("merge-base", "refs/remotes/origin/main"):
                return "BASE"
            raise AssertionError(f"git inesperado: {args}")

        with patch.multiple(dw_gate, git=git, _commit=lambda *_: "TIP",
                             _carga_1m=lambda: 0.0,
                             _registrar_gate=lambda p, f: filas.append(f)), \
             patch.object(dw_gate, "_declara_resultados", return_value=True), \
             patch.object(dw_gate, "_verificar_gate",
                          side_effect=AssertionError("no debe correr")), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate.gate("/tmp/proyecto-falso", "SHA", ticket="T-1",
                                          etapa="entrega"), "TIP")
        self.assertEqual(len(filas), 1)
        self.assertEqual((filas[0]["resultado"], filas[0]["etapa"], filas[0]["modo"]),
                         ("cache", "entrega", "completa"))

    def test_un_solo_chequeo_de_cache_en_dw(self):
        # Reemplazo del candado 2 de test_post_merge_fila.py: una sola cadena
        # "scrum-gate-verde" en scripts/dw/.
        dw = Path(dw_gate.__file__).parent
        hallados = [(r.name, n.lineno) for r in dw.glob("*.py")
                    for n in ast.walk(ast.parse(r.read_text(encoding="utf-8")))
                    if isinstance(n, ast.Constant) and n.value == "scrum-gate-verde"]
        self.assertEqual(len(hallados), 1, hallados)


class PrsTrasVerdeTest(unittest.TestCase):
    def _gestion_con(self, base: Path, filas):
        gest = str(base / "gestion")
        os.makedirs(os.path.join(gest, ".sesiones"), exist_ok=True)
        with open(os.path.join(gest, ".sesiones", "gates.jsonl"), "w", encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return gest

    def _dobles(self, gest, subjects):
        import gestion

        def git(project, *args):
            a = list(args)
            if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
                return "ARBOL-MAIN"
            if a[0] == "log":
                return "\n".join(subjects)
            raise AssertionError(f"git inesperado: {a!r}")

        return (patch.object(dw_gate, "git", side_effect=git),
                patch.object(gestion, "raiz_gestion", return_value=gest))

    def test_lee_la_completa_del_registro_con_el_arbol_de_main(self):
        # El último verde es la fila completa (etapa ausente, ok) cuyo árbol
        # es el de main; la incremental con el mismo árbol no vale.
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        filas = [
            {"proyecto": "app", "pr": 7, "sha": "i" * 40, "tree": "ARBOL-MAIN",
             "etapa": "incremental", "resultado": "ok-incremental", "modo": "incremental"},
            {"proyecto": "app", "pr": 8, "sha": "v" * 40, "tree": "ARBOL-MAIN",
             "resultado": "ok", "modo": "completa"},
        ]
        gest = self._gestion_con(base, filas)
        p_git, p_gest = self._dobles(
            gest, ["Merge pull request #9 from rama", "Merge pull request #8 from otra"])
        with p_git, p_gest:
            ultimo, prs = dw_gate._prs_tras_verde(str(base / "app"), "m" * 40)
        self.assertEqual(ultimo, "v" * 40)
        self.assertEqual(prs, [9, 8])

    def test_sin_fila_completa_lo_dice(self):
        # Solo incremental sobre el árbol de main: no hay verde (None) y los
        # PR salen de los últimos merges.
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        filas = [{"proyecto": "app", "pr": 7, "sha": "i" * 40, "tree": "ARBOL-MAIN",
                  "etapa": "incremental", "resultado": "ok-incremental", "modo": "incremental"}]
        gest = self._gestion_con(base, filas)
        p_git, p_gest = self._dobles(gest, ["Merge pull request #3 from x"])
        with p_git, p_gest:
            ultimo, prs = dw_gate._prs_tras_verde(str(base / "app"), "m" * 40)
        self.assertIsNone(ultimo)
        self.assertEqual(prs, [3])


if __name__ == "__main__":
    unittest.main()
