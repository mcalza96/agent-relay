"""MERGE-PRECHECK-FUERA-DE-FILA · un pedido condenado nunca ocupa la fila del gate.

Todo con dobles (protocolo-tests M-49): sin git, gh, red ni suites. Los
validadores que compone `prechequear` se doblan en verde y cada test rompe uno.
"""
import ast
import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import core.roles as roles  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import approvals as aprobaciones; from worktree import pr_boundary as frontera_pr; from gate import runner as gate; from worktree import merge_precheck as merge_previo; from worktree import merged_pr as pr_mergeada  # noqa: E402
from unit.cli.test_merge_en_cola import PID, PR, Base  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[1]
MAIN = "m" * 40


# Recorre scripts/ con AST: el gate incremental lo corre siempre.
CANDADO_GLOBAL = True


class _Pre(Base):
    """Todos los validadores en verde; cada test cambia el suyo."""

    def setUp(self):
        super().setUp()
        self._sin_precheck.stop()  # aquí el precheck es el real, con sus validadores doblados
        self.vista = {"state": "OPEN", "headRefOid": self.sha}
        self.dobles = {
            "config": patch.object(roles, "config", wraps=roles.config),
            "vista": patch.object(pr_mergeada, "_vista_pr", side_effect=lambda p, n: self.vista),
            "firmas": patch.object(aprobaciones, "_motivo_pendiente", return_value=None),
            "git": patch.object(gate, "git", return_value=MAIN),
            "commit": patch.object(gate, "_commit", side_effect=lambda p, h: h),
            "ancestro": patch.object(gate, "_ancestor", return_value=False),
            "fusion": patch.object(gate, "_previa_fusion", return_value=(True, 0.0, [])),
            "candados": patch.object(gate, "_candados_borrados", return_value=None),
            "frontera": patch.object(frontera_pr, "_exigir_frontera", return_value=None),
        }
        self.d = {k: p.start() for k, p in self.dobles.items()}
        for p in self.dobles.values():
            self.addCleanup(p.stop)
        enviar = patch.object(ruteo, "enviar", return_value="M-1")
        self.enviar = enviar.start()
        self.addCleanup(enviar.stop)

    def _encolar(self, pr=PR, head=None, candados_ok=None):
        return aprobaciones.encolar_merge(
            self.entry, root=str(self.root), candados_ok=candados_ok,
            head=head or self.sha, pr=pr, request_id=PID)

    def assertRechaza(self, texto, **kw):
        res = self._encolar(**kw)
        self.assertEqual(res["estado"], "merge-rechazado")
        self.assertIn(texto, res["motivo"])
        self.assertEqual(self._pedidos(), [])  # la cola no ganó fila
        return res


@integracion  # RUST-61: precheck (request.candados) decide en el binario real
@lento("candados de la PR en el binario relay")
class NoEncolaTest(_Pre):
    def test_candados_borrados_sin_ok_no_encola(self):
        self.d["candados"].side_effect = ValueError("candados: el PR borra 3 aserciones sin justificación")
        self.assertRechaza("candados: el PR borra")

    def test_falta_firma_no_encola(self):
        self.d["firmas"].return_value = "faltan aprobaciones tecnica para PR #7"
        self.assertRechaza("faltan aprobaciones")

    def test_head_distinto_al_de_la_pr_no_encola(self):
        self.vista = {"state": "OPEN", "headRefOid": "b" * 40}
        self.assertRechaza("el head fue modificado")

    def test_config_invalida_no_encola(self):
        self.d["config"].side_effect = ValueError("[roles.po] acción desconocida 'x'")
        self.assertRechaza("acción desconocida")

    def test_linea_sin_pedidos_no_encola(self):
        self.assertRechaza("sin pedido", pr=PR + 1)

    def test_conflicto_de_texto_no_encola(self):
        self.d["fusion"].return_value = (False, 0.1, ["a.py"])
        self.assertRechaza("conflictos de texto")

    def test_frontera_excedida_no_encola(self):
        self.d["frontera"].side_effect = ValueError("frontera: la deuda crece sin OK del dueño")
        self.assertRechaza("frontera: la deuda crece")

    def test_rechazo_avisa_una_vez(self):
        self.d["candados"].side_effect = ValueError("candados: el PR borra 3 aserciones")
        self._encolar()
        primero = self._avisos()
        self.assertGreater(primero, 0)
        self._encolar()
        self.assertEqual(self._avisos(), primero)

    def _avisos(self):
        """EVENTOS-T1c: the rejection notice is written by the binary into real mailboxes."""
        return sum(len(inbox.messages(str(self.root), b.stem)) for b in Path(self.root).glob("*.md"))


@integracion  # RUST-61: precheck (request.candados) decide en el binario real
@lento("candados de la PR en el binario relay")
class EncolaTest(_Pre):
    @integracion
    @lento("repo git temporal: encolar_merge recorre el camino real de la cola")
    def test_candados_ok_autorizado_encola(self):
        def validador(project, head, candados_ok=None):
            if not (candados_ok or "").strip():
                raise ValueError("candados: el PR borra 3 aserciones")
            return candados_ok
        self.d["candados"].side_effect = validador
        self.assertEqual(self._encolar()["estado"], "merge-rechazado")
        res = self._encolar(candados_ok="refactor autorizado")
        self.assertEqual(res["estado"], "merge-encolado")
        self.assertEqual(len(self._pedidos()), 1)

    @integracion
    @lento("repo git temporal: encolar_merge recorre el camino real de la cola")
    def test_pr_ya_mergeada_no_es_rechazo(self):
        self.vista = {"state": "MERGED", "headRefOid": "b" * 40}
        self.d["firmas"].return_value = "faltan firmas"  # no se mira: ya entró
        self.assertEqual(self._encolar()["estado"], "merge-encolado")

    @integracion
    @lento("repo git temporal: encolar_merge recorre el camino real de la cola")
    def test_merge_que_cumple_se_encola_igual_que_antes(self):
        res = self._encolar()
        self.assertEqual(res["estado"], "merge-encolado")
        (fila,) = self._pedidos()
        self.assertEqual((fila["tipo"], fila["pr"], fila["head"]), ("merge", PR, self.sha))

    def test_prechequear_no_corre_suite_ni_escribe(self):
        def prohibido(*a, **kw):
            raise AssertionError("el precheck no corre suites ni escribe")
        with patch.object(gate, "gate", prohibido, create=True), \
                patch.object(subprocess, "run", prohibido), \
                patch.object(ruteo, "enviar", prohibido):
            self.assertIsNone(merge_previo.prechequear(
                str(self.project), str(self.root), PR, self.sha))
        self.assertEqual(list(self.gestion.glob(".sesiones/*")), [])

    def test_orden_de_los_chequeos(self):
        self.d["candados"].side_effect = ValueError("candados: el PR borra")
        self.d["firmas"].return_value = "faltan aprobaciones"
        self.d["config"].side_effect = ValueError("acción desconocida")
        orden = [("acción desconocida", "config"), ("faltan aprobaciones", "firmas")]
        for texto, doble in orden:
            self.assertIn(texto, merge_previo.prechequear(
                str(self.project), str(self.root), PR, self.sha))
            self.d[doble].side_effect = None
            self.d[doble].return_value = None
        self.assertIn("candados: el PR borra", merge_previo.prechequear(
            str(self.project), str(self.root), PR, self.sha))


class EstructuraTest(unittest.TestCase):
    def test_todo_encolar_de_merge_pasa_por_el_precheck(self):
        """Fuera de `gate_cola`, `encolar(tipo="merge")` solo nace en `encolar_merge`, tras `rechazo`."""
        for ruta in sorted(SCRIPTS.rglob("*.py")):
            if "tests" in ruta.parts or ruta.name == "queue.py":
                continue
            arbol = ast.parse(ruta.read_text(encoding="utf-8"))
            for fn in ast.walk(arbol):
                if not isinstance(fn, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                llamadas = [n for n in ast.walk(fn) if isinstance(n, ast.Call)
                            and getattr(n.func, "attr", getattr(n.func, "id", "")) == "encolar"
                            and any(k.arg == "tipo" and isinstance(k.value, ast.Constant)
                                    and k.value.value == "merge" for k in n.keywords)]
                if not llamadas:
                    continue
                self.assertEqual((ruta.name, fn.name), ("approvals.py", "encolar_merge"),
                                 f"{ruta}:{fn.name} encola un merge sin pasar por el precheck")
                previas = [n.lineno for n in ast.walk(fn) if isinstance(n, ast.Call)
                           and getattr(n.func, "id", "") == "rechazo"]
                self.assertTrue(previas and min(previas) < llamadas[0].lineno)

    def test_worker_conserva_sus_chequeos(self):
        fuente = (SCRIPTS / "worktree/close.py").read_text(encoding="utf-8")
        cuerpo = fuente[fuente.index("def _ejecutar_merge"):fuente.index("def _merge_pr")]
        self.assertIn("candados_ok)", cuerpo)  # `_fusionar` lo pasa a `relay dev_worktree fusionar`
        self.assertIn("_exigir_frontera(", cuerpo)


if __name__ == "__main__":
    unittest.main()
