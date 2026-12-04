"""MAIN-ROJO-UNA-REGLA · con main rojo y sin evidencia, la PR ajena espera y la del arreglo entra.

Libro y git con dobles: ni suite, ni git real. El veredicto de cada fila
(`gate.verde`) lo sirve `relay gate` de verdad: integración con el binario.
"""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import core.config as gestion  # noqa: E402
import core.roles as roles  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import evidence as evidencia; from gate import runner as gate  # noqa: E402

MAIN_TREE, MAIN_SHA = "tree-main", "a" * 40
ROTO = "test_x.XTest.test_roto"
JUNIT = {"tests": 10, "fallos": 1, "errores": 0}


def rojo(tree, sha, fallos):
    return {"tree": tree, "sha": sha, "resultado": "rojo", "modo": "completa",
            "tests": JUNIT, "fallos": fallos}


def verde(tree, sha):
    return {"tree": tree, "sha": sha, "resultado": "ok", "modo": "completa", "tests": {"tests": 10}, "fallos": []}


def git_doble(_project, *args):
    return MAIN_TREE if args[-1].endswith("^{tree}") else MAIN_SHA


@integracion
@lento('el veredicto de cada fila lo sirve el binario real (`relay gate`)')
class MainRojoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.avisos = []
        for objetivo, nombre, doble in (
                (evidencia.nucleo, "git", git_doble),
                (gestion, "raiz_gestion", lambda _p: self.tmp.name),
                (gestion, "inbox_root", lambda _p: self.tmp.name),
                (roles, "buzon_de_rol", lambda *_a: "urgencias"),
                (ruteo, "enviar", lambda *a, **k: self.avisos.append((a, k)))):
            parche = patch.object(objetivo, nombre, doble)
            parche.start()
            self.addCleanup(parche.stop)
        Path(self.tmp.name, ".sesiones").mkdir()

    def libro(self, filas):
        parche = patch.object(gate, "_filas_gate", return_value=filas)
        parche.start()
        self.addCleanup(parche.stop)

    def pedido(self, sha):
        return {"project": "/p", "sha": sha, "tipo": "merge"}

    def test_main_rojo_sin_evidencia_nombra_sus_fallos(self):
        self.libro([rojo(MAIN_TREE, MAIN_SHA, [ROTO])])
        self.assertEqual(evidencia.fallos_de_main("/p"), [ROTO])

    def test_main_con_evidencia_verde_posterior_no_esta_rojo(self):
        self.libro([rojo(MAIN_TREE, MAIN_SHA, [ROTO]), verde(MAIN_TREE, MAIN_SHA)])
        self.assertEqual(evidencia.fallos_de_main("/p"), [])

    def test_pr_ajena_con_el_mismo_rojo_espera_sin_rebote_y_avisa_una_vez(self):
        self.libro([rojo(MAIN_TREE, MAIN_SHA, [ROTO]), rojo("t1", "b" * 40, [ROTO]), rojo("t2", "c" * 40, [ROTO])])
        self.assertEqual(evidencia.clasificar("rojo", self.pedido("b" * 40)), "rojo-base")
        self.assertEqual(evidencia.clasificar("rojo", self.pedido("c" * 40)), "rojo-base")
        self.assertEqual(len(self.avisos), 1)  # un aviso al dueño por SHA de main

    def test_pr_con_un_fallo_propio_si_recibe_rojo(self):
        self.libro([rojo(MAIN_TREE, MAIN_SHA, [ROTO]), rojo("t1", "b" * 40, [ROTO, "test_y.YTest.test_nuevo"])])
        self.assertEqual(evidencia.clasificar("rojo", self.pedido("b" * 40)), "rojo")
        self.assertEqual(self.avisos, [])

    def test_la_pr_del_arreglo_sigue_verde_y_el_estado_ok_no_se_toca(self):
        self.libro([rojo(MAIN_TREE, MAIN_SHA, [ROTO]), verde("t-fix", "d" * 40)])
        self.assertEqual(evidencia.clasificar("ok", self.pedido("d" * 40)), "ok")
        self.assertIsNotNone(evidencia.evidencia_verde("/p", "t-fix"))

    def test_no_se_escribe_base_roja_json(self):
        self.libro([rojo(MAIN_TREE, MAIN_SHA, [ROTO]), rojo("t1", "b" * 40, [ROTO])])
        evidencia.clasificar("rojo", self.pedido("b" * 40))
        self.assertFalse(Path(self.tmp.name, ".sesiones", "base-roja.json").exists())


if __name__ == "__main__":
    unittest.main()
