#!/usr/bin/env python3
"""Núcleo de la suite paralela (SUITE-PARALELA-EN-GATE): cola común con
toma atómica, JUnit agregado y suma de `[presupuesto-*]`. No importa adapters;
solo recibe el N y lanza los intérpretes de trabajo.
"""
from __future__ import annotations

import argparse
import importlib
import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

RAIZ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

VENTANA_DURACIONES = 5
# TOPE-WORKER (2026-12-02): con 300 s, la suite completa (260-330 s por worker en
# carga) mataba al worker 0 como «colgado» sin JUnit, y todo merge quedaba
# «sin resultados» (G-2557/2559/2560). El cuelgue real lo corta el tope del gate
# (`gate_tope_s`, 900 s); este queda justo debajo para nombrar al worker.
TOPE_WORKER_S = 840
DURACIONES_NOMBRE = "duraciones-tests.jsonl"
UMBRAL_DIVIDIR_S = 4.0  # 3b: una unidad pesada se ofrece por clase
_MARCA_PARALELO = "dw-paralelo-activo"


def _config() -> dict:
    """Config del proyecto leída del checkout, sin rutas privadas inventadas."""
    # Mismo orden que core/config.leer: reserva sin migrar, local y proyecto (manda).
    datos = {}
    for nombre in (".scrum.toml", "scrum.toml", ".agent-relay/local.toml", ".agent-relay/proyecto.toml"):
        try:
            with open(os.path.join(RAIZ, nombre), "rb") as f:
                actual = tomllib.load(f)
        except (OSError, tomllib.TOMLDecodeError):
            continue
        datos.update({**(actual.get("project") or {}), **actual})
    return datos


def _gestion() -> str | None:
    return _config().get("gestion") or os.environ.get("SCRUM_GESTION") or None


def _medianas_duraciones(ruta: str | None, ventana: int = VENTANA_DURACIONES) -> dict:
    """{`modulo.Clase::test`: mediana en ms} de las últimas `ventana` corridas."""
    if not ruta or not os.path.isfile(ruta):
        return {}
    historial: dict = {}
    try:
        with open(ruta, encoding="utf-8") as f:
            for linea in f:
                try:
                    fila = json.loads(linea)
                    id_test, ms = fila["id"], float(fila["ms"])
                except (ValueError, KeyError, TypeError):
                    continue
                historial.setdefault(id_test, []).append(ms)
    except OSError:
        return {}
    import statistics
    return {k: statistics.median(v[-ventana:]) for k, v in historial.items() if v}


def _ruta_duraciones() -> str | None:
    raiz = _gestion()
    return os.path.join(raiz, ".sesiones", DURACIONES_NOMBRE) if raiz else None


def _orden_cola(unidades) -> list:
    """Cola común: trabajos ordenados pesado-primero, mismo peso que antes.

    Sin reparto fijo: cada worker toma el primer pendiente al terminar el
    anterior, así la duración tiende a suma/N aunque el reloj real varíe con
    la carga de la máquina.
    """
    return [trabajo for trabajo, _ in
            sorted(unidades, key=lambda u: (-float(u[1]), str(u[0])))]


def _reclamar(cola: str, indice: int):
    """Reclama atómicamente el primer trabajo pendiente (`os.rename`).

    Sin servidor ni hilo coordinador: el renombre es la toma, así un trabajo
    se corre una sola vez aunque N workers miren a la vez. Devuelve
    `(trabajo, ticket)`; el worker renombra el ticket a `.hecho` al terminar.
    `None` si no queda pendiente.
    """
    try:
        pendientes = sorted(p for p in os.listdir(cola)
                            if p.startswith("trabajo-") and p.endswith(".json"))
    except OSError:
        return None
    for nombre in pendientes:
        origen = os.path.join(cola, nombre)
        ticket = os.path.join(cola, f"{nombre}.tomado-{indice}")
        try:
            os.rename(origen, ticket)
        except OSError:
            continue  # otro worker lo tomó primero: se prueba el siguiente
        try:
            with open(ticket, encoding="utf-8") as f:
                return json.load(f), ticket
        except OSError:
            continue  # ilegible: queda tomado sin hecho y el padre da rojo
    return None


def _revisar_cola(cola: str, total: int) -> list:
    """Pendientes o tomados sin hecho tras unir: el padre los reporta rojo.

    Un worker muerto a mitad de trabajo deja su ticket tomado sin `.hecho`;
    eso nunca es verde silencioso.
    """
    try:
        nombres = os.listdir(cola)
    except OSError:
        return [f"cola ilegible: {cola}"]
    hechos = sum(1 for n in nombres if n.endswith(".hecho"))
    problemas = [f"trabajo sin correr: {n}" for n in sorted(nombres)
                 if not n.endswith(".hecho")]
    if hechos != total:
        problemas.append(f"hechos {hechos} de {total}")
    return problemas


def _juntar_afinidad(unidades):
    """Une en una sola unidad las que declaran la misma etiqueta opaca."""
    sueltas, por = [], {}
    for trabajo, peso in unidades:
        etiqueta = trabajo.get("afinidad") if isinstance(trabajo, dict) else None
        (por.setdefault(etiqueta, []) if etiqueta else sueltas).append((trabajo, peso))
    for etiqueta, miembros in por.items():
        sueltas.append(({"afinidad": etiqueta, "trabajos": [t for t, _ in miembros]},
                        sum(float(p) for _, p in miembros)))
    return sueltas


def _planes(por_modulo, medianas, n):
    """Módulo entero, o una unidad por clase si pesa más que el umbral."""
    salida = []
    for modulo, clases in por_modulo.items():
        peso, obj = _estimar(modulo, None, medianas), sys.modules.get(modulo)
        if peso > UMBRAL_DIVIDIR_S and len(clases) > 1 and not hasattr(obj, "setUpModule"):
            salida += [({"modulo": modulo, "clases": [c]}, _estimar(modulo, [c], medianas))
                       for c in clases]
        else:
            salida.append(({"modulo": modulo, "clases": None}, peso))
    return salida


_PRESUPUESTO_RE = re.compile(r"^\[presupuesto-([^\]]+)\]\s*(.*)$")
_PRE_UNITARIO = re.compile(r"^(\d+) unitarios sobre ([0-9.]+) s(?::\s*(.*))?$")
_PRE_GLOBALES = re.compile(r"^([0-9.]+) s (de|supera) ([0-9.]+) s(?::\s*(.*))?$")
_PRE_PROCESOS = re.compile(r"^top \d+ tests por procesos \((\d+)\)(?::\s*(.*))?$")


def _detalles(cuerpos) -> str:
    pedazos = list(dict.fromkeys(c for c in cuerpos if c))
    return ": " + ", ".join(pedazos) if pedazos else ""


def _sumar_presupuestos(lineas) -> list:
    """Une los `[presupuesto-*]` de los workers: una línea por prefijo."""
    grupos: dict = {}
    for linea in lineas:
        hallado = _PRESUPUESTO_RE.match(str(linea).strip())
        if hallado:
            grupos.setdefault(hallado.group(1), []).append(hallado.group(2).strip())
    salida = []
    for nombre in sorted(grupos):
        cuerpos = grupos[nombre]
        if nombre == "unitario":
            medidas = [m for c in cuerpos if (m := _PRE_UNITARIO.match(c))]
            total = sum(int(m.group(1)) for m in medidas)
            tope = medidas[0].group(2) if medidas else "0.5"
            salida.append(f"[presupuesto-unitario] {total} unitarios sobre {tope} s"
                          + _detalles([m.group(3) for m in medidas]))
        elif nombre == "globales":
            medidas = [m for c in cuerpos if (m := _PRE_GLOBALES.match(c))]
            total = sum(float(m.group(1)) for m in medidas)
            tope = max((float(m.group(3)) for m in medidas), default=0.0)
            verbo = "supera" if any(m.group(2) == "supera" for m in medidas) else "de"
            salida.append(f"[presupuesto-globales] {total:.1f} s {verbo} {tope:.1f} s"
                          + _detalles([m.group(4) for m in medidas]))
        elif nombre == "procesos":
            medidas = [m for c in cuerpos if (m := _PRE_PROCESOS.match(c))]
            total = sum(int(m.group(1)) for m in medidas)
            salida.append(f"[presupuesto-procesos] top 10 tests por procesos ({total})"
                          + _detalles([m.group(2) for m in medidas]))
        else:
            salida.append(f"[presupuesto-{nombre}] " + " | ".join(cuerpos))
    return salida


def _perfil_trabajos(lineas_worker: list, casos_por_worker: list) -> dict:
    """Tiempo por worker y por módulo, construido en memoria por el padre.

    `lineas_worker` son las `[paralelo] worker N: ...` que hoy solo viven en
    `worker-N.log`; `casos_por_worker` es `[(indice, [(classname, segundos)])]`
    leído del JUnit parcial de cada worker. Devuelve la estructura que
    `runner.py` registra en `gates.jsonl` al lado de `fases` (que es por fase).
    """
    patron = re.compile(r"^\[paralelo\] worker (\d+): ([0-9.]+) s, "
                        r"suma de duraciones ([0-9.]+) s, (\d+) trabajos$")
    workers = {}
    for linea in lineas_worker:
        hallado = patron.match(str(linea).strip())
        if not hallado:
            continue
        indice, segundos, duracion, trabajos = hallado.groups()
        workers[indice] = {"s": float(segundos), "dur_s": float(duracion),
                           "trabajos": int(trabajos)}
    modulos = {}
    for indice, casos in casos_por_worker:
        for clase, segundos in casos:
            clase = str(clase)
            modulo = clase.rsplit(".", 1)[0] if "." in clase else clase
            actual = modulos.setdefault(modulo, {"s": 0.0, "worker": indice, "casos": 0})
            actual["s"] += float(segundos or 0)
            actual["casos"] += 1
    for actual in modulos.values():
        actual["s"] = round(actual["s"], 3)
    return {"workers": workers, "modulos": modulos}


def _cola_registro(registro: Path, limite: int = 40) -> str:
    """La cola del `worker-N.log`: el rojo la necesita aunque el temporal se borre."""
    try:
        lineas = registro.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return "(sin log del worker)"
    return "\n".join(lineas[-limite:])


def _juntar_junit(rutas, destino: str) -> tuple:
    """Junta los JUnit parciales en uno solo y devuelve (casos, fallos, errores)."""
    raiz = ET.Element("testsuite", tests="0", failures="0", errors="0", skipped="0")
    for ruta in rutas:
        for caso in ET.parse(ruta).getroot().iter("testcase"):
            raiz.append(caso)
    casos = list(raiz.iter("testcase"))
    fallos = sum(c.find("failure") is not None for c in casos)
    errores = sum(c.find("error") is not None for c in casos)
    saltados = sum(c.find("skipped") is not None for c in casos)
    raiz.set("tests", str(len(casos)))
    raiz.set("failures", str(fallos))
    raiz.set("errors", str(errores))
    raiz.set("skipped", str(saltados))
    os.makedirs(os.path.dirname(os.path.abspath(destino)), exist_ok=True)
    ET.ElementTree(raiz).write(destino, encoding="utf-8", xml_declaration=True)
    return len(casos), fallos, errores


def _imprimir_trazas(junit: str) -> None:
    """Vuelca al stdout el detalle del JUnit agregado, con formato unittest."""
    rotos = []
    for caso in ET.parse(junit).getroot().iter("testcase"):
        nodo = caso.find("failure")
        estado = "FAIL"
        if nodo is None:
            nodo = caso.find("error")
            estado = "ERROR"
        if nodo is not None:
            rotos.append((estado, caso.get("name"), caso.get("classname"),
                          (nodo.text or "").splitlines()[:60]))
    for estado, nombre, clase, traza in rotos[:20]:
        print("=" * 70)
        print(f"{estado}: {nombre} ({clase})")
        print("-" * 70)
        print("\n".join(traza))
    if len(rotos) > 20:
        print(f"[paralelo] {len(rotos) - 20} fallos más; detalle en {junit}")


def _clase_resultado():
    """TextTestResult que acumula casos para JUnit (el mismo contrato del gate)."""
    import time
    import unittest

    class _Resultado(unittest.TextTestResult):
        def __init__(self, stream, descriptions, verbosity):
            super().__init__(stream, descriptions, verbosity)
            self.casos: list = []
            self._inicio: dict = {}

        def _comenzar(self, test):
            super().startTest(test)
            self._inicio[test] = time.monotonic()

        def _caso(self, test, estado=None, mensaje=None, texto=None):
            nombre = test.id().rsplit(".", 1)[-1]
            clase = test.id().rsplit(".", 1)[0] if "." in test.id() else ""
            seg = time.monotonic() - self._inicio.get(test, time.monotonic())
            caso = ET.Element("testcase", name=nombre, classname=clase, time=f"{seg:.3f}")
            if estado:
                nodo = ET.SubElement(caso, estado)
                if mensaje:
                    nodo.set("message", str(mensaje))
                if texto:
                    nodo.text = str(texto)
            self.casos.append(caso)

        def _ok(self, test):
            super().addSuccess(test)
            self._caso(test)

        def _fallo(self, test, err):
            super().addFailure(test, err)
            self._caso(test, "failure", err[1], self._exc_info_to_string(err, test))

        def _error(self, test, err):
            super().addError(test, err)
            self._caso(test, "error", err[1], self._exc_info_to_string(err, test))

        def _salto(self, test, reason):
            super().addSkip(test, reason)
            self._caso(test, "skipped", reason)

        def _esperado(self, test, err):
            super().addExpectedFailure(test, err)
            self._caso(test, "skipped", err[1])

        def _inesperado(self, test):
            super().addUnexpectedSuccess(test)
            self._caso(test, "failure", "unexpected success")

        def _subtest(self, test, subtest, err):
            super().addSubTest(test, subtest, err)
            if err is not None:
                estado = ("failure" if issubclass(err[0], subtest.failureException)
                          else "error")
                self._caso(subtest, estado, err[1], self._exc_info_to_string(err, subtest))

        def _escribir(self, ruta: str) -> None:
            raiz = ET.Element("testsuite", tests=str(self.testsRun),
                              failures=str(len(self.failures) + len(self.unexpectedSuccesses)),
                              errors=str(len(self.errors)),
                              skipped=str(len(self.skipped)))
            raiz.extend(self.casos)
            ET.ElementTree(raiz).write(ruta, encoding="utf-8", xml_declaration=True)

        startTest, addSuccess, addFailure, addError = _comenzar, _ok, _fallo, _error
        addSkip, addExpectedFailure, addUnexpectedSuccess = _salto, _esperado, _inesperado
        addSubTest, escribir = _subtest, _escribir

    return _Resultado


_BOOTSTRAP = r'''
import importlib
import io
import os
import sys
import time
cwd, scripts, tests, nucleo_dir, entrada, salida, indice = sys.argv[1:8]
inicio = time.monotonic()
for ruta in (cwd, scripts, tests, nucleo_dir):
    if ruta and ruta not in sys.path:
        sys.path.insert(0, ruta)
os.environ["DW_PARALELO_ACTIVO"] = "1"
os.environ["PATH"] = os.environ.get("PATH", "") + os.pathsep + "dw-paralelo-activo"
if os.environ.get("SCRUM_LOCK_DIR"):
    os.environ["VERIFICAR_COMMIT_LOCK_DIR"] = os.environ["SCRUM_LOCK_DIR"]
try:
    import dw_preview
    _original = dw_preview._puerto_libre
    _desde = int(os.environ.get("SCRUM_PUERTO_DESDE", "3100"))
    _hasta = int(os.environ.get("SCRUM_PUERTO_HASTA", "3199"))
    def _puerto_rango(*args, **kwargs):
        return _original(_desde, _hasta)
    dw_preview._puerto_libre = _puerto_rango
except Exception:
    pass
import unittest
import python_parallel as nucleo
# El paquete de tests registra los presupuestos en su __init__.
try:
    importlib.import_module(os.path.basename(tests))
except Exception:
    pass
with open(entrada, encoding="utf-8") as f:
    cola = json.load(f)["cola"]
cargador = unittest.TestLoader()
resultado = nucleo._clase_resultado()(io.StringIO(), False, 1)
hechos = 0
while True:
    reclamo = nucleo._reclamar(cola, indice)
    if reclamo is None:
        break
    trabajo, ticket = reclamo
    planes = trabajo["trabajos"] if "afinidad" in trabajo else [trabajo]
    grupos = []
    for plan in planes:
        if plan.get("raiz") and plan["raiz"] not in sys.path:
            sys.path.append(plan["raiz"])
        modulo = importlib.import_module(plan["modulo"])
        if plan.get("clases"):
            for clase in plan["clases"]:
                grupos.append(cargador.loadTestsFromTestCase(getattr(modulo, clase)))
        else:
            grupos.append(cargador.loadTestsFromModule(modulo))
    unittest.TestSuite(grupos).run(resultado)
    hechos += len(planes)
    os.rename(ticket, ticket + ".hecho")
resultado.escribir(salida)
suma = sum(float(c.get("time", 0) or 0) for c in resultado.casos)
print("[paralelo] worker %s: %.3f s, suma de duraciones %.3f s, %d trabajos"
      % (indice, time.monotonic() - inicio, suma, hechos), flush=True)
'''.replace("import importlib\n", "import importlib\nimport json\n", 1)


def _nombre_paquete(directorio: str) -> tuple[str, str]:
    """(nombre con puntos, raíz de imports): bajo `tests/` el nombre es relativo
    a esa raíz (`unit.dist`, no `dist`); fuera se conserva el de siempre."""
    ruta = os.path.abspath(directorio)
    actual = ruta
    while True:
        if os.path.basename(actual) == "tests":
            if actual == ruta:
                return "tests", os.path.dirname(actual)
            return os.path.relpath(ruta, actual).replace(os.sep, "."), actual
        padre = os.path.dirname(actual)
        if padre == actual:
            return os.path.basename(ruta), os.path.dirname(ruta)
        actual = padre


def _importar_paquete(directorio: str) -> None:
    """El `__init__` es el chokepoint (PARALELO-PAQUETE): se importa antes que
    cualquier módulo; si revienta no es un test ni un `_FailedTest`."""
    paquete, raiz = _nombre_paquete(directorio)
    if paquete not in sys.modules and os.path.isfile(
            os.path.join(os.path.abspath(directorio), "__init__.py")):
        if raiz not in sys.path:
            sys.path.insert(0, raiz)
        try:
            importlib.import_module(paquete)
        except Exception:
            sys.modules.pop(paquete, None)


def _directorio_tests(resto: list) -> str:
    """Directorio de descubrimiento, para que el hijo importe los mismos módulos."""
    if resto and resto[0] == "discover":
        for i, arg in enumerate(resto):
            if arg == "-s" and i + 1 < len(resto):
                return resto[i + 1]
        return "."
    for arg in resto:
        if arg.endswith(".py"):
            return os.path.dirname(arg) or "."
    return "."


def _paquete_raiz(archivo: str) -> str:
    """Directorio del paquete más alto que contiene a `archivo` (su carpeta si no hay paquete)."""
    actual = os.path.dirname(os.path.abspath(archivo))
    while os.path.isfile(os.path.join(os.path.dirname(actual), "__init__.py")):
        actual = os.path.dirname(actual)
    return actual


def _raiz_import(modulo: str) -> str:
    """Raíz desde la que `modulo` se importa con el mismo nombre que en el padre
    (por nombre `integration.core.test_x` o por ruta plana)."""
    raiz = os.path.dirname(os.path.abspath(sys.modules[modulo].__file__))
    for _ in range(modulo.count(".")):
        raiz = os.path.dirname(raiz)
    return raiz


def _estimar(modulo: str, clases, medianas: dict) -> float:
    prefijos = (tuple(f"{modulo}.{c}::" for c in clases) if clases
                else (f"{modulo}.",))
    return sum(ms for id_test, ms in medianas.items()
               if id_test.startswith(prefijos)) / 1000.0


def _unidades(casos) -> dict:
    """{módulo: {clase: [casos]}}; el módulo es el nombre completo, no el primer
    segmento (con todo en la raíz coinciden, así el reparto no cambia)."""
    por_modulo: dict = {}
    for caso in casos:
        modulo = caso.id().rsplit(".", 2)[0]
        clase = type(caso).__name__
        por_modulo.setdefault(modulo, {}).setdefault(clase, []).append(caso)
    return por_modulo


def _fallo_de_carga(casos, junit: str) -> int:
    """Un `_FailedTest` es un error de carga: el padre lo corre y devuelve rojo."""
    import io

    resultado = _clase_resultado()(io.StringIO(), False, 1)
    for caso in casos:
        caso.run(resultado)
    os.makedirs(os.path.dirname(os.path.abspath(junit)), exist_ok=True)
    resultado.escribir(junit)
    for caso in casos:
        print(f"[carga-rota] {caso.id()}: no se pudo importar el módulo")
    return 1


def correr(resto: list, junit: str, n: int) -> int:
    """Reparte los módulos en N intérpretes nuevos y deja el JUnit del contrato."""
    import time
    import unittest
    import unittest.loader

    inicio = time.monotonic()
    sys.path.insert(0, os.getcwd())
    cargador = unittest.TestLoader()
    banderas = [a for a in resto if a in ("-q", "-v", "-f")]
    args = [a for a in resto if a not in banderas]
    if args and args[0] == "discover":
        directorio, patron = ".", "test*.py"
        for i, arg in enumerate(args):
            if arg in ("-s", "-p") and i + 1 < len(args):
                if arg == "-s":
                    directorio = args[i + 1]
                else:
                    patron = args[i + 1]
        _importar_paquete(directorio)
        suite = cargador.discover(directorio, patron)
    else:
        rutas = [a for a in args if a.endswith(".py")]
        for ruta in rutas:
            _importar_paquete(os.path.dirname(ruta) or ".")
        # RUTAS-HOMONIMAS: la raíz común da a cada módulo su nombre desde la
        # raíz; dos homónimos dejan de chocar en `sys.modules`. Con una sola
        # ruta la raíz es su carpeta: nombre y salida quedan como antes.
        raiz = os.path.commonpath([os.path.dirname(os.path.abspath(r)) for r in rutas]) if rutas else "."
        suite = unittest.TestSuite(cargador.discover(os.path.dirname(r) or ".", os.path.basename(r), raiz)
                                   for r in rutas)
        if not rutas and args:
            # PARALELO-CON-MODULOS: nombres de módulo, antes descartados.
            for nombre in args:
                spec = importlib.util.find_spec(nombre.split(".")[0])  # sin ejecutar el módulo
                if spec and spec.origin:
                    _importar_paquete(os.path.dirname(spec.origin))
            suite = cargador.loadTestsFromNames(args)

    casos = []

    def _aplanar(suite_):
        for item in suite_:
            if isinstance(item, unittest.TestSuite):
                _aplanar(item)
            else:
                casos.append(item)

    _aplanar(suite)
    rotos = [caso for caso in casos if isinstance(caso, unittest.loader._FailedTest)]
    if rotos:
        return _fallo_de_carga(rotos, junit)
    if not casos:
        raiz = ET.Element("testsuite", tests="0", failures="0", errors="0", skipped="0")
        os.makedirs(os.path.dirname(os.path.abspath(junit)), exist_ok=True)
        ET.ElementTree(raiz).write(junit, encoding="utf-8", xml_declaration=True)
        return 5

    directorio = _directorio_tests(resto)
    if not (args and args[0] == "discover"):
        # Con nombres o rutas, el directorio de tests es el paquete más alto que
        # contiene al primer módulo, no su carpeta (PARALELO-RUTAS).
        directorio = _paquete_raiz(sys.modules[type(casos[0]).__module__].__file__)
    dir_scripts = os.path.dirname(os.path.abspath(directorio))
    nucleo_dir = os.path.dirname(os.path.abspath(__file__))
    medianas = _medianas_duraciones(_ruta_duraciones())
    por_modulo = _unidades(casos)
    unidades = []
    for plan, peso in _planes(por_modulo, medianas, n):
        plan = dict(plan)
        plan["raiz"] = _raiz_import(plan["modulo"])
        obj = sys.modules.get(plan["modulo"])
        if getattr(obj, "AFINIDAD", None):
            plan["afinidad"] = obj.AFINIDAD
        unidades.append((plan, peso))
    ordenados = _orden_cola(_juntar_afinidad(unidades))
    print(f"[paralelo] {n} intérpretes, {len(casos)} casos, {len(ordenados)} trabajos")

    lineas_presupuesto, lineas_worker, metricas = [], [], {}
    partiales, casos_por_worker = [], []
    trabajos = []
    # Base corta: el TMPDIR heredado recortaría el aviso de 300 caracteres.
    base_corta = tempfile.mkdtemp(prefix="dw-w-", dir="/tmp")
    try:
        with tempfile.TemporaryDirectory(prefix="dw-suite-paralela-") as temporal:
            base = Path(temporal)
            cola = base / "cola"
            cola.mkdir()
            for ordinal, trabajo in enumerate(ordenados):
                (cola / f"trabajo-{ordinal:04d}.json").write_text(
                    json.dumps(trabajo), encoding="utf-8")
            for indice in range(n):
                entrada = base / f"entrada-{indice}.json"
                salida = base / f"junit-{indice}.xml"
                registro = base / f"worker-{indice}.log"
                candado = base / f"lock-{indice}"
                candado.mkdir()
                entrada.write_text(json.dumps({"cola": str(cola)}), encoding="utf-8")
                entorno = dict(os.environ)
                entorno["TMPDIR"] = os.path.join(base_corta, f"w{indice}")
                os.makedirs(entorno["TMPDIR"], exist_ok=True)
                entorno["VERIFICAR_COMMIT_LOCK_DIR"] = str(candado)
                entorno["SCRUM_LOCK_DIR"] = str(candado)
                entorno["SCRUM_PUERTO_DESDE"] = str(3100 + indice * 25)
                entorno["SCRUM_PUERTO_HASTA"] = str(3124 + indice * 25)
                entorno["DW_PARALELO_ACTIVO"] = "1"
                entorno["PATH"] = entorno.get("PATH", "") + os.pathsep + _MARCA_PARALELO
                with registro.open("wb") as volcado:
                    proc = subprocess.Popen(
                        [sys.executable, "-c", _BOOTSTRAP, os.getcwd(), dir_scripts,
                         str(Path(directorio).resolve()), nucleo_dir, str(entrada), str(salida), str(indice)],
                        cwd=os.getcwd(), env=entorno, stdout=volcado, stderr=subprocess.STDOUT)
                trabajos.append((indice, proc, salida, registro))
            for indice, proc, salida, registro in trabajos:
                try:
                    codigo = proc.wait(timeout=TOPE_WORKER_S)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise AssertionError(f"worker {indice} colgado; ver {registro}\n"
                                         f"{_cola_registro(registro)}") from None
                if codigo != 0 or not salida.exists():
                    raise AssertionError(f"worker {indice} falló ({codigo}); ver {registro}\n"
                                         f"{_cola_registro(registro)}")
                partiales.append(str(salida))
                casos_por_worker.append((indice, [
                    (caso.get("classname", ""), caso.get("time", 0))
                    for caso in ET.parse(str(salida)).getroot().iter("testcase")]))
                texto = registro.read_text(encoding="utf-8", errors="replace")
                for linea in texto.splitlines():
                    if linea.startswith("[presupuesto-"):
                        lineas_presupuesto.append(linea)
                    elif linea.startswith("[paralelo] worker "):
                        lineas_worker.append(linea)
                    elif linea.startswith("[metrica]"):
                        clave, _, valor = linea[10:].partition("=")
                        metricas[clave] = metricas.get(clave, 0.0) + float(valor)
            problemas = _revisar_cola(str(cola), len(ordenados))
            if problemas:
                colas = "\n".join(_cola_registro(registro) for _, _, _, registro in trabajos)
                raise AssertionError("cola con trabajos sin correr: "
                                     + "; ".join(problemas) + f"\n{colas}")
            total, fallos, errores = _juntar_junit(partiales, junit)
    finally:
        # Nadie escribe en la base ya retirada.
        for _, proc, _, _ in trabajos:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        shutil.rmtree(base_corta, ignore_errors=True)
    for linea in sorted(lineas_worker):
        print(linea)
    for clave in sorted(metricas):
        print(f"[metrica] {clave}={metricas[clave]:g}")
    # SUITE-PERFIL: el perfil viaja plegado en esta línea [paralelo] que ya
    # existe, no en un bloque nuevo: GATE-LOG-CON-TRAZA exige que toda línea
    # del gate empiece con [paralelo] o [presupuesto-.
    perfil = json.dumps(_perfil_trabajos(lineas_worker, casos_por_worker),
                        sort_keys=True, separators=(",", ":"))
    print(f"[paralelo] junit unido: {total} casos, {fallos} fallos, {errores} errores "
          f"en {time.monotonic() - inicio:.3f} s perfil={perfil}")
    if fallos + errores:
        _imprimir_trazas(junit)
    for linea in _sumar_presupuestos(lineas_presupuesto):
        print(linea)
    if total == 0:
        return 5
    return 0 if fallos == 0 and errores == 0 else 1


def main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    parser = argparse.ArgumentParser(prog="suite_paralela")
    parser.add_argument("--junit")
    parser.add_argument("--workers", default="3")
    parser.add_argument("resto", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    if not args.junit:
        print("suite_paralela: falta --junit", file=sys.stderr)
        return 2
    resto = args.resto[1:] if args.resto and args.resto[0] == "--" else args.resto
    return correr(resto, args.junit, max(1, int(args.workers)))


if __name__ == "__main__":
    raise SystemExit(main())
