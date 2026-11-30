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


class ReglaArbolPuente(unittest.TestCase):
    def test_puente_carga_el_modulo_destino_del_arbol(self):
        with tempfile.TemporaryDirectory() as t:
            raiz = Path(t)
            (raiz / "paquete_juguete").mkdir()
            (raiz / "paquete_juguete" / "regla.py").write_text("MARCA = 'del head'\n")
            (raiz / "frontera.py").write_text(PUENTE)
            with mock.patch.object(bridge, "MODULES", {"frontera": ("paquete_juguete", "regla")}):
                modulo = pr_boundary._regla_del_arbol(raiz / "frontera.py")
        self.assertEqual(modulo.MARCA, "del head")

    def test_archivo_real_se_carga_tal_cual(self):
        with tempfile.TemporaryDirectory() as t:
            ruta = Path(t) / "frontera.py"
            ruta.write_text("MARCA = 'real'\n")
            self.assertEqual(pr_boundary._regla_del_arbol(ruta).MARCA, "real")


if __name__ == "__main__":
    unittest.main()
