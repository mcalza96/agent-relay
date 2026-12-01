"""Planificador del codemod MOVER: una regla M por caso, una D por caso.

Sin git, sin reloj y sin tocar el árbol real: todo entra como `{ruta: texto}`.
La carga del mover se hace POR RUTA dentro de una función, como `_opencode()`
en `test_barrido_nucleo`: la cabecera no modifica `sys.path` ni `sys.modules`.
"""
import ast
import importlib.util
import tempfile
import unittest
from pathlib import Path

from core.bridge import es_puente


def mover():
    """Carga el mover real por ruta, dentro de una función (cabecera limpia)."""
    ruta = Path(__file__).resolve().parents[3] / "dist" / "mover.py"
    spec = importlib.util.spec_from_file_location("mover_bajo_prueba", ruta)
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


TABLA = {"gate_cola": ("gate", "queue"), "dw.gate": ("gate", "runner")}
VIEJA = "scripts/gate/queue.py"
NUEVA = "scripts/gate/queue.py"
DVIEJA = "scripts/gate/runner.py"
DNUEVA = "scripts/gate/runner.py"


def plan(textos, decisiones=None, tabla=None, paquete="gate"):
    return mover().planificar(textos, paquete, decisiones=decisiones,
                              tabla=tabla or TABLA, launchers=())


def reglas(resultado, regla):
    return [e for e in resultado.ediciones if e.regla == regla]


def pendientes(resultado, regla):
    return [p for p in resultado.pendientes if p.regla == regla]


class ReglasM(unittest.TestCase):
    """Cada regla con su caso positivo y un vecino que NO se toca."""

    def test_m1_mueve_y_deja_puente(self):
        p = plan({VIEJA: "X = 1\n"})
        self.assertEqual(p.mv, [(VIEJA, NUEVA)])
        self.assertEqual(p.textos[VIEJA], "from core.bridge import alias; alias(__name__)\n")
        self.assertTrue(es_puente(p.textos[VIEJA]))
        self.assertEqual(p.textos[NUEVA], "X = 1\n")

    def test_m1_conserva_shebang_y_no_crea_init(self):
        p = plan({VIEJA: "#!/usr/bin/env python3\nX = 1\n"})
        self.assertTrue(p.textos[VIEJA].startswith("#!/usr/bin/env python3\n"))
        self.assertNotIn("scripts/gate/__init__.py", p.textos)

    def test_m2_dirname_y_vecino(self):
        p = plan({VIEJA: "A = os.path.dirname(os.path.abspath(__file__))\n"
                         "B = Path(__file__).resolve().parent\n"
                         "C = os.path.dirname('/otro/x.py')\n"})
        self.assertEqual([e.despues for e in reglas(p, "M2")],
                         ["str(_paths.SCRIPTS)", "_paths.SCRIPTS"])
        self.assertIn("C = os.path.dirname('/otro/x.py')", p.textos[NUEVA])

    def test_m2_dirname_de_parametro_no_se_toca(self):
        p = plan({VIEJA: "A = os.path.dirname(os.path.abspath(scripts))\n"})
        self.assertEqual(reglas(p, "M2"), [])
        self.assertIn("os.path.abspath(scripts)", p.textos[NUEVA])

    def test_m2_juguete_root_parametro_no_reescribe(self):
        # Criterio 1 (G-2006): `root` es parámetro, no __file__; M2 no toca nada.
        texto = ("def f(root):\n"
                 "    base = os.path.dirname(os.path.abspath(root))\n"
                 "    return base\n")
        p = plan({VIEJA: texto})
        self.assertEqual(reglas(p, "M2"), [])
        self.assertIn("os.path.dirname(os.path.abspath(root))", p.textos[NUEVA])

    def test_m2_dw_ancla_la_carpeta_vieja(self):
        p = plan({DVIEJA: "A = os.path.dirname(__file__)\n"})
        self.assertEqual([e.despues for e in reglas(p, "M2")],
                         ['str(_paths.SCRIPTS / "dw")'])

    def test_m3_ancestro_scripts_y_repo(self):
        p = plan({DVIEJA: "A = Path(__file__).resolve().parents[1]\n"
                          "B = Path(__file__).resolve().parents[2]\n"})
        self.assertEqual(sorted(e.despues for e in reglas(p, "M3")),
                         ["_paths.REPO", "_paths.SCRIPTS"])

    def test_m3_ancestro_otro_falla(self):
        p = plan({DVIEJA: "A = Path(__file__).resolve().parents[0]\n"})
        self.assertEqual([e.despues for e in reglas(p, "M3")], [])
        self.assertEqual(len(pendientes(p, "M3")), 1)

    def test_m4_archivo_propio_y_vecino(self):
        p = plan({VIEJA: "A = __file__\nB = Path(__file__)\nC = Path(__file__).name\n"
                         "D = otro.__file__\n"})
        cambiadas = [e.despues for e in reglas(p, "M4")]
        self.assertIn('str(_paths.ruta_vieja("gate_cola"))', cambiadas)
        self.assertIn('_paths.ruta_vieja("gate_cola")', cambiadas)
        self.assertIn('_paths.ruta_vieja("gate_cola").name', cambiadas)
        self.assertIn("D = otro.__file__", p.textos[NUEVA])

    def test_m5_agrega_alias_a_import_existente_sin_linea_nueva(self):
        p = plan({VIEJA: "from core import layout\nA = __file__\n"})
        self.assertEqual(len(reglas(p, "M5")), 1)
        self.assertEqual(reglas(p, "M5")[0].despues, ", paths as _paths")
        self.assertIn("from core import layout, paths as _paths", p.textos[NUEVA])
        self.assertEqual(len(p.textos[NUEVA].splitlines()), 2)

    def test_m5_reutiliza_import_llano_sin_linea_nueva(self):
        p = plan({VIEJA: "import sys\nA = os.path.abspath(__file__)\n"})
        self.assertEqual(reglas(p, "M5")[0].despues, ", core.paths as _paths")
        self.assertIn("import sys, core.paths as _paths", p.textos[NUEVA])
        self.assertEqual(len(p.textos[NUEVA].splitlines()), 2)
        q = plan({VIEJA: "_paths = 3\nA = __file__\n"})
        self.assertEqual(len(pendientes(q, "M5")), 1)

    def test_m6_relative_level_1_y_vecino_level_2(self):
        p = plan({DVIEJA: "from . import gate\nfrom .rojo import x\n"
                          "from .. import otro\n"})
        cambiadas = [e.despues for e in reglas(p, "M6")]
        self.assertIn("from dw import gate", cambiadas)
        self.assertIn("from dw.rojo import x", cambiadas)
        self.assertEqual(len(pendientes(p, "M6")), 1)
        q = plan({VIEJA: "from . import gate\n"})
        self.assertEqual(reglas(q, "M6"), [])

    def test_m7_file_de_otro_modulo_del_manifiesto(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/produccion.py": "import gate_cola\nR = gate_cola.__file__\n"
                                           "O = otro.__file__\n"})
        self.assertEqual(reglas(p, "M7"), [])
        self.assertIn("import gate_cola\nR = gate_cola.__file__",
                      p.textos["scripts/produccion.py"])
        self.assertIn("O = otro.__file__", p.textos["scripts/produccion.py"])
        self.assertNotIn("paths as _paths", p.textos["scripts/produccion.py"])

    def test_m8_ruta_con_carpeta_en_test_y_vecino_contenido(self):
        p = plan({VIEJA: "X = 1\n", DVIEJA: "X = 1\n",
                  "scripts/tests/test_x.py": 'A = "scripts/gate_cola.py"\n'
                                             'B = "dw/gate.py"\n'
                                             'C = "abrir scripts/gate_cola.py"\n'})
        self.assertEqual(sorted(e.despues for e in reglas(p, "M8")),
                         ['"gate/runner.py"', '"scripts/gate/queue.py"'])
        self.assertEqual(len(pendientes(p, "D2")), 1)

    def test_m9_join_y_backslash_y_vecino_en_tupla(self):
        p = plan({VIEJA: "X = 1\n", DVIEJA: "X = 1\n",
                  "scripts/tests/test_x.py":
                      'import os\nA = os.path.join(HERE, "gate_cola.py")\n'
                      'B = raiz / "dw/gate.py"\nC = ("gate_cola.py",)\n'})
        # "dw/gate.py" es M8, no M9; el nombre pelado en join sí lo es.
        self.assertEqual([e.despues for e in reglas(p, "M9")], ['"gate/queue.py"'])
        self.assertEqual([e.despues for e in reglas(p, "M8")], ['"gate/runner.py"'])
        self.assertEqual(len(pendientes(p, "D1")), 1)

    def test_m10_frontera_reescribe_ruta_y_tope(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/frontera.txt": "R5 scripts/gate_cola.py:500  # TICKET\n"})
        self.assertEqual([e.despues for e in reglas(p, "M10")],
                         ["scripts/gate/queue.py:500"])
        self.assertIn("R5 scripts/gate/queue.py:500  # TICKET",
                      p.textos["scripts/frontera.txt"])

    def test_m10_no_sube_tope(self):
        p = plan({VIEJA: "X = 1\n" * 30,
                  "scripts/frontera.txt": "R5 scripts/gate_cola.py:5  # TICKET\n"})
        self.assertEqual(reglas(p, "M10"), [])
        self.assertEqual(len(pendientes(p, "M10")), 1)

    def test_m11_capas_solo_verifica(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/capas.txt": "gate_cola -> core\n"})
        self.assertEqual(len(pendientes(p, "M11")), 1)
        self.assertEqual(reglas(p, "M11"), [])
        self.assertEqual(p.textos["scripts/capas.txt"], "gate_cola -> core\n")

    def test_m11_no_confunde_paquete_nuevo_con_nombre_viejo(self):
        p = plan({DVIEJA: "X = 1\n",
                  "scripts/capas.txt": "core/receipt_contract -> gate/runner\n"})
        self.assertEqual(pendientes(p, "M11"), [])

    def test_m11_stem_igual_en_viejo_y_nuevo_no_cuenta(self):
        tabla = {"pr_watch": ("worktree", "pr_watch")}
        p = plan({"scripts/worktree/pr_watch.py": "X = 1\n",
                  "scripts/capas.txt": "board/launchable -> worktree/pr_watch\n"},
                 tabla=tabla, paquete="worktree")
        self.assertEqual(pendientes(p, "M11"), [])


class Detecciones(unittest.TestCase):
    """Cada D falla en duro salvo decisión en el manifiesto."""

    def test_d1_nombre_pelado_fuera_de_m9(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py": 'for n in ("gate_cola.py",): pass\n'})
        self.assertEqual(len(pendientes(p, "D1")), 1)
        self.assertEqual(p.codigo, 2)

    def test_d2_plantilla_que_contiene_ruta(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py": 'codigo = "abrir scripts/gate_cola.py"\n'})
        self.assertEqual(len(pendientes(p, "D2")), 1)

    def test_d3_literal_de_produccion(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/gate/boundary.py": 'RUTAS = {"scripts/gate_cola.py"}\n'})
        self.assertEqual(len(pendientes(p, "D3")), 1)

    def test_d4_guarda_sin_main_y_vecino_con_main(self):
        sin = plan({VIEJA: 'if __name__ == "__main__":\n    trabajo()\n'})
        self.assertEqual(len(pendientes(sin, "D4")), 1)
        con = plan({VIEJA: 'def main(argv):\n    return 0\n'
                           'if __name__ == "__main__":\n    main(argv)\n'})
        self.assertEqual(pendientes(con, "D4"), [])

    def test_d4_cualquier_main_en_dw_falla(self):
        p = plan({DVIEJA: 'def main(argv):\n    return 0\n'
                          'if __name__ == "__main__":\n    main(argv)\n'})
        self.assertEqual(len(pendientes(p, "D4")), 1)

    def test_d5_sys_modules_y_name_y_assert(self):
        p = plan({VIEJA: "import sys\nX = 1\nif sys.modules: pass\n"
                         "Y = gate_cola.__name__\n"})
        self.assertEqual(len(pendientes(p, "D5")), 2)
        q = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py": 'assert "gate_cola" == nombre\n'
                                             'mock.patch("gate_cola.X")\n'})
        self.assertEqual(len(pendientes(q, "D5")), 1)

    def test_d5_file_como_dato_solo_sobre_modulo_del_manifiesto(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py":
                      'mock.patch.object(gate_cola, "__file__", RUTA)\n'
                      'mock.patch.object(otro, "__file__", RUTA)\n'})
        self.assertEqual(len(pendientes(p, "D5")), 1)

    def test_d5_llamada_con_funcion_compuesta_no_explota(self):
        # Regresión: `_dotted` de una función lambda/expresión es None.
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py": 'R = (lambda v: v)("gate_cola")\n'})
        self.assertEqual(p.codigo, 0)

    def test_d6_ciclo_por_modulo_del_manifiesto(self):
        p = plan({VIEJA: "import dw.gate\nX = 1\n", DVIEJA: "import gate_cola\nX = 1\n"})
        self.assertEqual(len(pendientes(p, "D6")), 2)

    def test_d7_file_fuera_de_m2_m4(self):
        p = plan({VIEJA: 'R = __file__ + ".py"\n'})
        self.assertEqual(len(pendientes(p, "D7")), 1)

    def test_aviso_de_ruta_armada_no_falla(self):
        p = plan({VIEJA: 'R = f"{base}/gate_cola.py"\n'})
        self.assertTrue(p.avisos)
        self.assertEqual(p.codigo, 0)


class CausasVerificadas(unittest.TestCase):
    """Una causa por test; cada uno falla con el mover anterior y pasa con este."""

    def test_causa_1_file_importado_no_se_reescribe(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py":
                      "import gate_cola\nR = gate_cola.__file__\nO = otro.__file__\n"})
        self.assertEqual(reglas(p, "M7"), [])
        self.assertIn("R = gate_cola.__file__", p.textos["scripts/tests/test_x.py"])
        self.assertNotIn("paths as _paths", p.textos["scripts/tests/test_x.py"])

    def test_causa_2_nombre_pelado_con_base_dw_queda_d1(self):
        p = plan({DVIEJA: "X = 1\n",
                  "scripts/tests/test_x.py":
                      'S = os.path.join(HERE, "gate.py")\n'
                      'T = HERE / "gate.py"\n'})
        self.assertEqual(reglas(p, "M9"), [])
        self.assertEqual(len(pendientes(p, "D1")), 2)
        self.assertIn('os.path.join(HERE, "gate.py")', p.textos["scripts/tests/test_x.py"])
        self.assertIn('T = HERE / "gate.py"', p.textos["scripts/tests/test_x.py"])

    def test_causa_2_base_mas_nombre_exacto_reescribe_la_cadena(self):
        p = plan({DVIEJA: "X = 1\n",
                  "scripts/tests/test_x.py": 'R = RAIZ / "dw" / "gate.py"\n'})
        self.assertEqual([e.despues for e in reglas(p, "M9")], ['"gate/runner.py"'])
        self.assertIn('R = RAIZ / "gate/runner.py"', p.textos["scripts/tests/test_x.py"])

    def test_causa_3_escritura_en_fixture_queda_d2(self):
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_x.py":
                      'modulo = raiz / "scripts" / "gate_cola.py"\n'
                      'modulo.write_text("X = 1\\n", encoding="utf-8")\n'})
        self.assertEqual(reglas(p, "M9"), [])
        self.assertEqual(len(pendientes(p, "D2")), 1)
        self.assertIn('"gate_cola.py"', p.textos["scripts/tests/test_x.py"])

    def test_causa_4_m5_reutiliza_linea_existente_sin_sintaxis_rota(self):
        p = plan({VIEJA: "from core import (\n    X,\n)\nA = __file__\n"})
        texto = p.textos[NUEVA]
        self.assertEqual([e.despues for e in reglas(p, "M5")], ["paths as _paths"])
        self.assertEqual(len(texto.splitlines()), 4)
        ast.parse(texto)  # antes: "X,\n, paths as _paths" no parseaba

    def test_causa_5_regla_declarable_como_ruta(self):
        m = mover()
        tabla = dict(TABLA, frontera=("gate", "boundary"))
        dec = m.Decisiones({"paquete": "gate", "ticket": "T", "literal": [
            {"archivo": "scripts/worktree/pr_boundary.py", "literal": "scripts/gate/boundary.py",
             "forma": "ruta"},
            {"archivo": "scripts/tests/test_frontera_en_entregar.py",
             "literal": ":scripts/frontera.py", "forma": "ruta"},
            {"archivo": "scripts/tests/test_frontera_mismo_arbol.py",
             "literal": "borró scripts/frontera.py", "forma": "ruta"},
        ]})
        textos = {VIEJA: "X = 1\n", DVIEJA: "X = 1\n", "scripts/gate/boundary.py": "X = 1\n",
                  "scripts/worktree/pr_boundary.py": '_REGLA = "scripts/frontera.py"\n',
                  "scripts/tests/test_frontera_en_entregar.py":
                      'doble[":scripts/frontera.py"]\n',
                  "scripts/tests/test_frontera_mismo_arbol.py":
                      'assert "borró scripts/frontera.py" in msj\n'}
        try:
            p = plan(textos, decisiones=dec, tabla=tabla)
        except (AttributeError, KeyError, ModuleNotFoundError, TypeError) as exc:
            self.fail(f"base sin forma 'ruta' en decisiones: "
                      f"{type(exc).__name__}: {exc}")
        self.assertEqual(sorted(e.despues for e in reglas(p, "D1")),
                         ['":scripts/gate/boundary.py"',
                          '"borró scripts/gate/boundary.py"',
                          '"scripts/gate/boundary.py"'])
        self.assertEqual(p.codigo, 0)


class Invariantes(unittest.TestCase):
    def test_idempotencia(self):
        primero = plan({VIEJA: "X = 1\n"})
        self.assertEqual(primero.codigo, 0)
        segundo = plan(primero.textos)
        self.assertEqual(segundo.mv, [])
        self.assertEqual(segundo.ediciones, [])
        self.assertEqual(segundo.pendientes, [])
        self.assertEqual(segundo.codigo, 0)

    def test_atomicidad_con_pendiente_no_escribe(self):
        m = mover()
        resultado = plan({VIEJA: "X = 1\n",
                          "scripts/tests/test_x.py": 'A = ("gate_cola.py",)\n'})
        self.assertEqual(resultado.codigo, 2)
        with tempfile.TemporaryDirectory() as temporal:
            raiz = Path(temporal)
            (raiz / "scripts").mkdir()
            (raiz / VIEJA).write_text("X = 1\n", encoding="utf-8")
            escritos = []
            aplicado = m.aplicar(resultado, raiz,
                                 git_mv=lambda v, n: escritos.append((v, n)))
            self.assertFalse(aplicado)
            self.assertEqual(escritos, [])
            self.assertEqual((raiz / VIEJA).read_text(encoding="utf-8"), "X = 1\n")

    def test_decision_muerta_con_pares_por_mover_da_3(self):
        m = mover()
        dec = m.Decisiones({"paquete": "gate", "ticket": "T",
                            "literal": [{"archivo": "scripts/tests/test_x.py",
                                         "literal": "no_existe.py", "forma": "ruta"}]})
        p = plan({VIEJA: "X = 1\n"}, decisiones=dec)
        self.assertEqual(p.codigo, 3)
        self.assertTrue(any("DECISION-MUERTA" in a.regla for a in p.avisos))

    def test_decision_literal_forma_nombre_y_revisado(self):
        m = mover()
        dec = m.Decisiones({
            "paquete": "gate", "ticket": "T",
            "literal": [{"archivo": "scripts/tests/test_estado.py",
                         "literal": "gate/queue.py", "forma": "nombre",
                         "contexto": "consumidores"}],
            "revisado": [{"archivo": "scripts/gate/runner.py", "regla": "D5",
                          "contexto": "sys.modules", "motivo": "alias intencional"}],
        })
        p = plan({VIEJA: "X = 1\n",
                  "scripts/tests/test_estado.py":
                      'consumidores = {("gate_cola.py", "x")}\n',
                  DVIEJA: "import sys\nif sys.modules: pass\n"},
                 decisiones=dec)
        self.assertEqual([e.despues for e in reglas(p, "D1")], ['"queue.py"'])
        self.assertEqual(pendientes(p, "D5"), [])
        self.assertEqual(p.codigo, 0)  # la decisión revisada cubre el sys.modules

    def test_caso_real_roles_sin_main(self):
        tabla = {"roles": ("core", "roles")}
        p = plan({"scripts/core/roles.py": 'if __name__ == "__main__":\n    trabajo()\n'},
                 tabla=tabla, paquete="core")
        self.assertEqual(len(pendientes(p, "D4")), 1)

    def test_caso_real_estado_pedido_dos_formas(self):
        tabla = {"wake_nucleo": ("wakeup", "wake_loop")}
        m = mover()
        dec = m.Decisiones({"paquete": "wakeup", "ticket": "T",
                            "literal": [{"archivo": "scripts/tests/test_estado_pedido.py",
                                         "literal": "wakeup/wake_loop.py", "forma": "nombre",
                                         "contexto": "consumidores"}]})
        p = plan({"scripts/wakeup/wake_loop.py": "X = 1\n",
                  "scripts/tests/test_estado_pedido.py":
                      'archivos = [raiz / "wake_nucleo.py"]\n'
                      'consumidores = {("wake_nucleo.py", "vivos_en")}\n'},
                 decisiones=dec, tabla=tabla, paquete="wakeup")
        self.assertEqual([e.despues for e in reglas(p, "M9")],
                         ['"wakeup/wake_loop.py"'])
        self.assertEqual([e.despues for e in reglas(p, "D1")], ['"wake_loop.py"'])
        self.assertEqual(pendientes(p, "D1"), [])


if __name__ == "__main__":
    unittest.main()
