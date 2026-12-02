"""FRONTERA-MISMO-ARBOL: `registrar-pr` evalúa la regla y la deuda del mismo árbol.

Un head que cambia `scripts/frontera.py` y paga/borra la deuda en consecuencia
debe pasar: la regla con la que se concilia es la del head, no la de la skill
instalada. Los tres candados usan un repo git temporal (sin gestión, sin red).
"""
from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
import gate.boundary as frontera  # noqa: E402
from worktree import pr_boundary as dw_frontera_pr  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True

_MARCA = "marcatecnica"  # token único: R2 separa por '_', con guion bajo la marca no se ve
_DEUDA = f"R2 scripts/base_marca.py:{_MARCA}  # BASE\n"
_SIN_DEUDA = "# la regla nueva ya no ve la marca; no hay deuda que pagar\n"
_REGLA_BASE = Path(frontera.__file__).read_text(encoding="utf-8")
_VIEJA = "for marca, mt in marcas_tokens.items():"
_NUEVA = "for marca, mt in set():  # R2 por token contiguo: la regla no ve la marca"
_REGLA_SIN_R2 = _REGLA_BASE.replace(_VIEJA, _NUEVA)
assert _REGLA_SIN_R2 != _REGLA_BASE, "la regla de prueba debe cambiar R2"


@lento('repo git temporal: registrar-pr compara la regla y la deuda del mismo árbol')
@integracion
class MismoArbolTest(unittest.TestCase):
    """Integración: crea un repo git temporal y materializa worktrees."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name) / "repo"
        (self.project / "scripts" / "gate").mkdir(parents=True)  # regla en su ruta canónica (R1 la exime ahí)
        (self.project / "adapters" / "tecnico").mkdir(parents=True)
        (self.project / "scripts" / "gate" / "boundary.py").write_text(_REGLA_BASE, encoding="utf-8")
        (self.project / "scripts" / "harness.py").write_text(
            "_PRIMITIVA_CAPACIDAD = {'estado': 'B'}\n", encoding="utf-8")
        (self.project / "scripts" / "base_marca.py").write_text(
            f"VALOR = '{_MARCA}'\n", encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(_DEUDA, encoding="utf-8")
        (self.project / "adapters" / "tecnico" / "harness.py").write_text(
            f"MARCAS = ('{_MARCA}',)\ndef crear(root): pass\n", encoding="utf-8")
        self._git("init", "-qb", "main")
        self._git("add", ".")
        self._commit("base")
        self.base = self._git("rev-parse", "HEAD").strip()
        # Sanidad del fixture: la base está limpia con la regla instalada.
        faltan, muertas = frontera.conciliar(
            frontera.parse_deuda(_DEUDA), frontera.violaciones(self.project))
        self.assertEqual((faltan, muertas), ([], []))

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, *args):
        return subprocess.run(["git", "-C", str(self.project), *args],
                              check=True, capture_output=True, text=True).stdout

    def _commit(self, mensaje):
        self._git("add", "-A")
        subprocess.run(["git", "-C", str(self.project), "-c", "user.name=T",
                        "-c", "user.email=t@x", "commit", "-qm", mensaje],
                       check=True, capture_output=True)
        return self._git("rev-parse", "HEAD").strip()

    def test_cambio_de_regla_con_deuda_borrada_pasa(self):
        """Rojo sin el fix: hoy da `sin deuda` por evaluar con la regla de main."""
        (self.project / "scripts" / "gate" / "boundary.py").write_text(_REGLA_SIN_R2, encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(_SIN_DEUDA, encoding="utf-8")
        head = self._commit("R2 por token: cae la deuda que ya no se ve")

        _, violaciones, deuda, _ = dw_frontera_pr._frontera_en(
            str(self.project), head, self.base)
        self.assertEqual(violaciones, set())
        self.assertEqual(deuda, {})
        dw_frontera_pr._exigir_frontera(str(self.project), self.base, head)

    def test_violacion_nueva_sin_deuda_sigue_rechazada(self):
        (self.project / "scripts" / "nuevo.py").write_text(
            f"OTRO = '{_MARCA}'\n", encoding="utf-8")
        head = self._commit("marca nueva sin deuda")
        with self.assertRaises(ValueError) as salida:
            dw_frontera_pr._exigir_frontera(str(self.project), self.base, head)
        self.assertIn(f"R2 scripts/nuevo.py:{_MARCA}", str(salida.exception))
        self.assertIn("sin deuda", str(salida.exception))

    def test_head_sin_regla_con_base_con_regla_sigue_rechazado(self):
        (self.project / "scripts/gate/boundary.py").unlink()
        head = self._commit("borra la regla del head")
        with self.assertRaisesRegex(ValueError, r"borró scripts/frontera.py"):
            dw_frontera_pr._exigir_frontera(str(self.project), self.base, head)


if __name__ == "__main__":
    unittest.main()
