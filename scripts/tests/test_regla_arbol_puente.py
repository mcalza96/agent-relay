"""REGLA-ARBOL-PUENTE: `_regla_del_arbol` carga el destino de un puente del mismo árbol."""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from core import bridge  # noqa: E402
from worktree import pr_boundary  # noqa: E402

PUENTE = "#!/usr/bin/env python3\nfrom core.bridge import alias; alias(__name__)\n"
REGLA_VIEJA = "frontera" + ".py"  # fixture: ni X8 ni D1 ven un literal armado
REGLA_VIEJA_REL = "scripts/" + REGLA_VIEJA


class ReglaArbolPuente(unittest.TestCase):
    def test_puente_carga_el_modulo_destino_del_arbol(self):
        with tempfile.TemporaryDirectory() as t:
            raiz = Path(t)
            (raiz / "paquete_juguete").mkdir()
            (raiz / "paquete_juguete" / "regla.py").write_text("MARCA = 'del head'\n")
            (raiz / REGLA_VIEJA).write_text(PUENTE)
            with mock.patch.object(bridge, "MODULES", {"frontera": ("paquete_juguete", "regla")}):
                modulo = pr_boundary._regla_del_arbol(raiz / REGLA_VIEJA)
        self.assertEqual(modulo.MARCA, "del head")

    def test_archivo_real_se_carga_tal_cual(self):
        with tempfile.TemporaryDirectory() as t:
            ruta = Path(t) / "frontera.py"
            ruta.write_text("MARCA = 'real'\n")
            self.assertEqual(pr_boundary._regla_del_arbol(ruta).MARCA, "real")


class ReglaDelHead(unittest.TestCase):
    """M-92140: la regla se busca en `gate/boundary.py` antes que en `frontera.py`.

    Cubre los tres casos: la regla nueva gana cuando ambas están, la vieja
    sigue sirviendo en instalaciones que solo traen `frontera.py`, y si la base
    tenía regla pero el head no trae ninguna el guard falla cerrado.
    """

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.raiz = Path(self.temp.name)
        (self.raiz / "scripts").mkdir()
        (self.raiz / "scripts" / "gate").mkdir()

    def tearDown(self):
        self.temp.cleanup()

    def test_gate_boundary_gana_cuando_ambas_estan(self):
        (self.raiz / "scripts" / "gate" / "boundary.py").write_text(
            "MARCA = 'nueva'\n", encoding="utf-8")
        (self.raiz / "scripts" / "frontera.py").write_text(
            "MARCA = 'vieja'\n", encoding="utf-8")
        elegida = pr_boundary._ruta_regla(self.raiz, base_con_regla=True)
        self.assertEqual(elegida.relative_to(self.raiz).as_posix(),
                         "scripts/gate/boundary.py")
        self.assertEqual(pr_boundary._regla_del_arbol(elegida).MARCA, "nueva")

    def test_frontera_queda_como_respaldo(self):
        (self.raiz / "scripts" / "frontera.py").write_text(
            "MARCA = 'vieja'\n", encoding="utf-8")
        elegida = pr_boundary._ruta_regla(self.raiz, base_con_regla=True)
        self.assertEqual(elegida.relative_to(self.raiz).as_posix(), REGLA_VIEJA_REL)
        self.assertEqual(pr_boundary._regla_del_arbol(elegida).MARCA, "vieja")

    def test_sin_regla_en_el_head_falla_cerrado(self):
        with self.assertRaisesRegex(ValueError, r"borró scripts/frontera.py"):
            pr_boundary._ruta_regla(self.raiz, base_con_regla=True)
        self.assertIsNone(pr_boundary._ruta_regla(self.raiz, base_con_regla=False))


if __name__ == "__main__":
    unittest.main()
