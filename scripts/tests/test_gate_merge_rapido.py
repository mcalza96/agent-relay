"""GATE-MERGE-RAPIDO: candados del reparto (afinidad, clase y línea por worker).

Tests puros y con dobles: ninguno lanza un intérprete ni declara @integracion,
así que no necesitan @lento. El reparto real se mide en el log del gate.
"""
import io
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock


def _nucleo():
    """Import del núcleo sin tocar `sys.path` a nivel de módulo."""
    import sys
    raiz = Path(__file__).resolve().parents[2]
    for ruta in (str(raiz / "adapters" / "gate"), str(raiz)):
        if ruta not in sys.path:
            sys.path.insert(0, ruta)
    import python_parallel
    return python_parallel


def _arbol(base, *modulos):
    tests = Path(base) / "tests"
    tests.mkdir()
    cuerpo = ("import unittest\n"
              "class Caso(unittest.TestCase):\n"
              "    def test_pasa(self):\n        self.assertTrue(True)\n")
    for nombre in modulos:
        (tests / f"{nombre}.py").write_text(cuerpo, encoding="utf-8")
    return tests


class _ProcesoFalso:
    def poll(self):
        return 0

    def wait(self, timeout=None):
        return 0

    def kill(self):
        pass


class _WorkerLinea:
    """Escribe en el log del worker la línea que el padre debe reenviar."""

    def __call__(self, argv, **kwargs):
        # Dos layouts: con índice final (fix) o sin él (base f26a13fa). El junit
        # es el arg que termina en .xml; el índice, el último arg totalmente
        # numérico (0 si no hay). Así la base da rojo por aserción, no ValueError.
        argumentos = [str(a) for a in argv]
        junit = next(a for a in reversed(argumentos) if a.endswith(".xml"))
        numericos = [a for a in argumentos if a.isdigit()]
        indice = int(numericos[-1]) if numericos else 0
        kwargs["stdout"].write(
            f"[paralelo] worker {indice}: 1.250 s, suma de duraciones 0.500 s, 2 trabajos\n"
            .encode())
        Path(junit).write_text(
            '<testsuite tests="1" failures="0" errors="0" skipped="0">'
            '<testcase name="test_pasa" classname="m.Caso" time="0.500"/>'
            '</testsuite>', encoding="utf-8")
        return _ProcesoFalso()


class AfinidadTest(unittest.TestCase):
    def test_misma_etiqueta_queda_en_un_solo_trabajo_que_abre_la_cola(self):
        nucleo = _nucleo()
        unidades = [
            ({"modulo": "m_a", "afinidad": "arbol"}, 5.0),
            ({"modulo": "m_b", "afinidad": "otra"}, 6.0),
            ({"modulo": "m_c", "afinidad": "arbol"}, 4.0),
            ({"modulo": "m_d"}, 1.0),
        ]
        arbol = next(t for t, _ in nucleo._juntar_afinidad(unidades) if "trabajos" in t
                     and t["afinidad"] == "arbol")  # m_a (5 s) y m_c (4 s) en un trabajo
        self.assertEqual(sorted(p["modulo"] for p in arbol["trabajos"]), ["m_a", "m_c"])

    def test_los_consumidores_del_arbol_declaran_la_etiqueta(self):
        import importlib
        nombres = ("integration.gate.test_frontera", "unit.gate.test_frontera_cero_capa",
                   "unit.gate.test_frontera_cero_cierre",
                   "unit.observe.test_frontera_cero_rol", "test_main_una_fuente", "test_reglas_tests",
                   "tests.integration.cli.test_relay_entrada_unica", "test_cola_minima", "test_gate_worker_log")
        for nombre in nombres:
            with self.subTest(modulo=nombre):
                modulo = importlib.import_module(nombre)
                self.assertEqual(getattr(modulo, "AFINIDAD", None), "arbol")


class DivisionPorClaseTest(unittest.TestCase):
    def test_modulo_de_seis_se_parte_y_el_de_tres_queda_entero(self):
        nucleo = _nucleo()
        # Total 29 s / 4 workers = 7,25 s: el bloque de 6 s no supera peso_total/n.
        por_modulo = {
            "mA": {"A": [], "B": [], "C": []},
            "mB": {"D": []},
            "mE": {"E": []}, "mF": {"F": []}, "mG": {"G": []}, "mH": {"H": []},
        }
        medianas = {}
        for modulo, clases in (("mA", "ABC"), ("mB", "D"),
                               ("mE", "E"), ("mF", "F"), ("mG", "G"), ("mH", "H")):
            cantidad = 6 if modulo == "mA" else (3 if modulo == "mB" else 5)
            for i in range(cantidad):
                medianas[f"{modulo}.{clases[i % len(clases)]}::t{i}"] = 1000.0
        planes = [plan for plan, _ in nucleo._planes(por_modulo, medianas, 4)]
        self.assertEqual([p["clases"] for p in planes if p["modulo"] == "mA"],
                         [["A"], ["B"], ["C"]])
        self.assertEqual([p["clases"] for p in planes if p["modulo"] == "mB"], [None])


class ColaComunTest(unittest.TestCase):
    def test_cada_trabajo_se_toma_una_sola_vez_pesado_primero(self):
        with tempfile.TemporaryDirectory(prefix="cola-toma-") as temporal:
            for i in range(3):
                Path(temporal, f"trabajo-{i:04d}.json").write_text(str(i), encoding="utf-8")
            tomas = [_nucleo()._reclamar(temporal, w % 2) for w in range(4)]
            self.assertEqual(tomas, [0, 1, 2, None])


class LineaPorWorkerTest(unittest.TestCase):
    def _correr(self, nucleo, cantidad):
        import uuid
        with tempfile.TemporaryDirectory(prefix="gate-rapido-") as temporal:
            base = Path(temporal)
            sufijo = uuid.uuid4().hex[:6]
            tests = _arbol(base, *[f"test_mod_{sufijo}_{i}" for i in range(cantidad)])
            junit = base / "junit.xml"
            salida = io.StringIO()
            with mock.patch.object(nucleo.subprocess, "Popen", _WorkerLinea()), \
                 redirect_stdout(salida):
                codigo = nucleo.correr(["discover", "-s", str(tests)], str(junit), cantidad)
            self.assertEqual(codigo, 0, salida.getvalue())
            return salida.getvalue()

    def test_un_worker_una_linea_con_wall_suma_y_trabajos(self):
        nucleo = _nucleo()
        texto = self._correr(nucleo, 2)
        lineas = [l for l in texto.splitlines() if l.startswith("[paralelo] worker ")]
        self.assertEqual(len(lineas), 2)
        for i, linea in enumerate(lineas):
            self.assertRegex(
                linea,
                rf"^\[paralelo\] worker {i}: [0-9.]+ s, suma de duraciones [0-9.]+ s, "
                rf"[0-9]+ trabajos$")

    def test_el_padre_imprime_el_junit_unido(self):
        texto = self._correr(_nucleo(), 2)
        self.assertIn("[paralelo] junit unido:", texto)


if __name__ == "__main__":
    unittest.main()
