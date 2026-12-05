"""GATE-MERGE-RAPIDO: candados del reparto (afinidad, clase y línea por worker).

Tests puros y con dobles: ninguno lanza un intérprete ni declara @integracion,
así que no necesitan @lento. El reparto real se mide en el log del gate.
"""
import io
import json
import os
import tempfile
import threading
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


class _ProcesoMuerto:
    def poll(self):
        return 1

    def wait(self, timeout=None):
        return 1

    def kill(self):
        pass


class _WorkerMuerto:
    """Un worker que muere sin junit: el padre debe dar rojo, no verde."""

    def __call__(self, argv, **kwargs):
        return _ProcesoMuerto()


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
        # El worker simulado sí vacía la cola por la toma real: si no, el
        # padre la reporta roja y el test no llega a la línea.
        entrada = next(a for a in reversed(argumentos) if a.endswith(".json"))
        cola = json.loads(Path(entrada).read_text(encoding="utf-8"))["cola"]
        nucleo = _nucleo()
        while True:
            reclamo = nucleo._reclamar(cola, indice)
            if reclamo is None:
                break
            _, ticket = reclamo
            os.rename(ticket, ticket + ".hecho")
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
        ordenados = nucleo._orden_cola(nucleo._juntar_afinidad(unidades))
        ## Los pesos solos pondrían m_a (5 s) antes que m_c (4 s): afinidad los junta.
        juntos = [t for t in ordenados if isinstance(t, dict) and "afinidad" in t]
        self.assertEqual(len(juntos), 2)
        arbol = next(t for t in juntos if t["afinidad"] == "arbol")
        self.assertEqual(sorted(p["modulo"] for p in arbol["trabajos"]), ["m_a", "m_c"])
        ## La unidad junta pesa 9 s: abre la cola pesado-primero; m_d queda suelta.
        self.assertEqual(ordenados[0], arbol)
        self.assertEqual([t["modulo"] for t in ordenados if "afinidad" not in t], ["m_d"])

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
    def _cola(self, base, cantidad):
        for i in range(cantidad):
            (base / f"trabajo-{i:04d}.json").write_text(
                json.dumps({"modulo": f"m_{i}"}), encoding="utf-8")

    def test_la_cola_ordena_pesado_primero_con_el_mismo_peso(self):
        nucleo = _nucleo()
        unidades = [("a", 9.0), ("b", 7.0), ("c", 5.0), ("d", 3.0), ("e", 1.0)]
        self.assertEqual(nucleo._orden_cola(unidades), ["a", "b", "c", "d", "e"])
        self.assertEqual(nucleo._orden_cola(list(reversed(unidades))),
                         ["a", "b", "c", "d", "e"])
        ceros = [("m2", 0.0), ("m0", 0.0), ("m1", 0.0)]
        self.assertEqual(nucleo._orden_cola(ceros), ["m0", "m1", "m2"])

    def test_la_toma_es_atomica_un_trabajo_una_sola_vez(self):
        nucleo = _nucleo()
        with tempfile.TemporaryDirectory(prefix="cola-toma-") as temporal:
            base = Path(temporal)
            self._cola(base, 12)
            tomados, candado = [], threading.Lock()

            def _obrero(indice):
                while True:
                    reclamo = nucleo._reclamar(str(base), indice)
                    if reclamo is None:
                        return
                    trabajo, ticket = reclamo
                    with candado:
                        tomados.append(trabajo["modulo"])
                    os.rename(ticket, ticket + ".hecho")

            hilos = [threading.Thread(target=_obrero, args=(i,)) for i in range(4)]
            for hilo in hilos:
                hilo.start()
            for hilo in hilos:
                hilo.join()
            self.assertEqual(sorted(tomados, key=lambda m: int(m.rsplit("_", 1)[1])),
                             [f"m_{i}" for i in range(12)])
            self.assertEqual(nucleo._revisar_cola(str(base), 12), [])

    def test_tomado_sin_hecho_lo_reporta_rojo(self):
        nucleo = _nucleo()
        with tempfile.TemporaryDirectory(prefix="cola-muerto-") as temporal:
            base = Path(temporal)
            self._cola(base, 3)
            trabajo, ticket = nucleo._reclamar(str(base), 0)
            self.assertIsNotNone(trabajo)
            # El worker muere sin renombrar a .hecho: la cola lo delata.
            problemas = nucleo._revisar_cola(str(base), 3)
            self.assertTrue(any("sin correr" in p for p in problemas), problemas)
            os.rename(ticket, ticket + ".hecho")
            for _ in range(2):
                _, tomado = nucleo._reclamar(str(base), 1)
                os.rename(tomado, tomado + ".hecho")
            self.assertEqual(nucleo._revisar_cola(str(base), 3), [])

    def test_worker_muerto_lo_reporta_rojo(self):
        nucleo = _nucleo()
        import uuid
        with tempfile.TemporaryDirectory(prefix="gate-muerto-") as temporal:
            base = Path(temporal)
            tests = _arbol(base, f"test_mod_{uuid.uuid4().hex[:6]}")
            with mock.patch.object(nucleo.subprocess, "Popen", _WorkerMuerto()), \
                 redirect_stdout(io.StringIO()):
                with self.assertRaisesRegex(AssertionError, r"worker 0 falló"):
                    nucleo.correr(["discover", "-s", str(tests)], str(base / "junit.xml"), 2)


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
