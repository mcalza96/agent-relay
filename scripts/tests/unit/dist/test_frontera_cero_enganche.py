"""FRONTERA-CERO-ENGANCHE: el núcleo no nombra el harness de un enganche.

Candado en rojo sin el fix: (a) un adapter mínimo instala su enganche sin que
`install.py` conozca su nombre; (b) `adapters/lib/*.js` no nombra ningún
harness; (c) una entrada instalada con la forma vieja se reescribe al reinstalar
y el plugin cargado sigue entregando la fábrica del puerto.
"""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parents[2]
RAIZ = HERE.parents[1]

import arbol_real  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import harness as puerto  # noqa: E402
from dist import install  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único



class AdapterMinimoTest(unittest.TestCase):
    def test_enganche_se_instala_sin_nombre_en_el_nucleo(self):
        with tempfile.TemporaryDirectory() as temporal:
            base = Path(temporal, "adapters")
            (base / "minimo").mkdir(parents=True)
            (base / "minimo" / "harness.py").write_text(
                "MATRIZ = {}\nCAPACIDADES = frozenset()\nBINARIO_HUMO = 'x'\n"
                "def crear(root, capacidades=None):\n    return None\n", encoding="utf-8")
            (base / "minimo" / "enganche.js").write_text(
                "export function crear(project) { return { id: 'minimo.enganche' }; }\n",
                encoding="utf-8")
            proyecto = Path(temporal, "proyecto")
            proyecto.mkdir()
            config_local(proyecto).write_text(
                f'gestion = "{Path(temporal, "gestion")}"\n', encoding="utf-8")

            instalados = []

            class Instancia:
                def instalar_guard(self, repo):
                    destino = Path(repo, ".minimo", "hook.txt")
                    destino.parent.mkdir(parents=True, exist_ok=True)
                    destino.write_text("instalado")
                    instalados.append(repo)

            mod = mock.Mock(crear=lambda root: Instancia())
            with mock.patch.object(puerto, "registrados", return_value=["minimo"]), \
                 mock.patch.object(puerto, "cargar", return_value=mod), \
                 mock.patch.object(puerto, "conectar_ancla", return_value=True):
                self.assertEqual(install.install(proyecto, proponer=False, adapters_dir=base), [])

            self.assertEqual(instalados, [str(proyecto)])
            self.assertEqual((proyecto / ".minimo" / "hook.txt").read_text(), "instalado")
            self.assertIn("export default crear(", (proyecto / ".minimo/plugin/enganche.js").read_text())
            self.assertNotIn("minimo", Path(install.__file__).read_text(encoding="utf-8"))

    def test_lib_no_nombra_harness(self):
        marcadas = sorted(v for v in arbol_real.violaciones_reales()
                          if v[0] == "R2" and v[1].startswith("adapters/lib/"))
        self.assertEqual(marcadas, [], f"adapters/lib nombra un harness: {marcadas}")


    def test_forma_vieja_se_reescribe_al_reinstalar(self):
        with tempfile.TemporaryDirectory() as temporal:
            proyecto = Path(temporal, "proyecto")
            proyecto.mkdir()
            config_local(proyecto).write_text(
                f'gestion = "{Path(temporal, "gestion")}"\n', encoding="utf-8")
            self.assertEqual(install.install(proyecto, proponer=False), [])
            plugin = proyecto / ".opencode/plugin/guard.js"
            vigente = plugin.read_text(encoding="utf-8")
            self.assertIn('const { crear } = await load("adapters/opencode/guard.js");', vigente)
            self.assertIn("export default crear(", vigente)
            self.assertNotIn("createGuard", vigente)

            plugin.write_text(vigente.replace("crear", "createGuard"), encoding="utf-8")
            self.assertIn(".opencode/plugin/guard.js", install.install(proyecto, check=True))
            self.assertEqual(install.install(proyecto, proponer=False), [])
            self.assertEqual(plugin.read_text(encoding="utf-8"), vigente)
            self.assertIn("export function crear(",
                          (RAIZ / "adapters/opencode/guard.js").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
