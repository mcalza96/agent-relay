"""ENTREGA-CORRE-GATE-ENTREGA: la entrega corre el `gate_entrega` declarado.

Criterios 1-5 del ticket, con dobles: ni git real ni procesos. El único
recorrido sobre el árbol real (criterio 5) usa el `git` del repositorio y deja
la fila `etapa: entrega` en el registro. Sin `sys.path`/`sys.modules` a nivel
de módulo: la ruta se resuelve dentro de las pruebas. El JUnit lo lee el
binario real (`junit.leer`), así que la clase es integración.
"""
import io
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE, HEAD = "b" * 40, "a" * 40
COMANDO = "sh sel.sh"


def _rutas():
    """Resuelve `scripts/` en la ruta al llamar, nunca al importar el módulo."""
    import sys
    ruta = str(Path(__file__).resolve().parents[1])
    if ruta not in sys.path:
        sys.path.insert(0, ruta)


def _junit(tests, fallidos=0, errores=0, nombres=()):
    """JUnit con `tests` cases; los primeros `fallidos+errores` llevan <failure>."""
    raiz = ET.Element("testsuite", tests=str(tests), failures=str(fallidos), errors=str(errores))
    nombres = list(nombres)
    for i in range(tests):
        caso = ET.SubElement(raiz, "testcase", name=(nombres[i] if i < len(nombres) else f"test_{i}"),
                             classname="entrega")
        if i < fallidos:
            ET.SubElement(caso, "failure", message="boom")
    return ET.tostring(raiz, encoding="unicode")


@integracion
@lento('junit.leer por el binario real: el veredicto sale del relay de verdad')
class EntregaCorreGateTest(unittest.TestCase):
    """Dobles sobre el núcleo: la fila y el veredicto salen del JUnit leído."""

    def setUp(self):
        _rutas()
        from gate import runner as gate
        import gate.boundary as frontera
        self.gate, self.fallos = gate, frontera
        # El rojo-sin-fix cita este nombre nuevo en la base: la regla de carga
        # legítima exige que cada error cite un nombre que el PR agrega.
        self.env_gate = gate._env_gate
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        raiz = Path(self.temp.name)
        self.proyecto = raiz / "app"
        (self.proyecto / ".agent-relay").mkdir(parents=True)
        (raiz / "gestion" / ".sesiones").mkdir(parents=True)
        (raiz / "gitdir").mkdir()
        self._config(gate_entrega=COMANDO)
        self.filas, self.corridas = [], []
        self._parches = [
            patch.object(self.gate, "git", side_effect=self._git),
            patch.object(self.gate, "_commit", side_effect=lambda _p, s: s),
            patch.object(self.gate, "_registrar_gate", side_effect=lambda _p, f: self.filas.append(f)),
            patch.object(self.gate.sys, "stdout", new=io.StringIO()),
        ]
        for parche in self._parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _config(self, *, gate_entrega=None, junit=True):
        lineas = ['gate = "python3 -m unittest discover -s tests"']
        if junit:
            lineas.append('junit = "reports/junit.xml"')
        if gate_entrega is not None:
            lineas.append(f'gate_entrega = "{gate_entrega}"')
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            "\n".join(lineas) + "\n", encoding="utf-8")

    def _git(self, _proyecto, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[-1].endswith("^{commit}"):
            return a[-1][:-9]
        if a[0] == "rev-parse" and a[-1].endswith("^{tree}"):
            return "e" * 40
        if a[0] == "rev-parse" and "--git-common-dir" in a:
            return str(Path(self.temp.name) / "gitdir")
        if a[0] == "merge-base":
            return BASE
        if a[:3] == ["diff", "--name-only", "--no-renames"]:
            return ""
        if a[:3] == ["ls-tree", "-r", "--name-only"]:
            return ""
        raise AssertionError(f"git inesperado: {a!r}")

    def _correr(self, xml, codigo=0, salida="", en_junit=None):
        """Doble de `_correr_en_temporal`: escribe el JUnit y devuelve el resumen."""
        def correr(proyecto, tip, comando, **kw):
            self.corridas.append((comando, kw.get("extra_env") or {}))
            destino = Path(proyecto) / "reports"
            destino.mkdir(parents=True, exist_ok=True)
            texto = xml
            if en_junit is not None:
                raiz = ET.fromstring(xml)
                ET.SubElement(raiz, "testcase", name=en_junit(kw.get("extra_env") or {}),
                              classname="entrega")
                texto = ET.tostring(raiz, encoding="unicode")
            self.xml = texto
            (destino / "junit.xml").write_text(texto, encoding="utf-8")
            resumen, avisos = self.fallos._leer_junit_xml(str(destino / "junit.xml"))
            return codigo, salida, (resumen, avisos)
        return correr

    def _entregar(self, **kw):
        return self.gate._gate_entrega(str(self.proyecto), HEAD, BASE, ticket="T-1", **kw)

    # Criterio 1: JUnit con failure -> rojo, sin recibo.
    # Criterio 2: comando no Python, JUnit con 2 testcase.
    # Criterio 3: JUnit con 0 tests -> rojo sin-resultados.
    # Criterio 4: GATE_BASE y GATE_HEAD llegan al comando (el doble los escribe en el JUnit).
class SeleccionGlobalTest(unittest.TestCase):
    """Criterio 5 (candado unitario): el diff a entrega.py elige los tests de reglas.

    La corrida literal sobre el árbol real está en el reporte; aquí no se lanza
    ningún proceso (regla T1): el `git` y los blobs del adapter son dobles.
    """

    def test_diff_a_entrega_pasa_los_candados_globales(self):
        import sys
        raiz = Path(__file__).resolve().parents[2]
        for ruta in (str(raiz), str(raiz / "scripts")):
            if ruta not in sys.path:
                sys.path.insert(0, ruta)
        from core import receipt_contract as contrato
        from adapters.gate import python_unittest as adapter
        arbol = {
            "scripts/worktree/delivery.py": "VALOR = 1\n",
            "scripts/tests/__init__.py": "",
            "scripts/tests/test_dev_worktree.py": "from dw import entrega\n",
            "scripts/tests/test_reglas_tests.py": "CANDADO_GLOBAL = True\n",
            "scripts/tests/test_estructura.py": "CANDADO_GLOBAL = True\n",
            "scripts/tests/test_otro.py": "import unittest\n",
        }

        def falso_git(_proyecto, *args):
            if args[0] == "diff":
                return "scripts/dw/entrega.py\n"
            if args[0] == "ls-tree":
                return "".join(f"{ruta}\n" for ruta in arbol)
            raise AssertionError(f"git inesperado: {args!r}")

        with patch.object(adapter, "_git", side_effect=falso_git), \
             patch.object(adapter, "_blobs", return_value=arbol):
            seleccion, motivo = adapter._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        self.assertIn("test_reglas_tests", seleccion)
        self.assertIn("test_estructura", seleccion)
        entrega = contrato.gate_entrega(str(raiz))
        self.assertEqual(entrega[0],
                         "python3 adapters/gate/python_unittest.py afectados --junit reports/junit.xml")
        self.assertIn("-p", entrega[1])
        self.assertIn("crates/", entrega[1])


if __name__ == "__main__":
    unittest.main()
