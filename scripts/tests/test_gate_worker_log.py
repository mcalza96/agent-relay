"""GATE-WORKER-LOG · el rojo del gate guarda la cola del worker y los imports resuelven.

Dos lectores del mismo árbol no coincidían: el merge en paralelo descartaba los
`_FailedTest` de un import roto y la entrega (seriada) sí los veía. Aquí se
candadean las dos mitades: la cola del `worker-N.log` sobrevive al temporal, y
ningún test importa un módulo que no está en el árbol.
"""

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

# Candado global: recorre `scripts/tests/` para resolver los imports contra el árbol.
CANDADO_GLOBAL = True

import ast
import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[2]
for _ruta in (str(RAIZ), str(RAIZ / "scripts"), str(Path(__file__).resolve().parent),
              str(RAIZ / "adapters" / "gate")):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)

import arbol_real  # noqa: E402
import python_parallel as nucleo  # noqa: E402

# `test_estructura` sintetiza estos dos módulos con un doble dentro del test.
DINAMICOS = frozenset({"viejo", "juguete"})


def _timeout(argv, segundos):
    return nucleo.subprocess.TimeoutExpired(argv, segundos)


class WorkerLogTest(unittest.TestCase):
    """El `AssertionError` viaja con la cola: el path del log ya no existe al leerlo."""

    COLA = ("FAIL: test_worker_log_doble_gw\n"
            "  File \"scripts/tests/test_worker_log_doble_gw.py\", line 1, in <module>\n"
            "ModuleNotFoundError: No module named 'modulo_inexistente_gw'\n")

    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="gate-worker-log-")
        self.addCleanup(temporal.cleanup)
        self.raiz = Path(temporal.name)
        paquete = self.raiz / "gwtests"
        paquete.mkdir()
        (paquete / "__init__.py").write_text("", encoding="utf-8")
        (paquete / "test_worker_log_doble_gw.py").write_text(
            "import unittest\n\n"
            "class Doble(unittest.TestCase):\n"
            "    def test_pasa(self):\n        pass\n", encoding="utf-8")
        self.addCleanup(sys.modules.pop, "test_worker_log_doble_gw", None)
        self.modulo = str(paquete)

    def _mensaje(self, worker):
        procesos = type("_Procesos", (), {"Popen": worker,
                                          "TimeoutExpired": nucleo.subprocess.TimeoutExpired,
                                          "STDOUT": nucleo.subprocess.STDOUT})
        junit = self.raiz / "junit.xml"
        with mock.patch.object(nucleo, "subprocess", procesos), \
             self.assertRaises(AssertionError) as contexto:
            nucleo.correr(["discover", "-s", self.modulo], str(junit), 1)
        return str(contexto.exception)

    def test_el_worker_que_falla_nombra_modulo_y_causa(self):
        class Worker:
            def __init__(self, argv, **kwargs):
                kwargs["stdout"].write(WorkerLogTest.COLA.encode())

            def poll(self):
                return 0

            def wait(self, timeout=None):
                return 1

        mensaje = self._mensaje(Worker)
        self.assertIn("worker 0 falló (1)", mensaje)
        self.assertIn("ModuleNotFoundError: No module named 'modulo_inexistente_gw'", mensaje)
        ruta = Path(mensaje.split("ver ", 1)[1].splitlines()[0])
        self.assertFalse(ruta.exists(), "el temporal se borró; la causa debe viajar en el mensaje")

    def test_el_timeout_tambien_lleva_la_cola(self):
        class Worker:
            def __init__(self, argv, **kwargs):
                kwargs["stdout"].write(b"worker sigue vivo\n")
                self.muerto = False

            def poll(self):
                return 0

            def kill(self):
                self.muerto = True

            def wait(self, timeout=None):
                if self.muerto:
                    return 1
                raise _timeout(["worker"], timeout)

        mensaje = self._mensaje(Worker)
        self.assertIn("worker 0 colgado", mensaje)
        self.assertIn("worker sigue vivo", mensaje)


def _arbol_anidado(prueba) -> Path:
    """`tests/` como paquete, igual que `scripts/tests/` en el árbol real."""
    temporal = tempfile.TemporaryDirectory(prefix="raiz-anidada-")
    prueba.addCleanup(temporal.cleanup)
    tests = Path(temporal.name) / "tests"
    for rel in ("", "gwintegration", "gwintegration/core"):
        (tests / rel).mkdir(parents=True, exist_ok=True)
    for rel in ("__init__.py", "gwintegration/__init__.py", "gwintegration/core/__init__.py"):
        (tests / rel).write_text("", encoding="utf-8")
    cuerpo = ("import unittest\n"
              "class Caso(unittest.TestCase):\n"
              "    def test_pasa(self):\n        pass\n")
    (tests / "gwintegration/core/test_anidado.py").write_text(cuerpo, encoding="utf-8")
    (tests / "test_raiz.py").write_text(cuerpo, encoding="utf-8")
    for nombre in ("tests", "gwintegration", "gwintegration.core",
                   "gwintegration.core.test_anidado", "test_raiz"):
        sys.modules.pop(nombre, None)
        prueba.addCleanup(sys.modules.pop, nombre, None)
    sys.path.insert(0, str(tests))
    prueba.addCleanup(sys.path.remove, str(tests))
    return tests


def _argv_worker(prueba, resto, tests):
    """Captura el argv, el JSON de entrada y los trabajos de la cola sin lanzar workers."""
    visto = {"argv": None, "entradas": []}

    class Worker:
        def __init__(self, argv, **kwargs):
            visto["argv"] = argv
            entrada = json.loads(Path(argv[7]).read_text(encoding="utf-8"))
            visto["entradas"].append(entrada)
            # La cola común vive en archivos (`cola/trabajo-*.json`), no en la
            # entrada del worker: se fotografía aquí porque el temporal se
            # borra al salir `correr` en rojo (el doble devuelve 1).
            if "cola" in entrada and "trabajos" not in visto:
                cola = Path(entrada["cola"])
                visto["trabajos"] = [json.loads(p.read_text(encoding="utf-8"))
                                     for p in sorted(cola.glob("trabajo-*.json"))]

        def poll(self):
            return 0

        def wait(self, timeout=None):
            return 1  # rojo para que `correr` pare antes de juntar JUnit

    procesos = type("_Procesos", (), {"Popen": Worker,
                                      "TimeoutExpired": nucleo.subprocess.TimeoutExpired,
                                      "STDOUT": nucleo.subprocess.STDOUT})
    junit = tests.parent / "junit.xml"
    with mock.patch.object(nucleo, "subprocess", procesos), prueba.assertRaises(AssertionError):
        nucleo.correr(resto, str(junit), 2)
    return visto


class RaizAnidadaTest(unittest.TestCase):
    """PARALELO-ANIDADO: con `gwintegration.core.X` primero, el hijo va a `tests/`.

    La entrega pasa nombres de módulo; el worker debe recibir la raíz del nombre
    punteado y no la carpeta del primer módulo. El fix vive en `python_parallel`
    (#772/#773); aquí solo se fija el contrato de aceptación, sin reimplementarlo.
    """

    def setUp(self):
        self.tests = _arbol_anidado(self)

    def test_el_primero_anidado_entrega_la_raiz_de_tests_al_worker(self):
        argv = _argv_worker(self, ["gwintegration.core.test_anidado", "test_raiz"], self.tests)["argv"]
        self.assertEqual(Path(argv[5]).resolve(), self.tests.resolve(), argv)
        self.assertEqual(Path(argv[4]).resolve(), self.tests.parent.resolve(), argv)


class RutasAnidadasTest(unittest.TestCase):
    """PARALELO-RUTAS: la entrega pasa rutas y cada trabajo lleva su raíz de import."""

    def setUp(self):
        self.tests = _arbol_anidado(self)

    def test_el_primero_anidado_por_ruta_entrega_las_raices_al_worker(self):
        visto = _argv_worker(self, [str(self.tests / "gwintegration/core/test_anidado.py"),
                                    str(self.tests / "test_raiz.py")], self.tests)
        argv = visto["argv"]
        self.assertEqual(Path(argv[5]).resolve(), self.tests.resolve(), argv)
        self.assertEqual(Path(argv[4]).resolve(), self.tests.parent.resolve(), argv)
        trabajos = visto["trabajos"]  # la cola común: un archivo por trabajo,
        # no el reparto fijo por worker que la entrada traía antes
        self.assertEqual(len(trabajos), 2, trabajos)
        raices = set()
        for trabajo in trabajos:
            raiz = Path(trabajo["raiz"]).resolve()
            raices.add(raiz)
            modulo = Path(raiz, *trabajo["modulo"].split(".")).with_suffix(".py")
            self.assertTrue(modulo.exists(), f"{trabajo['modulo']} no vive en {raiz}")
        self.assertIn(self.tests.resolve(), raices,
                      "sin la raíz de tests/ el hijo no importa el módulo plano")


def _arbol_import_roto(prueba) -> Path:
    """Paquete con un módulo roto; nombre único, sin colisión con `scripts/tests`."""
    temporal = tempfile.TemporaryDirectory(prefix="carga-rota-")
    prueba.addCleanup(temporal.cleanup)
    paquete = Path(temporal.name) / "gwruto"
    paquete.mkdir()
    (paquete / "__init__.py").write_text("", encoding="utf-8")
    (paquete / "test_import_roto_gw.py").write_text(
        "import modulo_inexistente_gw4\n", encoding="utf-8")
    for nombre in ("gwruto", "gwruto.test_import_roto_gw"):
        sys.modules.pop(nombre, None)
        prueba.addCleanup(sys.modules.pop, nombre, None)
    sys.path.insert(0, str(temporal.name))
    prueba.addCleanup(sys.path.remove, str(temporal.name))
    return paquete


class FalloDeCargaTest(unittest.TestCase):
    """El `_FailedTest` no se reparte: lo corre el padre y el JUnit nombra el módulo."""

    def _motivo_rojo(self, resto, paquete) -> str:
        """'' si el gate dio rojo nombrando el módulo; si no, el motivo del fallo."""
        junit = paquete.parent / "junit-roto.xml"

        class Procesos:
            TimeoutExpired = nucleo.subprocess.TimeoutExpired
            STDOUT = nucleo.subprocess.STDOUT

            @staticmethod
            def Popen(*args, **kwargs):
                raise AssertionError("un error de carga no debe llegar a un worker")

        with mock.patch.object(nucleo, "subprocess", Procesos):
            codigo = nucleo.correr(resto, str(junit), 2)
        if codigo != 1:
            return f"código {codigo}: la carga rota debe dejar el gate en rojo"
        if not junit.exists():
            return "el JUnit se escribe sin workers"
        texto = junit.read_text(encoding="utf-8")
        for esperado in ('errors="1"', "unittest.loader._FailedTest",
                         "test_import_roto_gw", "modulo_inexistente_gw4"):
            if esperado not in texto:
                return f"{esperado} no aparece en el JUnit"
        return ""

    def test_discover_nombra_el_modulo_que_no_importa(self):
        paquete = _arbol_import_roto(self)
        self.assertEqual(self._motivo_rojo(["discover", "-s", str(paquete)], paquete), "")

    def test_por_ruta_nombra_el_modulo_que_no_importa(self):
        paquete = _arbol_import_roto(self)
        self.assertEqual(self._motivo_rojo([str(paquete / "test_import_roto_gw.py")], paquete), "")


def _importes_rotos(directorio: Path, raiz: Path) -> list:
    """Imports absolutos de `directorio` cuyo módulo no existe en `raiz`.

    Solo AST: ningún import se construye con cadenas. La raíz aporta stems y
    nombres con puntos; el resto se resuelve contra stdlib y lo instalado.
    """
    nombres = set(sys.stdlib_module_names) | set(sys.builtin_module_names)
    listado = (arbol_real.archivos() if raiz == arbol_real.RAIZ
               else raiz.rglob("*.py"))
    for ruta in listado:
        if any(parte.startswith(".") for parte in ruta.relative_to(raiz).parts):
            continue
        nombres.add(ruta.stem)
        for base in (raiz, raiz / "scripts", raiz / "scripts" / "tests"):
            try:
                rel = ruta.relative_to(base).with_suffix("")
            except ValueError:
                continue
            nombres.add(".".join(rel.parts))
    for inicio in (raiz / "scripts").rglob("__init__.py"):
        nombres.add(inicio.parent.name)

    rotos = []
    for ruta in directorio.rglob("*.py"):
        arbol = ast.parse(ruta.read_text(encoding="utf-8"), filename=str(ruta))
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                importados = [alias.name for alias in nodo.names]
            elif isinstance(nodo, ast.ImportFrom) and not nodo.level:
                importados = [nodo.module] if nodo.module else []
            else:
                continue
            for nombre in importados:
                if nombre.split(".")[0] in nombres or nombre.split(".")[0] in DINAMICOS:
                    continue
                try:
                    if importlib.util.find_spec(nombre.split(".")[0]) is not None:
                        continue
                except (ImportError, ValueError, AttributeError):
                    pass
                rotos.append(f"{ruta.relative_to(raiz)}:{nodo.lineno}: {nombre}")
    return rotos


class ImportsDelArbolTest(unittest.TestCase):
    def test_ningun_import_de_tests_apunta_a_un_modulo_borrado(self):
        self.assertEqual(_importes_rotos(RAIZ / "scripts" / "tests", RAIZ), [],
                         "un test importa un módulo que no existe en el árbol")

    def test_el_candado_detecta_un_modulo_borrado(self):
        with tempfile.TemporaryDirectory(prefix="importes-arbol-") as temporal:
            raiz = Path(temporal)
            directorio = raiz / "scripts" / "tests"
            directorio.mkdir(parents=True)
            (raiz / "scripts" / "dw_fixture.py").write_text("class Doble: pass\n", encoding="utf-8")
            (directorio / "test_viejo.py").write_text(
                "import test_dev_worktree as td\n", encoding="utf-8")
            self.assertEqual(_importes_rotos(directorio, raiz),
                             ["scripts/tests/test_viejo.py:1: test_dev_worktree"])


if __name__ == "__main__":
    unittest.main()
