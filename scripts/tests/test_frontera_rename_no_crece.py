"""FRONTERA-RENAME-NO-CRECE: un `git mv` no hace crecer la deuda de frontera.

La normalización por renames es pura y vive en `frontera.renombrar_deuda`; el
diff con `-M` y la lectura de renames viven en `dw/frontera_pr.py`. El OK del
dueño registrado se fija al head explícito, no al `pr_head` viejo del recibo.
Los git del caso de integración pasan por `worktree_fixture` y el caso lleva
`@lento` porque materializa el head con un worktree real.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))

import gate.boundary as frontera  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree import approvals as dw_aprobaciones  # noqa: E402
from worktree import pr_boundary as dw_frontera_pr  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

_REGLA = Path(frontera.__file__).read_text(encoding="utf-8")
_BASE = ("T1 a/x.py::C.t  # TESTS-TRINQUETE\n"
         "R5 a/y.py:900  # REFACTOR-NO-CRECE\n")
_RENAMES = {"a/x.py": "b/x.py", "a/y.py": "b/y.py"}


class RenombrarDeudaTest(unittest.TestCase):
    """Criterios 1 a 3: la normalización es pura y no cambia el total por regla."""

    def test_1_renombrar_deuda_cambia_solo_la_ruta(self):
        esperado = ("R5 b/y.py:900  # REFACTOR-NO-CRECE\n"
                    "T1 b/x.py::C.t  # TESTS-TRINQUETE\n")
        self.assertEqual(frontera.renombrar_deuda(_BASE, _RENAMES), esperado)
        self.assertEqual(
            frontera.renombrar_deuda(_BASE, {}),
            frontera.formatear_deuda(frontera.parse_deuda(_BASE)))

    def test_2_crece_ignora_renames_y_no_ignora_fila_nueva_ni_tope(self):
        normalizada = frontera.renombrar_deuda(_BASE, _RENAMES)
        head = ("R5 b/y.py:900  # REFACTOR-NO-CRECE\n"
                "T1 b/x.py::C.t  # TESTS-TRINQUETE\n")
        self.assertEqual(frontera.crece(normalizada, head), [])
        head_nueva = head + "T1 b/x.py::C.otra  # NUEVA\n"
        self.assertEqual(
            frontera.crece(normalizada, head_nueva),
            ["entrada nueva T1 b/x.py:C.otra  # NUEVA"])
        head_tope = head.replace("b/y.py:900", "b/y.py:950")
        self.assertEqual(
            frontera.crece(normalizada, head_tope),
            ["tope mayor b/y.py 900->950  # REFACTOR-NO-CRECE"])

    def test_3_total_por_regla_no_cambia_sin_choque_de_rutas(self):
        base = frontera.parse_deuda(_BASE)
        normalizada = frontera.parse_deuda(frontera.renombrar_deuda(_BASE, _RENAMES))
        self.assertEqual(len(base), len(normalizada))
        for regla in {clave[0] for clave in base}:
            self.assertEqual(
                sum(1 for clave in base if clave[0] == regla),
                sum(1 for clave in normalizada if clave[0] == regla))


@integracion  # RUST-61: candados_ok_vigente/_registrar deciden en el binario real
@lento("decisión de candados en el binario relay")
class CandadosOkHeadTest(unittest.TestCase):
    """Criterio 5: el sha explícito gana sobre el `pr_head` del recibo."""

    PEDIDO = "T-FR-RENAME--PM-x--001"
    PR = 7
    HEAD = "b" * 40
    MOTIVO = "OK del dueño M-1: acepto la entrada nueva"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)

    def _recibo(self, **campos):
        datos = {"id": self.PEDIDO, "status": "delivered", "pr": self.PR,
                 "pr_head": "a" * 40}
        datos.update(campos)
        self._escribir(datos)
        return datos

    def _escribir(self, datos):
        (self.root / ".lanzar" / f"{self.PEDIDO}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")

    def _leer(self):
        return json.loads(dw_nucleo.receipt(str(self.root), self.PEDIDO).read_text())

    def _registrar(self):
        with mock.patch.object(dw_aprobaciones, "_sesion_firma", return_value=None):
            return dw_aprobaciones._registrar_candados_ok(
                str(self.root), self.PEDIDO, self.MOTIVO, sha=self.HEAD)

    def test_fija_el_head_explicito_sobre_un_pr_head_viejo(self):
        self._recibo(pr_head="a" * 40)
        self._registrar()
        self.assertEqual(self._leer()["candados_ok_head"], self.HEAD)
        self.assertEqual(dw_aprobaciones.candados_ok_vigente(
            str(self.root), self.PR, None, self.HEAD), self.MOTIVO)
        self.assertIsNone(dw_aprobaciones.candados_ok_vigente(
            str(self.root), self.PR, None, "c" * 40))

    def test_fija_el_head_explicito_sin_pr_head_en_el_recibo(self):
        datos = self._recibo()
        datos.pop("pr_head")
        self._escribir(datos)
        self._registrar()
        self.assertEqual(self._leer()["candados_ok_head"], self.HEAD)
        self.assertEqual(dw_aprobaciones.candados_ok_vigente(
            str(self.root), self.PR, None, self.HEAD), self.MOTIVO)


@integracion
@lento('git real del fixture: commit base, git mv y worktree del head')
class RenameNoCreceIntegracionTest(unittest.TestCase):
    """Criterio 4: repo del fixture; git solo por `worktree_fixture`."""

    VIEJA = "scripts/tests/test_x.py"
    NUEVA = "scripts/tests/integration/x/test_x.py"
    DEUDA_VIEJA = f"T1 {VIEJA}::X.test_t  # TESTS-TRINQUETE\n"
    DEUDA_NUEVA = f"T1 {NUEVA}::X.test_t  # TESTS-TRINQUETE\n"
    CODIGO = "class X:\n    def test_t(self):\n        git('status')\n"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        worktree_fixture.repo_base.clonar(self.repo)
        self.addCleanup(worktree_fixture.cleanup, self.repo)

    def ejecutar(self, *args):
        """Git del fixture, nunca `subprocess` ni un helper llamado `git`."""
        return worktree_fixture.repo_base.ejecutar(self.repo, *args)

    def escribir(self, rel, texto):
        destino = self.repo / rel
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text(texto, encoding="utf-8")

    def commit(self, mensaje):
        self.ejecutar("add", "-A")
        self.ejecutar("commit", "-qm", mensaje)
        return self.ejecutar("rev-parse", "HEAD")

    def _base(self):
        self.escribir("scripts/gate/boundary.py", _REGLA)
        self.escribir("scripts/frontera.txt", self.DEUDA_VIEJA)
        self.escribir(self.VIEJA, self.CODIGO)
        return self.commit("base con fila T1")

    def test_git_mv_no_crece_pero_fila_nueva_si(self):
        base = self._base()
        (self.repo / self.NUEVA).parent.mkdir(parents=True, exist_ok=True)
        self.ejecutar("mv", self.VIEJA, self.NUEVA)
        self.escribir("scripts/frontera.txt", self.DEUDA_NUEVA)
        head = self.commit("mueve el test con git mv")

        diff = self.ejecutar("diff", "-M", "--name-status", base, head)
        self.assertIn("R100", diff)
        try:
            self.assertIsNone(
                dw_frontera_pr._exigir_frontera(str(self.repo), base, head, None))
        except ValueError as exc:
            self.fail(f"el git mv de rutas renombradas no debe crecer la deuda: {exc}")

        # Una fila nueva de verdad, aunque esté en el archivo renombrado, sí crece.
        self.escribir(
            self.NUEVA,
            self.CODIGO + "    def test_n(self):\n        git('log')\n")
        self.escribir(
            "scripts/frontera.txt",
            self.DEUDA_NUEVA
            + f"T1 {self.NUEVA}::X.test_n  # NUEVA\n")
        head_nueva = self.commit("agrega una fila T1 nueva")
        with self.assertRaisesRegex(ValueError, "la deuda crece sin OK del dueño") as salida:
            dw_frontera_pr._exigir_frontera(str(self.repo), base, head_nueva, None)
        self.assertIn("X.test_n", str(salida.exception))
        self.assertIsNone(dw_frontera_pr._exigir_frontera(
            str(self.repo), base, head_nueva,
            motivo="OK del dueño M-1: acepto la fila nueva"))


if __name__ == "__main__":
    unittest.main()
