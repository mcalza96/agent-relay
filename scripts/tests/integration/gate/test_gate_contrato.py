"""Kit de conformidad del contrato del gate (F0, plan núcleo-testing).

Un caso real por capacidad contra un ecosistema falso en `sh`: sin Python ni
Node como sujeto de prueba. El kit no tiene casos `pendiente`; el meta-test
impide agregar una capacidad sin caso o una clave suelta en el lector. El
núcleo no nombra lenguaje: el test exige cero menciones por archivo.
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

CANDADO_GLOBAL = True

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

FIXTURA = HERE.parents[1] / "fixtures" / "eco_falso"
CASOS = {
    "completa": "test_completa",
    "resultados": "test_resultados",
    "afectados": "test_afectados",
    "compartidos": "test_compartidos",
    "rojo": "test_rojo",
    "estado": "test_estado",
}
NUCLEO = (
    "scripts/gate/runner.py", "scripts/gate/red.py", "scripts/worktree/close.py",
    "scripts/worktree/register.py", "scripts/worktree/delivery.py", "scripts/gate/failures.py",
    "scripts/core/phases.py", "scripts/gate/queue.py",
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
    config_local(Path(destino)).write_text("\n".join(lineas) + "\n", encoding="utf-8")


@integracion
class ContratoEcoFalsoTest(unittest.TestCase):
    """Los dos casos reales: el gate corre el runner sh y el JUnit se lee."""

    def corre_gate(self, comando):
        """Corre el runner sh del ecosistema falso; fuera del test (T1)."""
        return subprocess.run(shlex.split(comando), capture_output=True,
                              text=True, timeout=30)

    @lento('gate real sobre ecosistema falso: corre el runner sh y escribe el JUnit')
    def test_completa(self):
        from core import receipt_contract as contrato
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
        from core import receipt_contract as contrato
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
        from core import receipt_contract as contrato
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
        from core import receipt_contract as contrato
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
        from core import receipt_contract as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, compartidos=["config.txt"])
            estado = contrato.matriz(tmp)["compartidos"]
            self.assertEqual(estado["estado"], "declarada")
            self.assertEqual(contrato.compartidos(tmp), {"config.txt"})

    def preparar_repo_estado(self, destino):  # T1: git vive fuera del test
        from core import receipt_contract as contrato
        p = Path(destino) / "app"; p.mkdir()
        (p / "vendor").mkdir(); (p / "vendor" / "v.txt").write_text("original\n")
        (p / ".gitignore").write_text("vendor/\ncache/\n"); (p / "lock.txt").write_text("v1\n")
        cfg = p / contrato.RUTA_RESERVA
        cfg.write_text('[estado]\ndependencias = ["vendor"]\ncaches = ["cache"]\nclave = ["lock.txt"]\n')
        g = lambda *a: subprocess.run(["git", "-C", str(p), *a], check=True, capture_output=True)
        s = lambda: subprocess.run(["git", "-C", str(p), "rev-parse", "HEAD"], check=True, capture_output=True, text=True).stdout.strip()
        g("init", "-qb", "main"); g("add", ".")
        c = ["-c", "user.name=F", "-c", "user.email=f@x", "commit", "-qm"]
        g(*c, "base"); sha1 = s(); (p / "lock.txt").write_text("v2\n"); g("add", "."); g(*c, "v2"); sha2 = s()
        return str(p), cfg, sha1, sha2

    @lento('gate real con [estado]: clona, publica cachés con clave y no publica en rojo')
    def test_estado(self):
        from gate import runner as dw_gate
        with tempfile.TemporaryDirectory() as tmp:
            p, cfg, sha1, sha2 = self.preparar_repo_estado(tmp)
            correr = lambda cmd, sha=sha1, **kw: dw_gate._correr_en_temporal(p, sha, cmd, **kw)[0]
            codigo, _, visto = dw_gate._correr_en_temporal(
                p, sha1, "sh -c 'test -f vendor/v.txt && mkdir -p cache && printf y > cache/y && printf m > vendor/v.txt'",
                despues=lambda d: ((Path(d) / "vendor" / "v.txt").is_file(), (Path(d) / "vendor").is_symlink(),
                                   (Path(d) / "vendor" / "v.txt").read_text(), (Path(p) / "vendor" / "v.txt").read_text()))
            clon, simbolico, escrito, original = visto
            self.assertEqual((codigo, clon, escrito, original), (0, True, "m", "original\n"))
            if sys.platform == "darwin": self.assertFalse(simbolico)
            for cmd, esperado, sha in (("sh -c 'test -f cache/y'", 0, sha1), ("sh -c 'test ! -f cache/y'", 0, sha2),
                                       ("sh -c 'mkdir -p cache && printf z > cache/z && exit 1'", 1, sha1), ("sh -c 'test ! -f cache/z'", 0, sha1)):
                self.assertEqual(bool(correr(cmd, sha)), bool(esperado))
            cfg.write_text(""); self.assertEqual(correr("sh -c 'test ! -e vendor/v.txt'"), 0)

    @lento('GATE-TIBIO: el worktree del gate se reutiliza, limpio, y conserva solo las dependencias vigentes')
    def test_estado_tibio(self):
        from gate import runner as dw_gate
        with tempfile.TemporaryDirectory() as tmp:
            p, cfg, sha1, sha2 = self.preparar_repo_estado(tmp)
            mira = lambda d: (d, os.stat(Path(d) / "vendor" / "v.txt").st_ino)
            # 1ª corrida: ensucia el árbol (versionado, sin versionar e ignorado) y la dependencia.
            codigo, _, (d1, ino1) = dw_gate._correr_en_temporal(
                p, sha1, "sh -c 'printf x > lock.txt && printf n > nuevo.txt && mkdir -p cache && printf c > cache/c'",
                despues=mira)
            self.assertEqual(codigo, 0)
            # 2ª corrida: mismo directorio, misma copia de la dependencia, árbol limpio en sha2.
            codigo, _, (d2, ino2) = dw_gate._correr_en_temporal(
                p, sha2, "sh -c 'test \"$(cat lock.txt)\" = v2 && test ! -e nuevo.txt && test ! -e cache/c'",
                despues=mira)
            self.assertEqual((codigo, d2, ino2), (0, d1, ino1))
            self.assertEqual((Path(p) / "lock.txt").read_text(), "v2\n")
            # El origen cambia (se reinstala): el gate vuelve a clonar.
            os.utime(Path(p) / "vendor", ns=(1, 1)); (Path(p) / "vendor" / "w.txt").write_text("w\n")
            codigo, _, (d3, ino3) = dw_gate._correr_en_temporal(p, sha2, "sh -c 'test -f vendor/w.txt'", despues=mira)
            self.assertEqual((codigo, d3), (0, d1))
            self.assertNotEqual(ino3, ino1)
            # Una ranura ocupada (otro gate en curso) no bloquea: toma otra.
            import fcntl
            from gate import warm_worktree as tibio
            with open(tibio.raiz(p) / "0.lock") as ocupado:
                fcntl.flock(ocupado, fcntl.LOCK_EX)
                codigo, _, (d4, _) = dw_gate._correr_en_temporal(p, sha1, "true", despues=mira)
            self.assertEqual(codigo, 0)
            self.assertNotEqual(d4, d1)


class ContratoSinDeclararTest(unittest.TestCase):
    """Sin `junit` la matriz nombra la capacidad no declarada y qué se pierde.

    El kit ya no tiene casos `pendiente`: las seis capacidades tienen su caso
    real en `ContratoEcoFalsoTest` (cerrado por GATE-RESULTADO-UNICO,
    GATE-FAIL-FAST, ROJO-POR-CONTRATO y GATE-ESTADO-DECLARADO).
    """

    def _estado(self, capacidad):
        from core import receipt_contract as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, con_resultados=False)
            return contrato.matriz(tmp)[capacidad]

    def test_sin_junit_nombre_resultados_y_que_se_pierde(self):
        from core import receipt_contract as contrato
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
        from core import receipt_contract as contrato
        with tempfile.TemporaryDirectory() as tmp:
            _proyecto(tmp, con_resultados=False, sin={"resultados": "costos corre su runner"})
            self.assertEqual(contrato.matriz(tmp)["resultados"],
                             {"estado": "no-soporta", "motivo": "costos corre su runner"})


class MetaContratoTest(unittest.TestCase):
    def test_casos_igual_a_capacidades(self):
        from core import receipt_contract as contrato
        self.assertEqual(set(CASOS), set(contrato.CAPACIDADES))
        for capacidad, metodo in CASOS.items():
            self.assertTrue(hasattr(ContratoEcoFalsoTest, metodo) or
                            hasattr(ContratoSinDeclararTest, metodo), capacidad)

    def test_claves_leidas_pertenecen_a_capacidades(self):
        from core import receipt_contract as contrato
        arbol = ast.parse((SCRIPTS / "core/receipt_contract.py").read_text(encoding="utf-8"))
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
        from core import receipt_contract as contrato
        with tempfile.TemporaryDirectory() as tmp:
            lineas = [f'{c} = "valor"' for c in contrato.CLAVES]
            lineas.append('clave_fantasma = "no"')
            config_local(Path(tmp)).write_text("\n".join(lineas) + "\n", encoding="utf-8")
            estados = contrato.matriz(tmp)
        self.assertTrue(all(e["estado"] == "declarada" for e in estados.values()))
        self.assertNotIn("clave_fantasma", str(estados))


class NucleoSinLenguajeTest(unittest.TestCase):
    def test_cero_menciones_en_el_nucleo(self):
        for ruta in NUCLEO:
            fuente = (SCRIPTS.parent / ruta).read_text(encoding="utf-8")
            self.assertEqual(TOKEN.findall(fuente), [], ruta)
        rutas = re.compile(r"node_modules|\.venv\b|tsbuildinfo|\.next\b")
        for fuente in sorted((SCRIPTS / "dw").glob("*.py")): self.assertEqual(rutas.findall(fuente.read_text(encoding="utf-8")), [], str(fuente))


if __name__ == "__main__":
    unittest.main()
