"""ENTREGA-CORRE-GATE-ENTREGA: la entrega corre el `gate_entrega` declarado.

Criterios 1-5 del ticket, con dobles: ni git real ni procesos. El único
recorrido sobre el árbol real (criterio 5) usa el `git` del repositorio y deja
la fila `etapa: entrega` en el registro. Sin `sys.path`/`sys.modules` a nivel
de módulo: la ruta se resuelve dentro de las pruebas.
"""
import io
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch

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


class EntregaCorreGateTest(unittest.TestCase):
    """Dobles sobre el núcleo: la fila y el veredicto salen del JUnit leído."""

    def setUp(self):
        _rutas()
        from gate import failures as fallos; from gate import runner as gate
        self.gate, self.fallos = gate, fallos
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
    def test_junit_con_failure_es_rojo_y_no_escribe_recibo(self):
        xml = _junit(1, fallidos=1, nombres=["unit.x.test_y"])
        import gate.queue as gate_cola
        from worktree import delivery as entrega
        pedido = {"id": "G-1", "project": str(self.proyecto), "sha": HEAD, "request_id": "T-1--PM-x--001",
                  "ticket": "T-1", "pr": None, "clase": "mejora", "root": str(Path(self.temp.name) / "inbox"),
                  "gate_base": BASE, "espera_s": 0.0}
        # GATE-BASE-CARGO R2: el doble de `_correr` deja el mismo JUnit rojo en
        # la corrida de la base, así que `rojos_heredados` lo daría por
        # heredado y `veredicto_rojo` intentaría escribir el recibo. Este test
        # comprueba un rojo NUEVO (sin recibo); la atribución se prueba en
        # test_entrega_rojo_de_base.py y test_gate_base_cargo.py.
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(xml, 1, "FALLO\n")), \
             patch.object(self.gate, "_destino_entrega", return_value=BASE), \
             patch.object(self.gate, "rojos_heredados", return_value=None), \
             patch.object(entrega, "pedido_vivo", return_value={}), \
             patch.object(entrega, "completar") as completar:
            with self.assertRaises(ValueError) as ctx:
                self._entregar()
            self.assertIn("tests fallidos: entrega > unit.x.test_y", str(ctx.exception))
            self.assertEqual(self.filas[-1]["resultado"], "rojo")
            self.assertEqual(self.filas[-1]["tests"]["fallidos"], 1)
            self.assertEqual(self.filas[-1]["etapa"], "entrega")
            estado, causa = gate_cola._ejecutar_entrega(pedido)
        self.assertEqual(estado, "rojo")
        self.assertIn("no se escribe el recibo", causa)
        completar.assert_not_called()

    def test_modulo_con_punto_ya_no_impide_correr_el_comando(self):
        """Causa del bug: `_comando_incremental` rechaza `unit.x.test_y`; el comando declarado no."""
        self.assertIsNone(self.gate._comando_incremental(
            "python3 -m unittest discover -s scripts/tests", ["unit.x.test_y"]))
        xml = _junit(2)
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(xml)):
            self._entregar()
        self.assertEqual(self.corridas[0][0], COMANDO)

    # Criterio 2: comando no Python, JUnit con 2 testcase.
    def test_comando_no_python_da_tests_y_modo_incremental(self):
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(_junit(2))):
            self._entregar()
        fila = self.filas[-1]
        self.assertEqual((fila["tests"]["corridos"], fila["modo"], fila["etapa"]), (2, "incremental", "entrega"))
        self.assertEqual(fila["comando"], COMANDO)

    # Criterio 3: JUnit con 0 tests -> rojo sin-resultados.
    def test_junit_vacio_es_rojo_sin_resultados(self):
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(_junit(0))):
            with self.assertRaisesRegex(ValueError, "sin resultados"):
                self._entregar()
        self.assertEqual(self.filas[-1]["motivo"], "sin-resultados")
        self.assertEqual(self.filas[-1]["resultado"], "rojo")

    # Criterio 4: GATE_BASE y GATE_HEAD llegan al comando (el doble los escribe en el JUnit).
    def test_gate_base_y_head_llegan_al_comando(self):
        def nombre(env):
            return f"{env['GATE_BASE']}_{env['GATE_HEAD']}"
        with patch.object(self.gate, "_correr_en_temporal",
                          side_effect=self._correr(_junit(1), en_junit=nombre)):
            self._entregar()
        self.assertEqual(self.corridas[0][1]["GATE_BASE"], BASE)
        self.assertEqual(self.corridas[0][1]["GATE_HEAD"], HEAD)
        self.assertIn(f"{BASE}_{HEAD}", self.xml)  # el doble lo escribió en el JUnit

    def test_sin_gate_entrega_no_corre_y_lo_dice_en_la_fila(self):
        self._config(gate_entrega=None)
        with patch.object(self.gate, "_correr_en_temporal",
                          side_effect=AssertionError("sin comando no se corre")) as correr:
            self.assertEqual(self._entregar(), HEAD)
        correr.assert_not_called()
        self.assertEqual(self.filas[-1]["motivo"], "sin gate_entrega")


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
