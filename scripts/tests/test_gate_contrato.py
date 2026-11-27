"""Kit de conformidad del contrato del gate (F0, plan núcleo-testing).

Un caso por capacidad contra un ecosistema falso en `sh`: sin Python ni Node
como sujeto de prueba. `completa` y `resultados` son reales; las otras tres
quedan `pendiente` con su ticket. El meta-test impide agregar una capacidad sin
caso o una clave suelta en el lector. El trinquete de lenguaje congela la deuda
del núcleo por archivo: la cuenta real debe ser igual a la congelada.
"""
import ast
import contextlib
import io
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from xml.etree import ElementTree

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))
sys.path.insert(0, str(HERE))
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

FIXTURA = HERE / "fixtures" / "eco_falso"
CASOS = {
    "completa": "test_completa",
    "resultados": "test_resultados",
    "afectados": "test_afectados",
    "compartidos": "test_compartidos",
    "rojo": "test_rojo",
}
NUCLEO = (
    "scripts/dw/gate.py", "scripts/dw/rojo.py", "scripts/dw/cierre.py",
    "scripts/dw/registro.py", "scripts/dw/entrega.py", "scripts/dw/fallos.py",
    "scripts/dw/fases.py", "scripts/gate_cola.py",
)
TOKEN = re.compile(r"unittest|pytest|PYTHONPATH|python3|\.py\b|node_modules|_FailedTest|No module named")


def _proyecto(destino, *, con_resultados=True, sin=None, rojo=None,
              entrega=None, compartidos=None):
    """Proyecto temporal que declara el runner sh, con JUnit y rojo opcionales."""
    gate = f"sh {shlex.quote(str(FIXTURA / 'correr.sh'))} {shlex.quote(str(destino))}"
    lineas = [f"gate = \"{gate}\""]
    if con_resultados:
        lineas.append('junit = "resultados.xml"')
    if rojo is not None:
        lineas.append(f'rojo = "{rojo}"')
        lineas.append('tests_glob = "*.prueba"')
    if entrega:
        lineas.append(f"gate_entrega = \"{entrega}\"")
    if compartidos:
        lineas.append("compartidos = [" + ", ".join('"%s"' % c for c in compartidos) + "]")
    if sin:
        lineas.append("[gate_sin]")
        lineas += [f'{cap} = "{motivo}"' for cap, motivo in sin.items()]
    for prueba in FIXTURA.glob("*.prueba"):
        shutil.copy(prueba, destino)
    (Path(destino) / ".scrum.toml").write_text("\n".join(lineas) + "\n", encoding="utf-8")


@integracion
class ContratoEcoFalsoTest(unittest.TestCase):
    """Los dos casos reales: el gate corre el runner sh y el JUnit se lee."""

    def corre_gate(self, comando):
        """Corre el runner sh del ecosistema falso; fuera del test (T1)."""
        return subprocess.run(shlex.split(comando), capture_output=True,
                              text=True, timeout=30)

    @lento('gate real sobre ecosistema falso: corre el runner sh y escribe el JUnit')
    def test_completa(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp)
            estado = contrato.matriz(tmp)["completa"]
            self.assertEqual(estado["estado"], "declarada")
            done = self.corre_gate(estado["valores"]["gate"])
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertTrue((Path(tmp) / "resultados.xml").is_file())

    def _assert_resultados(self, junit, nombres, bueno, malo):
        """Los mismos asserts para el ecosistema falso y para el adapter."""
        casos = {c.get("name"): c for c in ElementTree.parse(junit).iter("testcase")}
        self.assertEqual(set(casos), nombres)
        for caso in casos.values():
            self.assertTrue(caso.get("classname"))
            self.assertTrue(caso.get("time"))
        self.assertIsNone(casos[bueno].find("failure"))
        self.assertIsNotNone(casos[malo].find("failure"))

    @lento('gate real sobre ecosistema falso: corre el runner sh y lee el JUnit')
    def test_resultados(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp)
            estados = contrato.matriz(tmp)
            done = self.corre_gate(estados["completa"]["valores"]["gate"])
            self.assertEqual(done.returncode, 0, done.stderr)
            junit = Path(tmp) / estados["resultados"]["valores"]["junit"]
            self._assert_resultados(junit, {"ejemplo_ok", "ejemplo_falla"},
                                    "ejemplo_ok", "ejemplo_falla")

    @lento('mismo caso resultados contra el adapter de unittest')
    def test_resultados_con_el_adapter(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "test_ejemplo.py").write_text(
                "import unittest\n"
                "class T(unittest.TestCase):\n"
                "    def test_ejemplo_ok(self): pass\n"
                "    def test_ejemplo_falla(self): self.fail('boom')\n", encoding="utf-8")
            sys.path.insert(0, str(SCRIPTS.parent / "adapters" / "gate"))
            import python_unittest
            junit = Path(tmp) / "resultados.xml"
            argv = [str(SCRIPTS.parent / "adapters" / "gate" / "python_unittest.py"),
                    "correr", "--junit", str(junit), "--", "test_ejemplo"]
            with patch.object(sys, "argv", argv), \
                 patch.object(python_unittest.os, "getcwd", return_value=tmp):
                self.assertEqual(python_unittest._main(), 1)
            self._assert_resultados(junit, {"test_ejemplo_ok", "test_ejemplo_falla"},
                                    "test_ejemplo_ok", "test_ejemplo_falla")

    @lento('rojo real sobre ecosistema falso: el comando declarado deja el JUnit')
    def test_rojo(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            runner = shlex.quote(str(FIXTURA / "correr.sh"))
            _proyecto(tmp, rojo=f"sh {runner} {shlex.quote(tmp)} {{tests}}")
            estado = contrato.matriz(tmp)["rojo"]
            self.assertEqual(estado["estado"], "declarada")
            comando = contrato.rojo(tmp)
            self.assertIn("correr.sh", comando)
            done = self.corre_gate(comando.replace("{tests}", ""))
            self.assertEqual(done.returncode, 0, done.stderr)
            junit = Path(tmp) / "resultados.xml"
            casos = {c.get("name"): c for c in ElementTree.parse(junit).iter("testcase")}
            self.assertEqual(set(casos), {"ejemplo_ok", "ejemplo_falla"})
            self.assertIsNone(casos["ejemplo_ok"].find("failure"))
            self.assertIsNotNone(casos["ejemplo_falla"].find("failure"))

    @lento('afectados real: el fixture de contrato recibe GATE_BASE y GATE_HEAD')
    def test_afectados(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            sel = Path(tmp) / "sel.sh"
            junit = shlex.quote(str(Path(tmp) / "resultados.xml"))
            correr = shlex.quote(str(FIXTURA / "correr.sh"))
            recibido = shlex.quote(str(Path(tmp) / "recibido.txt"))
            sel.write_text(
                '#!/bin/sh\n'
                f'printf "%s %s" "$GATE_BASE" "$GATE_HEAD" > {recibido}\n'
                f'JUNIT={junit} sh {correr} {shlex.quote(tmp)}\n', encoding="utf-8")
            _proyecto(tmp, entrega=f"sh {shlex.quote(str(sel))}")
            estado = contrato.matriz(tmp)["afectados"]
            self.assertEqual(estado["estado"], "declarada")
            done = self.corre_sel(str(sel))
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertEqual((Path(tmp) / "recibido.txt").read_text(), "base-123 head-456")

    def corre_sel(self, ruta):
        """Corre el selector sh del fixture (T1: el proceso vive fuera del test)."""
        entorno = os.environ.copy()
        entorno.update(GATE_BASE="base-123", GATE_HEAD="head-456")
        return subprocess.run(["sh", ruta], capture_output=True, text=True,
                              env=entorno, timeout=30)

    @lento('compartidos real: el contrato lee la lista declarada en .scrum.toml')
    def test_compartidos(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, compartidos=["config.txt"])
            estado = contrato.matriz(tmp)["compartidos"]
            self.assertEqual(estado["estado"], "declarada")
            self.assertEqual(contrato.compartidos(tmp), {"config.txt"})


class ContratoPendienteTest(unittest.TestCase):
    """Las tres capacidades sin entregar: estado y ticket, sin fingir soporte."""

    def _estado(self, capacidad):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, con_resultados=False)
            return contrato.matriz(tmp)[capacidad]

    def test_rojo_pendiente(self):
        self.assertEqual(self._estado("rojo"),
                         {"estado": "pendiente", "ticket": "ROJO-POR-CONTRATO"})

    def test_sin_junit_nombre_resultados_y_que_se_pierde(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, con_resultados=False)
            salida = io.StringIO()
            with contextlib.redirect_stdout(salida):
                self.assertEqual(contrato.main([tmp]), 0)
            texto = salida.getvalue()
            self.assertIn("resultados", texto)
            self.assertIn("no declarada", texto)
            self.assertIn(contrato.SIN["resultados"], texto)

    def test_no_soporta_lee_motivo_de_gate_sin(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, con_resultados=False, sin={"resultados": "costos corre su runner"})
            self.assertEqual(contrato.matriz(tmp)["resultados"],
                             {"estado": "no-soporta", "motivo": "costos corre su runner"})


class MetaContratoTest(unittest.TestCase):
    def test_casos_igual_a_capacidades(self):
        import dw.contrato as contrato
        self.assertEqual(set(CASOS), set(contrato.CAPACIDADES))
        for capacidad, metodo in CASOS.items():
            self.assertTrue(hasattr(ContratoEcoFalsoTest, metodo) or
                            hasattr(ContratoPendienteTest, metodo), capacidad)

    def test_claves_leidas_pertenecen_a_capacidades(self):
        import dw.contrato as contrato
        arbol = ast.parse((SCRIPTS / "dw" / "contrato.py").read_text(encoding="utf-8"))
        leidas = set()
        for nodo in ast.walk(arbol):
            if (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute)
                    and nodo.func.attr == "get" and isinstance(nodo.func.value, ast.Name)
                    and nodo.func.value.id == "datos"):
                leidas.update(a.value for a in nodo.args
                              if isinstance(a, ast.Constant) and isinstance(a.value, str))
            elif (isinstance(nodo, ast.Subscript) and isinstance(nodo.value, ast.Name)
                  and nodo.value.id == "datos" and isinstance(nodo.slice, ast.Constant)
                  and isinstance(nodo.slice.value, str)):
                leidas.add(nodo.slice.value)
        self.assertLessEqual(leidas, contrato.CLAVES | {contrato.TABLA_RENUNCIA})

    def test_lector_ignora_claves_ajenas(self):
        import dw.contrato as contrato
        with tempfile.TemporaryDirectory() as tmp:
            lineas = [f'{c} = "valor"' for c in contrato.CLAVES]
            lineas.append('clave_fantasma = "no"')
            (Path(tmp) / ".scrum.toml").write_text("\n".join(lineas) + "\n", encoding="utf-8")
            estados = contrato.matriz(tmp)
        self.assertTrue(all(e["estado"] == "declarada" for e in estados.values()))
        self.assertNotIn("clave_fantasma", str(estados))


class TrinqueteLenguajeTest(unittest.TestCase):
    def test_cuenta_congelada_por_archivo(self):
        congelado = {}
        for linea in (SCRIPTS / "gate-lenguaje.txt").read_text(encoding="utf-8").splitlines():
            ruta, cuenta = linea.split()
            congelado[ruta] = int(cuenta)
        self.assertEqual(set(congelado), set(NUCLEO))
        for ruta, cuenta in congelado.items():
            real = len(TOKEN.findall((SCRIPTS.parent / ruta).read_text(encoding="utf-8")))
            self.assertEqual(real, cuenta, ruta)


if __name__ == "__main__":
    unittest.main()
