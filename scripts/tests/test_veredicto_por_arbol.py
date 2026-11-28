"""VEREDICTO-POR-ARBOL: un árbol con veredicto vigente no vuelve a la fila del gate.

Libro, cola y recibos en un tmp; `git` real solo donde hace falta un árbol; sin
procesos ni `sleep`. Entrega, registro y merge consultan `veredicto.vigente` antes
de `gate_cola.encolar`.
"""
import ast
import io
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(HERE))
import gate_cola  # noqa: E402
from dw import aprobaciones, entrega, veredicto  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

TREE = "a" * 40
OTRO = "b" * 40
SHA = "c" * 40
HEAD = "d" * 40
MAIN = "e" * 40
CONTEO = {"corridos": 10, "fallidos": 0, "errores": 0, "saltados": 0}
CONTEO_ROJO = {"corridos": 10, "fallidos": 1, "errores": 0, "saltados": 0}


# Recorre scripts/ con AST: el gate incremental lo corre siempre.
CANDADO_GLOBAL = True


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.proyecto = base / "app"
        self.proyecto.mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        (self.proyecto / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\njunit = "reports/junit.xml"\n', encoding="utf-8")
        self.p = str(self.proyecto)

    def fila(self, tree=TREE, resultado="ok", modo="completa", **extra):
        f = {"inicio": "2026-11-28T00:00:00-03:00", "proyecto": self.proyecto.name,
             "sha": SHA, "tree": tree, "resultado": resultado, "modo": modo,
             "tests": CONTEO if resultado == "ok" else CONTEO_ROJO,
             "fallos": [] if resultado == "ok" else ["t > roto"]}
        f.update(extra)
        with (self.gestion / ".sesiones" / "gates.jsonl").open("a", encoding="utf-8") as fh:
            fh.write(json.dumps(f) + "\n")
        return f

    def verde_seleccion(self, tree=TREE):
        return self.fila(tree, resultado="ok-incremental", modo="incremental", modulos=["test_x"])


class PrimitivaTest(Base):
    def test_arbol_sin_filas_no_tiene_veredicto(self):
        self.fila(tree=OTRO)
        self.assertIsNone(veredicto.veredicto(self.p, TREE))
        self.assertIsNone(veredicto.vigente(self.p, TREE, "seleccion"))

    def test_verde_completa_vale_para_seleccion_y_completa(self):
        self.fila()
        for nivel in ("seleccion", "completa"):
            v = veredicto.vigente(self.p, TREE, nivel)
            self.assertEqual((v["resultado"], v["nivel"]), ("verde", "completa"))

    def test_verde_seleccion_no_vale_para_completa(self):
        self.verde_seleccion()
        self.assertEqual(veredicto.vigente(self.p, TREE, "seleccion")["nivel"], "seleccion")
        self.assertEqual(veredicto.vigente(self.p, TREE, "seleccion")["modulos"], ["test_x"])
        self.assertIsNone(veredicto.vigente(self.p, TREE, "completa"))

    def test_rojo_real_vale_para_los_dos_niveles(self):
        self.fila(resultado="rojo")
        for nivel in ("seleccion", "completa"):
            v = veredicto.vigente(self.p, TREE, nivel)
            self.assertEqual((v["resultado"], v["fallos"]), ("rojo", ["t > roto"]))

    def test_rojo_de_cache_o_interrumpido_no_es_veredicto(self):
        self.fila(resultado="rojo", modo="cache")
        self.fila(resultado="rojo-cache", modo="completa")
        self.fila(resultado="interrumpido")
        self.fila(resultado="tope")
        self.assertIsNone(veredicto.veredicto(self.p, TREE))

    def test_gana_la_ultima_fila_del_arbol(self):
        self.fila(resultado="rojo")
        self.fila()  # verde completa posterior limpia el rojo
        self.assertEqual(veredicto.veredicto(self.p, TREE)["resultado"], "verde")
        self.fila(resultado="rojo")
        self.assertEqual(veredicto.veredicto(self.p, TREE)["resultado"], "rojo")
        self.verde_seleccion()  # una selección no limpia el rojo de la completa
        self.assertEqual(veredicto.veredicto(self.p, TREE)["resultado"], "rojo")

    def test_un_solo_criterio_de_verde(self):
        for ruta in sorted((SCRIPTS / "dw").glob("*.py")):
            # deuda previa fuera de alcance: cierre.py (neto 0 en este ticket) y base_roja.py
            # (compara "ok" pero además exige gate.verde)
            if ruta.name in ("gate.py", "cierre.py", "base_roja.py"):
                continue
            texto = ruta.read_text(encoding="utf-8")
            self.assertNotIn('"ok-incremental"', texto, ruta.name)
            self.assertIsNone(re.search(r'resultado"\)\s*(==|in)\s*\(?\s*"ok"', texto), ruta.name)
        self.assertNotIn("gates.jsonl", (SCRIPTS / "dw" / "registro.py").read_text(encoding="utf-8"))

    def test_verdes_conserva_firma_y_marca(self):
        gitdir = Path(self.p, "gitdir")
        gitdir.mkdir()
        git = lambda *_a, **_k: str(gitdir)  # noqa: E731
        self.assertFalse(dw_gate._verdes(self.p, TREE, git=git))
        dw_gate._verdes(self.p, TREE, marcar=True, git=git)
        self.assertTrue(dw_gate._verdes(self.p, TREE, git=git))
        self.fila(resultado="rojo")  # la marca no vence a un rojo real posterior
        self.assertFalse(dw_gate._verdes(self.p, TREE, git=git))


def _llamadas_encolar(ruta: Path):
    """(función, línea de encolar, líneas de `vigente`) por cada función que encola."""
    arbol = ast.parse(ruta.read_text(encoding="utf-8"))
    for fn in ast.walk(arbol):
        if not isinstance(fn, ast.FunctionDef):
            continue
        encolan, vigentes = [], []
        for n in ast.walk(fn):
            if isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute):
                if n.func.attr == "encolar" and getattr(n.func.value, "id", "") == "gate_cola":
                    encolan.append(n.lineno)
                if n.func.attr == "vigente":
                    vigentes.append(n.lineno)
        if encolan:
            yield fn.name, min(encolan), vigentes


def _funcion(ruta: Path, nombre: str):
    return next(f for f in ast.walk(ast.parse(ruta.read_text(encoding="utf-8")))
                if isinstance(f, ast.FunctionDef) and f.name == nombre)


def _llamadas_a(ruta: Path, funcion: str, atributo: str) -> bool:
    return any(isinstance(n, ast.Call) and getattr(n.func, "attr", "") == atributo
               for n in ast.walk(_funcion(ruta, funcion)))


class AntesDeEncolarTest(Base):
    def test_todo_encolar_consulta_el_veredicto(self):
        # Entrega y registro consultan `veredicto.vigente` ellos mismos; el merge lo hace por el
        # precheck común (`rechazo` antes de encolar y `prechequear` consulta `vigente`).
        vistos = set()
        for ruta in sorted((SCRIPTS / "dw").glob("*.py")):
            for nombre, linea, vigentes in _llamadas_encolar(ruta):
                vistos.add((ruta.name, nombre))
                if nombre == "encolar_merge":
                    llamadas = [n.lineno for n in ast.walk(_funcion(ruta, nombre)) if isinstance(n, ast.Call)
                                and getattr(n.func, "id", "") == "rechazo"]
                    self.assertTrue(any(c < linea for c in llamadas), "encolar_merge encola sin `rechazo` antes")
                    self.assertTrue(_llamadas_a(SCRIPTS / "dw" / "merge_previo.py", "prechequear", "vigente"),
                                    "prechequear no consulta veredicto.vigente")
                else:
                    self.assertTrue(any(v < linea for v in vigentes),
                                    f"{ruta.name}:{nombre} encola sin consultar veredicto.vigente antes")
        self.assertEqual(vistos, {("entrega.py", "deliver"), ("registro.py", "register_pr"),
                                  ("aprobaciones.py", "encolar_merge")})

    # --- entrega
    def _entregar(self, destino="refs/remotes/origin/main"):
        entry = {"project": self.p, "ticket": "T-1", "pm": "pm", "id": "r1", "directory": self.p, "base": MAIN}
        encolar = patch.object(gate_cola, "encolar", side_effect=AssertionError("no debe encolar"))
        completar = patch.object(entrega, "completar", side_effect=lambda r, i, s, rojo_heredado=None: {"completo": s, "heredado": rojo_heredado})
        patches = (
            patch.object(entrega, "_validar_entrega", return_value=(entry, SHA)),
            patch.object(entrega, "_recibo_previo", return_value=None),
            patch.object(entrega, "_avisar_base_vieja"),
            patch.object(entrega, "git", return_value=TREE),
            patch.object(dw_gate, "git", side_effect=lambda p, *a: TREE if a[0] == "rev-parse" else MAIN),
            patch.object(dw_gate, "_destino_entrega", return_value=destino),
            encolar, completar)
        for q in patches:
            q.start()
            self.addCleanup(q.stop)
        return entrega.deliver(str(self.gestion), "r1", SHA, self.p)

    def test_entrega_con_verde_vigente_no_encola(self):
        self.verde_seleccion()
        self.assertEqual(self._entregar(), {"completo": SHA, "heredado": None})

    def test_entrega_con_rojo_conocido_rechaza_sin_encolar(self):
        self.fila(resultado="rojo")
        antes = len(dw_gate._filas_gate(self.p))
        with self.assertRaisesRegex(ValueError, "árbol rojo conocido"):
            self._entregar()
        filas = dw_gate._filas_gate(self.p)
        self.assertEqual(len(filas), antes + 1)
        self.assertEqual(filas[-1]["resultado"], "rojo-cache")
        self.assertEqual(filas[-1]["fallos"], ["t > roto"])

    def test_entrega_sin_veredicto_encola_como_hoy(self):
        with self.assertRaisesRegex(AssertionError, "no debe encolar"):
            self._entregar()

    # --- registro
    def test_registro_con_verde_de_seleccion_completa_sin_suite(self):
        self.verde_seleccion()
        v = veredicto.vigente(self.p, TREE, "seleccion")
        with patch.object(dw_registro, "git", return_value=TREE), \
                patch.object(dw_gate, "gate", side_effect=AssertionError("suite")), \
                patch.object(dw_gate, "_gate_incremental", side_effect=AssertionError("suite")):
            fila = dw_registro._gate_reutilizado(self.p, 7, HEAD, MAIN, SHA, v)
        self.assertEqual((fila["resultado"], fila["motivo"], fila["tree"]), ("cache", "cache-arbol", TREE))

    def _worker(self, tree=TREE):
        pedido = {"project": self.p, "root": str(self.gestion), "request_id": "r1", "pr": 7,
                  "observado": {"pr_head": HEAD}, "data": {}, "estado_ok": None}
        import pr_watch, status
        import despliegue
        llamadas = []
        completar = lambda *a, **k: llamadas.append("completar")  # noqa: E731
        ps = (patch("dw.nucleo._entry", return_value={"ticket": "T-1"}),
              patch.object(dw_gate, "git", return_value=MAIN),
              patch.object(status, "frenar", return_value=("ok", "")),
              patch.object(dw_registro, "arbol_a_registrar", return_value=tree),
              patch.object(dw_gate, "_seleccion_gate", side_effect=AssertionError("suite")),
              patch.object(dw_gate, "gate", side_effect=AssertionError("suite")),
              patch.object(dw_gate, "_gate_incremental", side_effect=AssertionError("suite")),
              patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}),
              patch.object(despliegue, "cupo", return_value=None),
              patch.object(dw_registro, "_cambia_matriz_harness", return_value=False),
              patch.object(dw_registro, "completar", side_effect=completar))
        for q in ps:
            q.start()
            self.addCleanup(q.stop)
        return gate_cola._ejecutar_registro(pedido), llamadas

    def test_worker_de_registro_no_corre_suite(self):
        self.verde_seleccion()
        res, llamadas = self._worker()
        self.assertEqual((res, llamadas), (("ok", ""), ["completar"]))

    def test_worker_de_registro_con_rojo_vigente_no_registra(self):
        self.fila(resultado="rojo")
        res, llamadas = self._worker()
        self.assertEqual(res[0], "rojo")
        self.assertEqual(llamadas, [])

    def test_worker_de_registro_sin_veredicto_corre_una_seleccion(self):
        with self.assertRaisesRegex(AssertionError, "suite"):
            self._worker()  # duda 1 del ticket: sin veredicto vuelve a correr el gate (lo conservador)

    # --- merge: el veredicto es el último paso de `merge_previo.prechequear`
    def _prechequear(self):
        from dw import frontera_pr, merge_previo, pr_mergeada
        import roles
        ps = (patch.object(roles, "config"),
              patch.object(dw_registro, "_pedidos_de_pr", return_value=["r1"]),
              patch.object(pr_mergeada, "_vista_pr", return_value={"state": "OPEN", "headRefOid": HEAD}),
              patch.object(aprobaciones, "_ui_de_pr", return_value=False),
              patch.object(aprobaciones, "_motivo_pendiente", return_value=None),
              patch.object(dw_gate, "git", return_value=MAIN),
              patch.object(dw_gate, "_commit"),
              patch.object(dw_gate, "_ancestor", return_value=True),
              patch.object(dw_gate, "_candados_borrados"),
              patch.object(frontera_pr, "_exigir_frontera"),
              patch.object(dw_registro, "arbol_a_registrar", return_value=TREE))
        for q in ps:
            q.start()
            self.addCleanup(q.stop)
        return merge_previo.prechequear(self.p, str(self.gestion), 7, HEAD)

    def test_merge_con_rojo_vigente_no_encola_ni_mergea(self):
        self.fila(resultado="rojo")
        motivo = self._prechequear()
        self.assertIn("ya tiene gate en rojo", motivo)
        self.assertIn("t > roto", motivo)

    def test_merge_con_verde_completa_no_se_rechaza(self):
        # Duda 4 abierta: el verde `completa` se encola igual; el worker reutiliza el árbol sin suite.
        self.fila()
        self.assertIsNone(self._prechequear())

    def test_merge_con_verde_de_seleccion_encola_una_completa(self):
        self.verde_seleccion()
        self.assertIsNone(veredicto.vigente(self.p, TREE, "completa"))
        self.assertIsNone(self._prechequear())

    def _encolar(self, rechazo):
        entry = {"project": self.p, "ticket": "T-1", "pm": "pm"}
        ps = (patch.object(gate_cola, "encolar", return_value={"id": "G-1"}),
              patch.object(aprobaciones, "candados_ok_vigente", return_value=None),
              patch("dw.merge_previo.rechazo", return_value=rechazo),
              patch("focus.clase_ticket", return_value="mejora"),
              patch("dw.nucleo._ruta_ticket", return_value="x"))
        mocks = [q.start() for q in ps]
        for q in ps:
            self.addCleanup(q.stop)
        res = aprobaciones.encolar_merge(entry, root=str(self.gestion), candados_ok=None, head=HEAD, pr=7,
                                         request_id="r1", merge_auto=False)
        return res, mocks[0]

    def test_merge_sin_rechazo_encola(self):
        res, enc = self._encolar(None)
        self.assertEqual((res["estado"], enc.call_count), ("merge-encolado", 1))

    def test_precheck_va_antes_que_la_fila(self):
        res, enc = self._encolar({"estado": "merge-rechazado", "motivo": "x"})
        self.assertEqual(res["motivo"], "x")
        enc.assert_not_called()


@integracion
class ArbolDelRegistroTest(unittest.TestCase):  # repo git temporal propio
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = tmp.name

    def correr(self, *args):  # repo temporal propio: nunca el checkout real
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=self.repo,
                              check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, nombre):
        Path(self.repo, nombre).write_text(nombre)
        self.correr("add", nombre)
        self.correr("commit", "-m", nombre)
        return self.correr("rev-parse", "HEAD")

    def preparar(self):
        self.correr("init", "-b", "main")
        self.commit("base")
        self.correr("checkout", "-b", "pr")
        head = self.commit("pr")
        self.correr("checkout", "main")
        return head

    @lento("repo temporal: el árbol sale del repo de verdad")
    def test_registro_al_dia_usa_el_arbol_del_head(self):
        head = self.preparar()
        main = self.correr("rev-parse", "main")
        self.assertEqual(dw_registro.arbol_a_registrar(self.repo, main, head),
                         self.correr("rev-parse", f"{head}^{{tree}}"))

    @lento("repo temporal: el árbol sale del repo de verdad")
    def test_registro_atrasado_usa_el_arbol_de_la_fusion(self):
        head = self.preparar()
        main = self.commit("nuevo-en-main")
        arbol = dw_registro.arbol_a_registrar(self.repo, main, head)
        self.assertNotEqual(arbol, self.correr("rev-parse", f"{head}^{{tree}}"))
        self.assertEqual(arbol, self.correr("merge-tree", "--write-tree", main, head).splitlines()[0])


class GuardasTest(Base):
    def test_via_sin_regate_no_cambia(self):
        self.assertEqual(dw_gate._via_sin_regate.__code__.co_argcount, 5)
        self.assertIn("gate_sha", dw_gate._via_sin_regate.__code__.co_varnames)

    def test_suite_completa_corre_una_vez_por_arbol(self):
        self.fila()
        self.assertIsNotNone(veredicto.vigente(self.p, TREE, "completa"))
        gitdir = Path(self.p, "gd")
        gitdir.mkdir()
        (gitdir / "scrum-gate-verde").write_text(TREE + "\n")
        with patch.object(dw_gate, "git", side_effect=lambda p, *a: TREE if a[-1].endswith("^{tree}") else str(gitdir)), \
                patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
                patch.object(dw_gate, "_verificar_gate", side_effect=AssertionError("suite")), \
                patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate.gate(self.p, SHA, etapa="mergear"), SHA)


if __name__ == "__main__":
    unittest.main()
