"""FRONTERA-BASE-COMUN: `crece()` mide la deuda desde la base común.

Una PR atrasada que no toca `frontera.txt` no debe heredar la deuda que main
pagó después de que la PR partiera. La regla que parsea esa deuda es la del
head. Los candados usan un repo git temporal (sin gestión, sin red).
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

_REGLA_BASE = Path(frontera.__file__).read_text(encoding="utf-8")
# La instalada puede traer T (M-1674: `R[0-6]|T[1-4]`) o no; armamos el par
# sin T / con T con el replace en el sentido que corresponda (M-352).
if "[RT]" in _REGLA_BASE:
    _REGLA_CON_T1 = _REGLA_BASE
    _REGLA_BASE = _REGLA_BASE.replace("[RT]", "R", 1)
else:
    _REGLA_CON_T1 = _REGLA_BASE.replace("R[0-6]", "[RT][0-6]", 1)
assert _REGLA_CON_T1 != _REGLA_BASE, "la regla de prueba debe aceptar T1"

# main paga la primera entrada; la segunda queda para que la base no esté vacía
# (`crece` no reporta crecimiento si la base no tiene deuda).
_DEUDA_BASE = (
    "R4 adapters/tecnico/wake.py:avisar_busy  # DEUDA-PAGADA-EN-MAIN\n"
    "R4 adapters/tecnico/otro.py:publico  # DEUDA-QUE-QUEDA\n"
)
_DEUDA_SIN_PAGADA = "R4 adapters/tecnico/otro.py:publico  # DEUDA-QUE-QUEDA\n"


@lento('repo git temporal: deuda pagada en main y PR atrasado con base común')
@integracion
class BaseComunTest(unittest.TestCase):
    """Integración: repo git temporal con main adelantado y una PR atrasada."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name) / "repo"
        (self.project / "scripts" / "gate").mkdir(parents=True)  # regla en su ruta canónica (R1 la exime ahí)
        (self.project / "adapters" / "tecnico").mkdir(parents=True)
        (self.project / "scripts" / "gate" / "boundary.py").write_text(_REGLA_BASE, encoding="utf-8")
        (self.project / "scripts" / "harness.py").write_text(
            "_PRIMITIVA_CAPACIDAD = {'estado': 'B'}\n", encoding="utf-8")
        (self.project / "adapters" / "tecnico" / "harness.py").write_text(
            "MARCAS = ()\ndef crear(root): pass\n", encoding="utf-8")
        (self.project / "adapters" / "tecnico" / "wake.py").write_text(
            "def avisar_busy(): pass\n", encoding="utf-8")
        (self.project / "adapters" / "tecnico" / "otro.py").write_text(
            "def publico(): pass\n", encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(_DEUDA_BASE, encoding="utf-8")
        self.correr("init", "-qb", "main")
        self.correr("add", ".")
        self.commitar("base común")
        self.base_comun = self.correr("rev-parse", "HEAD").strip()
        # Sanidad del fixture: la base común está limpia con la regla instalada.
        faltan, muertas = frontera.conciliar(
            frontera.parse_deuda(_DEUDA_BASE), frontera.violaciones(self.project))
        self.assertEqual((faltan, muertas), ([], []))

    def tearDown(self):
        self.temp.cleanup()

    def correr(self, *args):
        return subprocess.run(["git", "-C", str(self.project), *args],
                              check=True, capture_output=True, text=True).stdout

    def commitar(self, mensaje):
        self.correr("add", "-A")
        subprocess.run(["git", "-C", str(self.project), "-c", "user.name=T",
                        "-c", "user.email=t@x", "commit", "-qm", mensaje],
                       check=True, capture_output=True)
        return self.correr("rev-parse", "HEAD").strip()

    def _atrasada(self):
        """main paga una deuda después de la base de la PR, que no toca frontera.txt."""
        self.correr("checkout", "-qb", "pr", self.base_comun)
        (self.project / "scripts" / "sin_deuda.py").write_text("VALOR = 1\n", encoding="utf-8")
        pr_head = self.commitar("PR atrasada: no toca frontera.txt")
        self.correr("checkout", "-q", "main")
        (self.project / "adapters" / "tecnico" / "wake.py").unlink()
        (self.project / "scripts" / "frontera.txt").write_text(_DEUDA_SIN_PAGADA, encoding="utf-8")
        main_tip = self.commitar("main paga la deuda de wake.py")
        return main_tip, pr_head

    def test_head_atrasado_sin_tocar_frontera_pasa(self):
        """Rojo sin el fix: hoy levanta 'la deuda crece' por comparar contra main."""
        main_tip, pr_head = self._atrasada()
        self.assertIsNone(dw_frontera_pr._exigir_frontera(str(self.project), main_tip, pr_head))

    def test_head_atrasado_que_agrega_entrada_exige_ok(self):
        """La deuda nueva de la PR sigue exigiendo OK aunque main ya pagó otra."""
        main_tip, _ = self._atrasada()
        self.correr("checkout", "-q", "pr")
        (self.project / "adapters" / "tecnico" / "tercero.py").write_text(
            "def publico(): pass\n", encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(
            _DEUDA_BASE + "R4 adapters/tecnico/tercero.py:publico  # NUEVA\n", encoding="utf-8")
        pr_head = self.commitar("PR atrasada: agrega deuda nueva")
        with self.assertRaisesRegex(ValueError, "sin OK del dueño") as salida:
            dw_frontera_pr._exigir_frontera(str(self.project), main_tip, pr_head)
        self.assertIn("tercero.py", str(salida.exception))
        self.assertNotIn("wake.py:avisar_busy", str(salida.exception))
        dw_frontera_pr._exigir_frontera(
            str(self.project), main_tip, pr_head,
            motivo="OK del dueño M-2000: acepto la entrada nueva")

    def test_regla_del_head_acepta_prefijo_de_deuda_nuevo(self):
        """Rojo sin el fix: `frontera.crece` de main no parsea T1 (M-1674)."""
        self.correr("checkout", "-qb", "pr", self.base_comun)
        (self.project / "scripts" / "gate" / "boundary.py").write_text(_REGLA_CON_T1, encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(
            _DEUDA_BASE + "T1 scripts/nuevo.txt:cosa  # TRINQUETE\n", encoding="utf-8")
        head = self.commitar("regla del head: acepta T1")
        _, _, _, crecimientos = dw_frontera_pr._frontera_en(
            str(self.project), head, self.base_comun)
        self.assertTrue(any("T1 scripts/nuevo.txt:cosa" in c for c in crecimientos), crecimientos)


if __name__ == "__main__":
    unittest.main()
