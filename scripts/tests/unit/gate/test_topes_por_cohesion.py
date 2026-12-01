"""TOPES-POR-COHESION · fases 1-3 con dobles, sin git, red ni suite.

Cada criterio es un test que sigue fallando en la base: allí las funciones
ausentes (`lineas_codigo`, `rechazo_regla`, `crece(clases=...)`,
`conciliar(cerrados=...)`) se capturan y se comprueba el resultado esperado,
no una excepción ni un error de import. Los árboles son tempdirs.
"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]
ROOT = SCRIPTS.parent

import gate.boundary as frontera  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402

CONFIG = '[lineas]\ncomentario = { ".py" = "#", ".js" = "//" }\n'


def _de(modulo, nombre, *args, **kwargs):
    """Resultado de una función que en la base no existe o no acepta el kwarg.

    Devuelve None en ese caso para que la aserción diga QUÉ se esperaba, en vez
    de romper con AttributeError/TypeError (regla del rojo por aserción).
    """
    fn = getattr(modulo, nombre, None)
    if fn is None:
        return None
    try:
        return fn(*args, **kwargs)
    except TypeError:
        return None


class TopesPorCohesionTest(unittest.TestCase):
    def _arbol(self, codigo: str, deuda: str = "", config: str = CONFIG):
        temp = tempfile.TemporaryDirectory()
        raiz = Path(temp.name)
        (raiz / "scripts").mkdir()
        (raiz / ".agent-relay").mkdir()
        (raiz / "scripts" / "a.py").write_text(codigo, encoding="utf-8")
        (raiz / "scripts" / "frontera.txt").write_text(deuda, encoding="utf-8")
        (raiz / ".agent-relay" / "proyecto.toml").write_text(config, encoding="utf-8")
        return temp, raiz

    # --- fase 2: contar código, no saltos ---

    def test_comprimir_comentarios_no_cambia_el_conteo(self):
        temp, raiz = self._arbol("# a\n# b\n# c\n# d\nx = 1\n",
                                 "R5 scripts/a.py:1  # REFACTOR\n")
        with temp:
            v = frontera.violaciones(raiz)
            detalles = sorted(d for r, p, d in v if r == "R5" and p == "scripts/a.py")
            self.assertEqual(detalles, ["1"])  # 5 saltos, 1 línea de código

    def test_agregar_codigo_si_cambia_el_conteo(self):
        temp, raiz = self._arbol("# a\n# b\nx = 1\n",
                                 "R5 scripts/a.py:1  # REFACTOR\n")
        with temp:
            self.assertEqual(sorted(d for r, p, d in frontera.violaciones(raiz)
                                    if r == "R5"), ["1"])
            (raiz / "scripts" / "a.py").write_text(
                "# a\n# b\nx = 1\ny = 2\n", encoding="utf-8")
            # `violaciones` memoiza nada: se relee el archivo en cada llamada.
            self.assertEqual(sorted(d for r, p, d in frontera.violaciones(raiz)
                                    if r == "R5"), ["2"])

    def test_el_nucleo_no_nombra_el_marcador(self):
        import inspect
        codigo = ""
        for nombre in ("marcadores", "lineas_codigo", "lineas_de"):
            fn = getattr(frontera, nombre, None)
            self.assertIsNotNone(fn, f"falta {nombre} en la regla R5")
            codigo += inspect.getsource(fn)
        self.assertNotIn('"#"', codigo)
        self.assertNotIn('"//"', codigo)

    # --- fase 1: el mensaje sale del registro ---

    def test_doble_que_excede_r5_da_mensaje_con_arreglo(self):
        temp, raiz = self._arbol("x = 1\n" * 11, "R5 scripts/a.py:10  # REFACTOR\n")
        with temp:
            faltan, _ = frontera.conciliar(
                frontera.parse_deuda((raiz / "scripts" / "frontera.txt").read_text()),
                frontera.violaciones(raiz))
            self.assertEqual(len(faltan), 1)
            mensaje = _de(contrato, "rechazo_regla", str(ROOT), "R5", faltan[0][2])
            self.assertIsInstance(mensaje, str)
            self.assertIn("arreglo:", mensaje)
            self.assertIn("separa un componente medido", mensaje)
            self.assertIn("no comprimas comentarios", mensaje)

    # --- fase 3: caducidad y clase del pedido ---

    def test_entrada_con_ticket_cerrado_es_muerta(self):
        deuda = frontera.parse_deuda("R5 scripts/a.py:10  # CERRADO-1\n")
        esperado = ([], [("R5", "scripts/a.py", "10")])
        self.assertEqual(
            _de(frontera, "conciliar", deuda, set(), cerrados=("CERRADO-1",)),
            esperado)

    def test_bug_puede_crecer_bajo_el_tope_absoluto(self):
        base = "R5 scripts/a.py:10  # BUG-1\n"
        head = "R5 scripts/a.py:20  # BUG-1\n"
        self.assertEqual(
            _de(frontera, "crece", base, head, clases={"BUG-1": "bug"}), [])

    def test_mejora_no_puede_crecer(self):
        base = "R5 scripts/a.py:10  # MEJORA-1\n"
        head = "R5 scripts/a.py:20  # MEJORA-1\n"
        self.assertEqual(
            _de(frontera, "crece", base, head, clases={"MEJORA-1": "mejora"}),
            ["tope mayor scripts/a.py 10->20  # MEJORA-1"])

    def test_sin_clase_no_puede_crecer(self):
        base = "R5 scripts/a.py:10  # BUG-1\n"
        head = "R5 scripts/a.py:20  # BUG-1\n"
        self.assertTrue(frontera.crece(base, head),
                        "crece sin clase debe seguir fallando cerrado")

    def test_pasar_el_tope_absoluto_rechaza_aun_siendo_bug(self):
        base = "R5 scripts/a.py:10  # BUG-1\n"
        head = "R5 scripts/a.py:1001  # BUG-1\n"
        cambios = _de(frontera, "crece", base, head, clases={"BUG-1": "bug"})
        self.assertTrue(cambios, "1001 excede el tope absoluto: sin OK del dueño")

    def test_hotspots_informa_tamano_churn_y_componentes(self):
        from unittest import mock
        temp, raiz = self._arbol("def a():\n    return X\n\ndef b():\n    return X\n")
        with temp, mock.patch.object(frontera, "subprocess") as sp:
            sp.run.return_value = mock.Mock(returncode=0, stdout="")
            filas = _de(frontera, "hotspots", raiz)
            self.assertIsInstance(filas, list)
            self.assertEqual(len(filas), 1)
            self.assertEqual(filas[0][0], "scripts/a.py")
            self.assertEqual(filas[0][1], 4)


if __name__ == "__main__":
    unittest.main()
