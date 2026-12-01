"""Modo retiro del codemod: una regla X por caso, sin git y sin tocar el árbol.

La carga del mover se hace POR RUTA dentro de una función (cabecera limpia),
igual que en `test_mover.py`. Todo entra como `{ruta: texto}` en memoria.
"""
import importlib.util
import tempfile
import unittest
from pathlib import Path
from types import ModuleType

PUENTE = "from core.bridge import alias; alias(__name__)\n"
TABLA = {"gate_cola": ("gate", "queue"), "dw.gate": ("gate", "runner"),
         "dw.nucleo": ("worktree", "state"), "focus": ("board", "focus")}
ENTRADAS = ("focus",)

import cli.relay as relay  # noqa: E402 -- el runner ya trae `scripts/` en el path


def mover():
    ruta = Path(__file__).resolve().parents[3] / "dist" / "mover.py"
    spec = importlib.util.spec_from_file_location("mover_retiro_bajo_prueba", ruta)
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


def arbol():
    return {
        "scripts/gate/queue.py": PUENTE,
        "scripts/gate/queue.py": "X = 1\n",
        "scripts/gate/runner.py": PUENTE,
        "scripts/gate/runner.py": "Y = 1\n",
        "scripts/worktree/state.py": PUENTE,
        "scripts/worktree/state.py": "Z = 1\n",
        "scripts/board/focus.py": PUENTE,
        "scripts/board/focus.py": "W = 1\n",
    }


def plan(textos, decisiones=None, tabla=None, paquete=None, entradas=ENTRADAS):
    return mover().plan_retiro(textos, paquete, decisiones=decisiones,
                               tabla=tabla or TABLA, launchers=(), entradas=entradas)


def reglas(resultado, regla):
    return [e for e in resultado.ediciones if e.regla == regla]


def pendientes(resultado, regla):
    return [p for p in resultado.pendientes if p.regla == regla]


class ReglasX(unittest.TestCase):
    """Cada regla con su caso real y, cuando aplica, su vecino PENDIENTE."""

    def test_x1_imports_conserva_el_nombre_local(self):
        cliente = ("import gate_cola\nfrom gate_cola import X\n"
                   "from dw import nucleo\nimport dw.nucleo\n")
        p = plan({**arbol(), "scripts/cliente.py": cliente})
        self.assertEqual(sorted(e.despues for e in reglas(p, "X1")),
                         ["from worktree import state as nucleo", "gate.queue",
                          "gate.queue as gate_cola"])
        self.assertEqual([h.fragmento for h in pendientes(p, "X1")], ["import dw.nucleo"])
        self.assertEqual(len(p.textos["scripts/cliente.py"].splitlines()), 4)

    def test_x2_patch_por_cadena(self):
        p = plan({**arbol(), "scripts/tests/test_x.py":
                  'with mock.patch("gate_cola.X") as m: pass\n'})
        self.assertEqual([e.despues for e in reglas(p, "X2")], ['"gate.queue.X"'])
        self.assertIn('mock.patch("gate.queue.X")', p.textos["scripts/tests/test_x.py"])

    def test_x3_import_dinamico_y_cadena_armada_pendiente(self):
        cliente = ('importlib.import_module("gate_cola")\n'
                   '__import__("gate_cola")\n'
                   'importlib.import_module("dw" + ".nucleo")\n')
        p = plan({**arbol(), "scripts/cliente.py": cliente})
        self.assertEqual(sorted(e.despues for e in reglas(p, "X3")),
                         ['"gate.queue"', '"gate.queue"'])
        self.assertEqual(len(pendientes(p, "X3")), 1)
        self.assertIn('"dw" + ".nucleo"', pendientes(p, "X3")[0].fragmento)

    def test_x4_ruta_vieja_segun_uso(self):
        cliente = ('R = _paths.ruta_vieja("gate_cola")\n'
                   'N = _paths.ruta_vieja("gate_cola").name\n'
                   'import os.path\n'
                   'B = os.path.basename(_paths.ruta_vieja("gate_cola"))\n')
        p = plan({**arbol(), "scripts/cliente.py": cliente})
        self.assertEqual(sorted(e.despues for e in reglas(p, "X4")),
                         ['"gate_cola.py"', '"gate_cola.py"',
                          '_paths.ruta_nueva("gate_cola")'])
        texto = p.textos["scripts/cliente.py"]
        self.assertIn('N = "gate_cola.py"', texto)
        self.assertIn('B = "gate_cola.py"', texto)
        self.assertIn('R = _paths.ruta_nueva("gate_cola")', texto)

    def test_x5_literales_de_mover(self):
        p = plan({**arbol(), "scripts/tests/test_x.py":
                  'A = "scripts/gate_cola.py"\nB = "dw/gate.py"\n'
                  'C = ("gate_cola.py",)\n'})
        self.assertEqual(sorted(e.despues for e in reglas(p, "M8")),
                         ['"gate/runner.py"', '"scripts/gate/queue.py"'])
        self.assertEqual(len(pendientes(p, "D1")), 1)

    def test_x6_no_py_solo_pendiente(self):
        texto = "en adapters/lib/x.js: usa scripts/gate_cola.py\n"
        p = plan({**arbol(), "adapters/lib/x.js": texto})
        self.assertEqual([h.regla for h in pendientes(p, "X6")], ["X6"])
        self.assertEqual(reglas(p, "X6"), [])
        self.assertEqual(p.textos["adapters/lib/x.js"], texto)

    def test_x7_frontera_y_capas(self):
        p = plan({**arbol(),
                  "scripts/frontera.txt": "R5 scripts/gate_cola.py:10  # JUGUETE\n"
                                          "R5 scripts/gate/queue.py:20  # VIVA\n",
                  "scripts/capas.txt": "gate_cola -> core\n"})
        self.assertEqual([e.despues for e in reglas(p, "X7")], [""])
        self.assertEqual("R5 scripts/gate_cola.py:10" not in p.textos["scripts/frontera.txt"], True)
        self.assertIn("R5 scripts/gate/queue.py:20", p.textos["scripts/frontera.txt"])
        self.assertEqual([h.regla for h in pendientes(p, "X7")], ["X7"])
        self.assertEqual(p.textos["scripts/capas.txt"], "gate_cola -> core\n")

    def test_conteos_por_regla(self):
        p = plan({**arbol(), "scripts/cliente.py": "import gate_cola\n"})
        self.assertIn("EDIT X1: 1", p.conteos())
        self.assertIn("BORRADO X7: 3", p.conteos())


class CasosReales(unittest.TestCase):
    def test_borra_puente_y_reescribe_importador(self):
        p = plan({**arbol(), "scripts/cliente.py": "import gate_cola\n"})
        self.assertEqual(p.codigo, 0)
        self.assertIn("scripts/gate/queue.py", p.borrados)
        self.assertIn("scripts/gate/runner.py", p.borrados)
        self.assertIn("import gate.queue as gate_cola", p.textos["scripts/cliente.py"])

    def test_entrada_no_se_borra_pero_sus_importadores_se_reescriben(self):
        p = plan({**arbol(), "scripts/cliente.py": "from focus import X\n"})
        self.assertNotIn("scripts/board/focus.py", p.borrados)
        self.assertIn("from board.focus import X", p.textos["scripts/cliente.py"])

    def test_par_en_a_se_salta(self):
        p = plan({"scripts/gate/queue.py": "X = 1\n"})
        self.assertEqual(p.borrados, [])
        self.assertEqual(p.ediciones, [])
        self.assertEqual(p.codigo, 0)

    def test_x1_no_reescribe_importador_de_clave_en_a(self):
        # B1: `harness`, `harness_evidencia` y `procesos` siguen en la raíz con
        # su nombre (estado `a`). Aunque estén en la tabla, no son destino del
        # retiro: X1 no debe reescribir sus importadores hacia `harness.*`.
        tabla = {**TABLA,
                 "harness": ("harness", "__init__"),
                 "harness_evidencia": ("harness", "evidence"),
                 "procesos": ("harness", "processes")}
        textos = {**arbol(),
                  "scripts/harness.py": "X = 1\n",
                  "scripts/harness_evidencia.py": "X = 1\n",
                  "scripts/procesos.py": "X = 1\n",
                  "scripts/cliente.py": ("import procesos\n"
                                         "import harness_evidencia\n"
                                         "import harness\n"
                                         "import gate_cola\n")}
        p = plan(textos, tabla=tabla)
        cliente = p.textos["scripts/cliente.py"]
        self.assertIn("import procesos\n", cliente)
        self.assertIn("import harness_evidencia\n", cliente)
        self.assertIn("import harness\n", cliente)
        self.assertIn("import gate.queue as gate_cola", cliente)
        self.assertEqual(
            [e.despues for e in reglas(p, "X1") if "harness" in e.despues], [],
            "X1 no toca claves en estado a")
        self.assertNotIn("scripts/harness.py", p.borrados)

    def test_retirar_en_manifiesto_mover_deja_el_paquete_sin_puente(self):
        m = mover()
        decisiones = m.Decisiones({"paquete": "gate", "ticket": "T", "retirar": True})
        textos = {"scripts/gate/queue.py": "X = 1\n",
                  "scripts/cliente.py": "import gate_cola\n"}
        base = m.planificar(textos, "gate", decisiones=decisiones,
                            tabla=TABLA, launchers=())
        p = m._retiro.combinar(base, decisiones, TABLA, (), ENTRADAS, None)
        self.assertEqual(p.mv, [("scripts/gate/queue.py", "scripts/gate/queue.py")])
        self.assertEqual(p.borrados, [])  # `git mv` ya retiró la vieja
        self.assertEqual(p.puentes, [])
        self.assertIn("import gate.queue as gate_cola", p.textos["scripts/cliente.py"])
        self.assertNotIn("scripts/gate/queue.py", p.textos)


class MatrizAB(unittest.TestCase):
    """A (cadenas/nombres) + B (rutas a puente borrado): X8 emite EDIT como X1."""

    def _x8(self, texto, ruta="scripts/tests/test_ab.py"):
        p = plan({**arbol(), ruta: texto})
        return p, [e.despues for e in reglas(p, "X8")]

    def test_a_patch_un_nombre(self):
        p, cambios = self._x8('from unittest import mock\n'
                              'mock.patch(target="dw.gate", create=True)\n')
        self.assertEqual(cambios, ['"gate.runner"'])
        self.assertIn('mock.patch(target="gate.runner", create=True)',
                      p.textos["scripts/tests/test_ab.py"])

    def test_a_patch_varios_nombres(self):
        p, cambios = self._x8('from unittest import mock\n'
                              'mock.patch(target="dw.gate.dw.nucleo")\n')
        self.assertEqual(cambios, ['"gate.runner.worktree.state"'])
        self.assertIn('"gate.runner.worktree.state"',
                      p.textos["scripts/tests/test_ab.py"])

    def test_a_import_module(self):
        p, cambios = self._x8('importlib.import_module(name="gate_cola")\n')
        self.assertEqual(cambios, ['"gate.queue"'])
        self.assertIn('import_module(name="gate.queue")',
                      p.textos["scripts/tests/test_ab.py"])

    def test_a_import_dunder(self):
        p, cambios = self._x8('__import__(name="dw.gate")\n')
        self.assertEqual(cambios, ['"gate.runner"'])
        self.assertIn('__import__(name="gate.runner")',
                      p.textos["scripts/tests/test_ab.py"])

    def test_b_lectura_de_puente_borrado(self):
        texto = ('R = (RAIZ / "scripts/gate_cola.py").read_text()\n'
                 'N = "gate_cola.py"\n'
                 'F = "scripts/gate/queue.py"\n'
                 'O = "mi_gate_cola"\n')
        p, cambios = self._x8(texto, "scripts/cliente.py")
        self.assertEqual(sorted(cambios), ['"gate/queue.py"', '"scripts/gate/queue.py"'])
        resultado = p.textos["scripts/cliente.py"]
        self.assertIn('(RAIZ / "scripts/gate/queue.py")', resultado)
        self.assertIn('N = "gate/queue.py"', resultado)
        self.assertIn('F = "scripts/gate/queue.py"', resultado)
        self.assertIn('O = "mi_gate_cola"', resultado)


class DwImports(unittest.TestCase):
    """B3 y `from dw.X`: reescritura en la misma línea, sin PENDIENTE ajeno."""

    def test_from_dw_varios_nombres_con_uno_en_el_plan(self):
        textos = {**arbol(), "scripts/cliente.py": "from dw import nucleo, estado\n"}
        p = plan(textos)
        self.assertEqual(len(p.textos["scripts/cliente.py"].splitlines()), 1)
        self.assertIn("from worktree import state as nucleo",
                      p.textos["scripts/cliente.py"])
        self.assertIn("from worktree import state_store", p.textos["scripts/cliente.py"])
        self.assertEqual(pendientes(p, "X1"), [])

    def test_from_dw_nucleo_con_worktree_en_el_plan(self):
        textos = {**arbol(), "scripts/cliente.py": "from dw.nucleo import x\n"}
        p = mover().plan_retiro(textos, "worktree", tabla=TABLA,
                                launchers=(), entradas=ENTRADAS)
        self.assertEqual([e.despues for e in reglas(p, "X1")], ["worktree.state"])
        self.assertIn("from worktree.state import x", p.textos["scripts/cliente.py"])
        self.assertEqual(len(p.textos["scripts/cliente.py"].splitlines()), 1)
        self.assertEqual(pendientes(p, "X1"), [])

    def test_from_dw_nucleo_ajeno_al_paquete_no_se_toca(self):
        textos = {**arbol(), "scripts/cliente.py": "from dw.nucleo import x\n"}
        p = mover().plan_retiro(textos, "board", tabla=TABLA,
                                launchers=(), entradas=ENTRADAS)
        self.assertEqual(reglas(p, "X1"), [])
        self.assertEqual(p.textos["scripts/cliente.py"], "from dw.nucleo import x\n")
        self.assertEqual(pendientes(p, "X1"), [])


class EntradasFijas(unittest.TestCase):
    """X4: la ruta de `LAUNCHERS ∪ ENTRADAS` queda, la de un puente se reescribe."""

    def test_x4_no_reescribe_la_ruta_de_una_entrada_fija(self):
        m = mover()
        tabla = {**TABLA, "relay": ("cli", "relay"), "wake": ("cli", "wake")}
        textos = {**arbol(),
                  "scripts/cli/relay.py": PUENTE,
                  "scripts/cli/relay.py": "X = 1\n",
                  "scripts/cli/wake.py": PUENTE,
                  "scripts/cli/wake.py": "X = 1\n",
                  "scripts/core/consumer.py":
                      'R = _paths.ruta_vieja("relay")\n'
                      'W = _paths.ruta_vieja("wake")\n'}
        p = m.plan_retiro(textos, None, tabla=tabla,
                          launchers=("relay",), entradas=("focus",))
        self.assertEqual([e.despues for e in reglas(p, "X4")],
                         ['_paths.ruta_nueva("wake")'])
        self.assertIn('_paths.ruta_vieja("relay")', p.textos["scripts/core/consumer.py"])
        self.assertIn('_paths.ruta_nueva("wake")', p.textos["scripts/core/consumer.py"])


class M92265(unittest.TestCase):
    """M-92265: un atributo no es un módulo; un archivo vivo no es un puente."""

    def test_x2_no_reescribe_el_caso_real_de_gestion_gate(self):
        # `patch("gestion.gate")` parchea el ATRIBUTO `gate` de la entrada fija
        # `gestion`, que sobrevive. No es un import ni un módulo retirado.
        tabla = {**TABLA, "gestion": ("core", "config")}
        textos = {**arbol(),
                  "scripts/core/config.py": PUENTE,
                  "scripts/core/config.py": "def gate(): return 'real'\n",
                  "scripts/tests/test_atributo.py":
                      'with patch("gestion.gate", return_value="x"): pass\n'}
        p = plan(textos, tabla=tabla, entradas=("focus", "gestion"))
        self.assertEqual(reglas(p, "X2"), [])
        self.assertIn('patch("gestion.gate"', p.textos["scripts/tests/test_atributo.py"])

    def test_x2_no_reescribe_el_atributo_de_patch_object(self):
        textos = {**arbol(), "scripts/tests/test_atributo.py":
                  'with patch.object(modulo, "gate_cola", return_value=1): pass\n'
                  'with mock.patch("gate_cola.X") as m: pass\n'}
        p = plan(textos)
        resultado = p.textos["scripts/tests/test_atributo.py"]
        self.assertIn('patch.object(modulo, "gate_cola"', resultado)
        self.assertEqual([e.despues for e in reglas(p, "X2")], ['"gate.queue.X"'])

    def test_x8_no_toca_una_ruta_relativa_de_adapter_que_sigue_existiendo(self):
        # `lanzar.py` es un puente borrado en `scripts/`, pero el mismo nombre
        # en `adapters/opencode/` sigue vivo: X8 no debe reescribir la cadena.
        # Las rutas se arman para que el codemod no reescriba la propia fixture.
        tabla = {**TABLA, "lanzar": ("launcher", "launch")}
        textos = {**arbol(),
                  "scripts/" + "lanzar" + ".py": PUENTE,
                  "scripts/launcher/" + "launch" + ".py": "X = 1\n",
                  "adapters/opencode/" + "lanzar" + ".py": "ADAPTER = 1\n",
                  "scripts/cliente.py": 'R = RAIZ / "lanzar.py"\n'}
        p = plan(textos, tabla=tabla)
        self.assertIn('"lanzar.py"', p.textos["scripts/cliente.py"])


class Invariantes(unittest.TestCase):
    def test_idempotente_el_plan_sobre_el_resultado_no_tiene_nada(self):
        primero = plan({**arbol(), "scripts/cliente.py": "import gate_cola\n"})
        self.assertEqual(primero.codigo, 0)
        segundo = plan(primero.textos)
        self.assertEqual(segundo.ediciones, [])
        self.assertEqual(segundo.borrados, [])
        self.assertEqual(segundo.pendientes, [])
        self.assertEqual(segundo.codigo, 0)

    def test_pendiente_no_escribe_ni_borra(self):
        m = mover()
        p = plan({**arbol(), "scripts/cliente.py": "import dw.nucleo\n"})
        self.assertEqual(p.codigo, 2)
        with tempfile.TemporaryDirectory() as temporal:
            raiz = Path(temporal)
            (raiz / "scripts").mkdir()
            (raiz / "scripts" / "gate_cola.py").write_text(PUENTE, encoding="utf-8")
            borrados = []
            aplicado = m.aplicar(p, raiz,
                                 git_mv=lambda v, n: self.fail("mv con pendiente"),
                                 git_rm=borrados.append)
            self.assertFalse(aplicado)
            self.assertEqual(borrados, [])
            self.assertEqual((raiz / "scripts/gate/queue.py").read_text(encoding="utf-8"),
                             PUENTE)


class AjusteRelay(unittest.TestCase):
    """El despacho sobrevive al puente retirado (criterio 5)."""

    def test_despacha_un_nombre_cuyo_puente_ya_no_esta(self):
        import contextlib
        import io
        import sys
        from unittest import mock

        with tempfile.TemporaryDirectory() as temporal:
            base = Path(temporal)
            (base / "gate").mkdir()
            (base / "gate" / "__init__.py").write_text("", encoding="utf-8")
            (base / "gate" / "queue.py").write_text(
                "def main(argv=None):\n    return 7 if argv == ['--flag'] else 1\n",
                encoding="utf-8")
            # No hay `scripts/gate_cola.py`: el puente ya se retiró.
            recibido = {}
            with mock.patch.object(relay, "ruta", return_value=base / "cli/relay.py"), \
                    mock.patch.object(relay.skill_al_dia, "verificar", return_value=None), \
                    mock.patch.object(relay, "exigir_registro", return_value=None), \
                    mock.patch.dict(sys.modules), contextlib.redirect_stderr(io.StringIO()):
                for modulo in ("gate", "gate.queue", "gate_cola"):
                    sys.modules.pop(modulo, None)
                paquete = ModuleType("gate")
                paquete.__path__ = []
                cola = ModuleType("gate.queue")
                cola.main = lambda argv=None: 7 if argv == ["--flag"] else 1
                sys.modules["gate"] = paquete
                sys.modules["gate.queue"] = cola
                try:
                    recibido["codigo"] = relay.main(["gate_cola", "--flag"])
                except SystemExit as salida:
                    self.fail(f"el puente retirado debe despachar por destino_de, no caer a argparse (exit {salida.code})")
            self.assertEqual(recibido["codigo"], 7)


if __name__ == "__main__":
    unittest.main()
