#!/usr/bin/env python3
"""Runner de unittest que deja un JUnit XML (solo biblioteca estándar).

`correr --junit RUTA -- discover -s DIR` (o una lista de módulos) corre unittest
con el mismo descubrimiento y orden que `python3 -m unittest`, y escribe un
`testsuite` con un `testcase` por test. El código de salida es el de unittest.

Cómo emitir JUnit (JUNIT-OBLIGATORIO, alcance 3)
------------------------------------------------
El gate exige la capacidad `resultados`: declara en `.agent-relay/proyecto.toml` la MISMA ruta
que pasas a `--junit`. Sin `junit` el gate termina en error aunque la suite
pase; con `junit` declarado, un XML ausente, inválido o vacío es rojo de
infraestructura, nunca verde:

    # .agent-relay/proyecto.toml
    gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests"
    junit = "reports/junit.xml"

    $ python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests

El XML se escribe al terminar, con `failure`/`error` por caso; el gate lee ahí
el conteo, no las líneas `FAIL:`/`ERROR:`. Sin JUnit nativo, emite el mismo XML.

Selección (GATE-FAIL-FAST, enmienda 2; SELECCION-LEE-FUENTES)
-------------------------------------------------------------
`afectados --junit RUTA --base SHA --head SHA --dir DIR` es el contrato
`gate_entrega`: corre los módulos que dependen de lo cambiado (import o ruta
de .py leída) más los `CANDADO_GLOBAL`; lee `GATE_BASE`/`GATE_HEAD` del entorno.
Nunca escala a la completa: la corre `mergear` (SUITE-AL-MERGEAR). Los nombres
con punto se convierten en rutas y la corrida usa `--workers auto`.
"""
from __future__ import annotations

import argparse
import ast
import faulthandler
import os
import re
import subprocess
import sys
import time
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path


# GATE-HANG-TRACE: one test never takes this long (slowest real one: 38 s).
TOPE_TEST_S = float(os.environ.get("RELAY_TOPE_TEST_S") or 180)

def _clase_resultado():
    """TextTestResult que acumula casos para JUnit. Perezoso: importar el adapter
    (lo hace `dw.gate` para la selección) no carga unittest, y `gestion.en_suite()`
    no confunde a los procesos de producción con una suite (EVENTOS-SIN-RELOJ P1a)."""
    import unittest

    class _Resultado(unittest.TextTestResult):
        """TextTestResult que acumula casos para volcarlos a JUnit."""

        def __init__(self, stream, descriptions, verbosity):
            super().__init__(stream, descriptions, verbosity)
            self.casos: list = []
            self._inicio: dict = {}

        def _comenzar(self, test):
            super().startTest(test)
            # GATE-HANG-TRACE: a test past TOPE_TEST_S dumps every thread's
            # stack to the real stderr (the worker log) and ends the interpreter:
            # the trace names the hung test instead of burning the gate timeout.
            faulthandler.dump_traceback_later(TOPE_TEST_S, exit=True, file=sys.__stderr__)
            self._inicio[test] = time.monotonic()

        def _parar(self, test):
            faulthandler.cancel_dump_traceback_later()
            super().stopTest(test)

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
            self._caso(test, "failure", err[1], err[2])

        def _error(self, test, err):
            super().addError(test, err)
            self._caso(test, "error", err[1], err[2])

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
            # TextTestResult.addSubTest cuenta el fallo en self.failures/errors sin
            # pasar por addFailure/addError: sin esto el JUnit no tiene el caso.
            super().addSubTest(test, subtest, err)
            if err is not None:
                estado = ("failure" if issubclass(err[0], subtest.failureException)
                          else "error")
                self._caso(subtest, estado, err[1], err[2])

        def _escribir(self, ruta: str) -> None:
            raiz = ET.Element("testsuite", tests=str(self.testsRun),
                              failures=str(len(self.failures) + len(self.unexpectedSuccesses)),
                              errors=str(len(self.errors)),
                              skipped=str(len(self.skipped)))
            raiz.extend(self.casos)
            ET.ElementTree(raiz).write(ruta, encoding="utf-8", xml_declaration=True)

        startTest, stopTest = _comenzar, _parar
        addSuccess = _ok
        addFailure = _fallo
        addError = _error
        addSkip = _salto
        addExpectedFailure = _esperado
        addUnexpectedSuccess = _inesperado
        addSubTest = _subtest
        escribir = _escribir

    return _Resultado


def _paquete():
    import os, sys
    propio = os.path.dirname(os.path.abspath(__file__))
    if propio not in sys.path:
        sys.path.insert(0, propio)
    from python_parallel import _importar_paquete
    return _importar_paquete


def _suite(resto: list) -> tuple:
    """Como `python3 -m unittest`, sin `scripts.tests.X` (M-4287)."""
    import unittest
    cargador = unittest.TestLoader()
    banderas = [a for a in resto if a in ("-q", "-v", "-f")]
    args = [a for a in resto if a not in banderas]
    if args and args[0] == "discover":
        directorio, patron = ".", "test*.py"
        i = 1
        while i < len(args):
            a = args[i]
            if a in ("-s", "-t", "-p") and i + 1 < len(args):
                if a == "-s":
                    directorio = args[i + 1]
                elif a == "-p":
                    patron = args[i + 1]
                i += 2
            else:
                i += 1
        _paquete()(directorio)
        return cargador.discover(directorio, patron), banderas
    rutas = [a for a in args if a.endswith(".py")]
    if not rutas:
        rutas = [os.path.join(b, a + ".py") for a in args for b in sys.path
                 if os.path.isfile(os.path.join(b, a + ".py"))][:len(args)]
        if not rutas:
            return cargador.loadTestsFromNames(args), banderas
    for ruta in rutas:
        _paquete()(os.path.dirname(ruta))
    return unittest.TestSuite(cargador.discover(os.path.dirname(r) or ".", os.path.basename(r))
                              for r in rutas), banderas


def _correr(argv: list, suite=None) -> int:
    parser = argparse.ArgumentParser(prog="python_unittest correr")
    parser.add_argument("--junit", required=True, help="ruta del XML a escribir")
    parser.add_argument("--workers", default="1",
                        help="N de intérpretes: entero >= 1 o `auto` (núcleo de carga)")
    parser.add_argument("resto", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    import unittest
    sys.path.insert(0, os.getcwd())  # igual que `python3 -m unittest`: el cwd es raíz de imports
    resto = args.resto[1:] if args.resto and args.resto[0] == "--" else args.resto
    if suite is None:
        _asegurar_binario(resto)
    workers = _resolver_workers(args.workers)
    if workers > 1 and suite is None:
        # Los módulos (no los casos del proceso padre) se reparten en intérpretes
        # nuevos. `--workers 1` conserva la corrida histórica, sin subprocess.
        return _correr_paralelo(resto, args.junit, workers)
    suite, banderas = (suite, []) if suite is not None else _suite(resto)
    verbosidad = 2 if "-v" in banderas else (0 if "-q" in banderas else 1)
    resultado = unittest.TextTestRunner(stream=sys.stdout, verbosity=verbosidad, buffer=True,
                                        failfast="-f" in banderas, resultclass=_clase_resultado()).run(suite)
    resultado.escribir(args.junit)
    if resultado.testsRun == 0:
        return 5  # el mismo código que `python3 -m unittest` con suite vacía
    return 0 if resultado.wasSuccessful() else 1


# El reparto y el JUnit viven en python_parallel.py, junto a este adapter: el
# adapter solo resuelve el N con el comando del núcleo (`carga.py workers`).
def _ruta_nucleo() -> str:
    return os.path.join(os.path.dirname(os.path.abspath(__file__)), "python_parallel.py")


def _resolver_workers(valor: str) -> int:
    """`auto` lo decide el núcleo de carga; un entero, él mismo. Nunca < 1."""
    if valor == "auto":
        try:
            raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
            hecho = subprocess.run([sys.executable, "-m", "launcher.load", "workers"],
                                   cwd=os.path.join(raiz, "scripts"), capture_output=True, text=True, timeout=15)
            numero = int(hecho.stdout.strip())
        except (OSError, ValueError, subprocess.SubprocessError):
            numero = min(4, os.cpu_count() or 1)
    else:
        try:
            numero = int(valor)
        except (TypeError, ValueError):
            numero = 1
    # Un gate anidado ya corre en un intérprete hijo: no re-arranca N.
    if ("dw-paralelo-activo" in os.environ.get("PATH", "").split(os.pathsep)
            or os.environ.get("DW_PARALELO_ACTIVO") == "1"):
        return 1
    return max(1, numero)


def _directorio_tests(resto: list) -> str:
    """Directorio del paquete de tests, antes de repartir workers."""
    args = [a for a in resto if a not in ("-q", "-v", "-f")]
    if args and args[0] == "discover":
        for i, a in enumerate(args):
            if a == "-s" and i + 1 < len(args):
                return args[i + 1]
        return "."
    rutas = [a for a in args if a.endswith(".py")]
    return os.path.dirname(rutas[0]) or "." if rutas else ""


def _asegurar_binario(resto: list) -> None:
    """Paso explícito del gate: compila `relay` una vez por árbol, sin workers.

    Se invoca como script, no se importa: el `__init__` del paquete reclama el
    turno de la suite y los árboles de muestra de los tests del adapter no
    traen el helper (no compilan nada). El helper usa `build_cache.entorno`
    y un flock: si el binario ya está en el árbol, no hace nada.
    """
    helper = _helper_binario(_directorio_tests(resto))
    if helper:
        subprocess.run([sys.executable, helper], cwd=os.getcwd(),
                       check=True, timeout=1200)


def _helper_binario(directorio: str) -> str:
    """`binario_relay.py` del paquete de tests, subiendo desde `directorio`.

    `afectados` pasa rutas de módulos anidados (scripts/tests/unit/x/test_y.py):
    el helper vive en la raíz del paquete, no junto al módulo. Se sube mientras
    haya `__init__.py`: el paquete termina donde termina la cadena de `__init__`.
    """
    if not directorio:
        return ""
    actual = directorio
    while True:
        helper = os.path.join(actual, "binario_relay.py")
        if os.path.isfile(helper):
            return helper
        padre = os.path.dirname(os.path.abspath(actual))
        if (not os.path.isfile(os.path.join(actual, "__init__.py"))
                or padre == os.path.abspath(actual)):
            return ""
        actual = padre


def _correr_paralelo(resto: list, junit: str, n: int) -> int:
    return subprocess.run([sys.executable, _ruta_nucleo(), "--junit", junit,
                           "--workers", str(n), "--", *resto], cwd=os.getcwd()).returncode


def _config(raiz: str) -> dict:
    """Config del proyecto leída por el adapter; proyecto.toml manda."""
    datos = {}
    for nombre in (".scrum.toml", "scrum.toml", ".agent-relay/local.toml", ".agent-relay/proyecto.toml"):
        try:
            with open(os.path.join(raiz, nombre), "rb") as f:
                actual = tomllib.load(f)
        except (OSError, tomllib.TOMLDecodeError):
            continue
        tabla = actual.get("project")
        datos.update({**tabla, **actual} if isinstance(tabla, dict) else actual)
    return datos


def _junit_de_config(raiz: str) -> str | None:
    return _config(raiz).get("junit") or None


def _gate_siempre(project: str) -> list:
    return list(_config(project).get("gate_siempre") or ())


def _rojo(rutas: list) -> int:
    """`rojo {tests}`: corre los tests del PR sobre la base y deja el JUnit del contrato."""
    junit = _junit_de_config(os.getcwd())
    if isinstance(junit, (list, tuple)):
        # RUST-02 declara un JUnit por fase (`junit = [...]`); la corrida
        # sobre la base es Python: usa su JUnit, el primero (orden M-53).
        junit = junit[0] if junit else None
    if junit is None:
        print("rojo: junit no declarado en .agent-relay/proyecto.toml", file=sys.stderr)
        return 2
    # Mismo descubrimiento que `python3 -m unittest`: el cwd es raíz de imports,
    # y los subprocesos heredan la ruta (lo que antes armaba `dw.rojo._argv_rojo`).
    # Hermetic: only the tree root resolves; never inherit the launcher route.
    os.environ["PYTHONPATH"] = os.getcwd()
    return _correr(["--junit", junit, "--", *rutas])


# ---------------------------------------------------------------------------
# Selección de Python (GATE-FAIL-FAST enmienda 2): mudada de `dw/gate.py` sin
# cambiar su lógica. `git` y el lector de config son locales porque este
# adapter es un ejecutable autónomo, sin imports relativos del núcleo.
# ---------------------------------------------------------------------------


def _git(project, *args):
    hecho = subprocess.run(["git", "-C", project, *args], capture_output=True, text=True)
    if hecho.returncode:
        raise ValueError(f"git {' '.join(args)}: {hecho.stderr.strip()}")
    return hecho.stdout.strip()


def _lote_cat_file(project, rev, rutas):
    """Un solo `git cat-file --batch`: {ruta: texto} de las rutas que existen."""
    hecho = subprocess.run(["git", "-C", project, "cat-file", "--batch"],
                           input="".join(f"{rev}:{r}\n" for r in rutas).encode(),
                           capture_output=True)
    if hecho.returncode:
        raise ValueError("git cat-file --batch: " + hecho.stderr.decode(errors="replace").strip())
    salida, i, blobs = hecho.stdout, 0, {}
    for ruta in rutas:
        fin = salida.find(b"\n", i)
        if fin < 0:
            break
        cabecera = salida[i:fin]
        i = fin + 1
        if cabecera.endswith(b" missing"):
            continue
        tam = int(cabecera.rsplit(b" ", 1)[1])
        blobs[ruta] = salida[i:i + tam].decode("utf-8", "replace").strip()
        i += tam + 1
    return blobs


def _blobs(project, rev, rutas):
    """Blobs de `rev` en un solo `cat-file --batch`; {ruta: texto}.

    Ante un `git` doble que solo entiende `show` (tests de selección que
    inyectan su árbol), las lecturas siguen pasando por `_git`.
    """
    rutas = list(dict.fromkeys(rutas))
    if not rutas:
        return {}
    try:
        return _lote_cat_file(project, rev, rutas)
    except (OSError, ValueError, AssertionError):
        # `_git` doble o protocolo de tests sin procesos reales: sirve `_git`.
        pass
    blobs = {}
    for ruta in rutas:
        try:
            blobs[ruta] = _git(project, "show", f"{rev}:{ruta}")
        except ValueError:
            continue
    return blobs


def _forma_descubrimiento(comando: str | None) -> tuple | None:
    """(prefijo, banderas, dir_s) si el gate corre el adapter con `discover`."""
    import shlex
    if not comando:
        return None
    try:
        partes = shlex.split(comando)
    except ValueError:
        return None
    if "--" not in partes:
        if len(partes) < 4 or partes[1] != "-m" or partes[3] != "discover":
            return None
        banderas, dirdesc, i = [], ".", 4
        while i < len(partes):
            a = partes[i]
            if a in ("-q", "-v", "-f"):
                banderas.append(a); i += 1
            elif a == "-s" and i + 1 < len(partes):
                dirdesc = partes[i + 1]; i += 2
            else:
                return None
        if os.path.isabs(dirdesc):
            return None
        return partes[:3], banderas, dirdesc
    sep = partes.index("--")
    if "correr" not in partes[:sep] or "--junit" not in partes[:sep]:
        return None
    resto = partes[sep + 1:]
    if not resto or resto[0] != "discover":
        return None
    banderas = []
    dirdesc = "."
    i = 1
    while i < len(resto):
        a = resto[i]
        if a in ("-q", "-v", "-f"):
            banderas.append(a)
            i += 1
        elif a == "-s" and i + 1 < len(resto):
            dirdesc = resto[i + 1]
            i += 2
        else:
            return None
    if os.path.isabs(dirdesc):
        return None
    return partes[:sep], banderas, dirdesc


def _comando_incremental(comando: str | None, modulos: list) -> tuple | None:
    """(argv, dir_s) para correr solo `modulos`, o None si no se reescribe."""
    utiles = [m for m in modulos if m != "__init__"]
    if any(not m or not re.fullmatch(r"[A-Za-z_]\w*", m) for m in utiles):
        return None
    forma = _forma_descubrimiento(comando)
    if forma is None:
        return None
    prefijo, banderas, dirdesc = forma
    if " -- " in (comando or ""):
        return [*prefijo, "--", *banderas, *utiles], dirdesc
    return [*prefijo, *banderas, *utiles], dirdesc


def _imports_de(texto: str) -> set:
    """Top-level importados por un .py (ast; ante error de sintaxis: vacío)."""
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return set()
    nombres = set()
    for nodo in ast.walk(arbol):
        # Cada parte del nombre punteado ancla: `import launcher.load` y
        # `from worktree.state import x` llegan a `load.py` y `state.py`
        # (ESTRUCTURA movió los módulos a paquetes; antes solo contaba la raíz).
        if isinstance(nodo, ast.Import):
            for alias in nodo.names:
                nombres.update(alias.name.split("."))
        elif isinstance(nodo, ast.ImportFrom):
            if nodo.module:
                nombres.update(nodo.module.split("."))
            if not nodo.level or not nodo.module:
                for alias in nodo.names:
                    nombres.add(alias.name.split(".")[0])
    return nombres


SIEMPRE = "*"


def _dependencias_de(texto: str) -> set:
    """SELECCION-LEE-FUENTES: único lector de dependencias de la selección."""
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return set()
    deps = _imports_de(texto) | {Path(n.value).stem for n in ast.walk(arbol)
        if isinstance(n, ast.Constant) and isinstance(n.value, str)
        and re.fullmatch(r"[\w./-]+\.py", n.value)}
    # Punto fijo: nombres asignados desde __file__ o desde otro ya anclado.
    anclados, pares = set(), [(n.targets, n.value) for n in ast.walk(arbol)
                              if isinstance(n, ast.Assign)]
    while True:
        antes = len(anclados)
        for destinos, valor in pares:
            usados = {n.id for n in ast.walk(valor) if isinstance(n, ast.Name)}
            if "__file__" in usados or usados & anclados:
                anclados |= {n.id for d in destinos for n in ast.walk(d)
                             if isinstance(n, ast.Name)}
        if len(anclados) == antes: break
    compone = lambda n: any(
        (isinstance(x, ast.JoinedStr) and x.values and isinstance(x.values[-1], ast.Constant)
         and str(x.values[-1].value).endswith(".py"))
        or (isinstance(x, ast.BinOp) and isinstance(x.op, ast.Add)
            and isinstance(x.right, ast.Constant) and str(x.right.value).endswith(".py"))
        for x in ast.walk(n))
    for n in (n for n in ast.walk(arbol) if isinstance(n, ast.Call)):
        usados = {u.id for u in ast.walk(n) if isinstance(u, ast.Name)}
        if ("__file__" in usados or usados & anclados) and compone(n):
            return deps | {SIEMPRE}
    return deps


def _alcanza_de(deps, grafo, objetivo):
    """Punto fijo: desde las dependencias de un módulo hasta `objetivo` (stems)."""
    vistos, pila = set(), list(deps)
    while pila:
        actual = pila.pop()
        if actual in objetivo:
            return True
        if actual not in vistos:
            vistos.add(actual)
            pila.extend(grafo.get(actual, ()))
    return False


_CANDADO_GLOBAL_RE = re.compile(r"^CANDADO_GLOBAL\s*=\s*True\b", re.MULTILINE)


def _stems_globales(project: str, revs, solo_tests_bajo: str | None = None,
                    blobs=None, pys=None) -> set:
    """Stems con `CANDADO_GLOBAL = True`, leidos del commit."""
    revs = [revs] if isinstance(revs, str) else revs
    prefijo = "" if solo_tests_bajo in (None, ".", "./") else solo_tests_bajo.rstrip("/") + "/"

    def _test_bajo(ruta):
        return (ruta.startswith(prefijo) and "/" not in ruta[len(prefijo):]
                and Path(ruta).name.startswith("test"))

    stems = set()
    for rev in revs:
        if blobs is not None and len(revs) == 1:
            listado, contenido = pys or [], blobs
        else:
            try:
                listado = [l for l in _git(project, "ls-tree", "-r", "--name-only", rev).splitlines()
                           if l.strip().endswith(".py")]
            except ValueError:
                continue
            if solo_tests_bajo is not None:
                listado = [r for r in listado if _test_bajo(r)]
            contenido = _blobs(project, rev, listado)
        for ruta in listado:
            if solo_tests_bajo is not None and not _test_bajo(ruta):
                continue
            texto = contenido.get(ruta)
            if texto is None:
                continue
            if _CANDADO_GLOBAL_RE.search(texto):
                stems.add(Path(ruta).stem)
    return stems


def _compartidos(project: str) -> set:
    """Globs declarados en `compartidos` de la config del proyecto; sin valor oculto."""
    return set(_config(project).get("compartidos") or ())


def _nombre_test(ruta: str, prefijo: str) -> str:
    """Nombre con puntos bajo `prefijo`: raíz `test_x`, sub `unit.core.test_x`."""
    rel = ruta[len(prefijo):] if ruta.startswith(prefijo) else ruta
    return rel[:-3].replace("/", ".") if rel.endswith(".py") else rel.replace("/", ".")


# GATE-SELECCION-PUENTE: en un test unitario el puente no lanza el binario
# (doble común de scripts/tests, PUENTE-DOBLE-UNITARIOS + TESTS-CARGA), así que
# un diff en `crates/` solo puede romper un test marcado de integración que
# alcanza el binario (`rust_puente`, `binario_relay`). Sin lista de crates:
# todo crate cuenta igual, y la marca la pone el propio test. Antes, cualquier
# diff Rust marcaba a todo alcanzador de `rust_puente` (~4.500 tests).
_ALCANZAN_BINARIO = frozenset({"rust_puente", "binario_relay"})
_MARCA_INTEGRACION_RE = re.compile(r"^\s*@(?:integracion|salta_en_rapido)\b", re.MULTILINE)


def _marcado_integracion(texto: str | None) -> bool:
    """El test lleva la marca @integracion (scripts/tests/integracion.py)."""
    return bool(texto) and bool(_MARCA_INTEGRACION_RE.search(texto))


def _modulos_afectados(project: str, base: str, head: str, dirdesc: str) -> tuple:
    """(módulos | None, motivo), nombres con puntos; nunca escala a la completa."""
    cambiados = [l for l in _git(project, "diff", "--name-only", "--no-renames", base, head).splitlines()
                 if l.strip()]
    # ACOTADA-ANCLAS: solo los .py tocados nombran módulos. El stem de un
    # no-Python (crates/.../main.rs → `main`) colisionaba con un .py intacto
    # (core/main.py) y elegía a todos sus importadores sin que nada de lo que
    # cargan hubiera cambiado (RUST-IDIOMA 1ff61d96: 597/631). Los crates
    # entran por la regla del puente (RUST-22), no por el stem.
    anclas = {Path(c).stem for c in cambiados if c.endswith(".py")}
    try:
        pys = [l for l in _git(project, "ls-tree", "-r", "--name-only", head).splitlines()
               if l.strip().endswith(".py")]
    except ValueError:
        return None, "no se pudo listar el árbol al head"
    blobs = _blobs(project, head, pys)
    siempre = list(_gate_siempre(project))
    if falta := next((r for r in siempre if r not in pys), None):
        return None, f"gate_siempre: ruta inexistente {falta}"
    importa = {ruta: _dependencias_de(texto) for ruta, texto in blobs.items()}
    # ACOTADA: sin unión por stem. Varios .py con el mismo stem en paquetes
    # distintos (core/thresholds.py y observe/dream_parts/thresholds.py;
    # worktree/state.py y dream_parts/state.py; los harness.py; cada
    # __init__.py) fundían sus imports en un solo nodo: todo test que
    # importaba el homónimo inocente (mailbox.py importa core.thresholds,
    # que nunca alcanza pulse) heredaba las vías del homónimo acoplado
    # (dream_parts/thresholds.py importa observe.pulse) y la entrega corría
    # el 98 % (PANEL-USD-MES eb6e73fa: 620/630). Solo se atraviesan stems
    # que nombran un único archivo: el import nombra ese archivo sin
    # ambigüedad. El match directo (el test nombra lo tocado) sigue del lado
    # del recall.
    por_stem: dict = {}
    for ruta in importa:
        por_stem.setdefault(Path(ruta).stem, []).append(ruta)
    unicos = {stem for stem, rutas in por_stem.items() if len(rutas) == 1}
    grafo = {}
    for ruta, imps in importa.items():
        if Path(ruta).stem in unicos:
            grafo.setdefault(Path(ruta).stem, set()).update(imps)
    globales = _stems_globales(project, head, blobs=blobs, pys=pys)
    prefijo = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"

    def _nombre(ruta: str) -> str:
        # Los tests bajo --dir se nombran con puntos; el resto conserva el stem
        # de siempre, que es lo que comparten las anclas y CANDADO_GLOBAL.
        if ruta.startswith(prefijo) and Path(ruta).name.startswith("test"):
            return _nombre_test(ruta, prefijo)
        return Path(ruta).stem

    alcanzados = set(anclas) | {_nombre(r) for r, imps in importa.items() if imps & anclas}
    tests = {r: imps for r, imps in importa.items()
             if r.startswith(prefijo) and Path(r).name.startswith("test")}
    nombres = {r: _nombre_test(r, prefijo) for r in tests}
    elegidos = {nombre for r, nombre in nombres.items() if nombre in alcanzados}
    # GATE-ENTREGA-ACOTADA: solo importadores directos; la cadena transitiva
    # elegía 595/634 módulos (RUST-42 R2). La completa la corre `mergear`.
    if any(c.startswith("crates/") for c in cambiados):
        # RUST-22, acotado por GATE-SELECCION-PUENTE: solo el test de
        # integración ejecuta el binario; el unitario usa el doble.
        elegidos |= {n for r, n in nombres.items()
                     if _marcado_integracion(blobs.get(r))
                     and _alcanza_de(importa[r], grafo, _ALCANZAN_BINARIO)}
    # GATE-SELECTOR-SUBCARPETA: un test bajo subcarpeta no está en `alcanzados`
    # (su nombre punteado no es su stem), así que se siembra por su nombre
    # punteado. Un cambio de producción no agrega nada aquí: el resto de la
    # selección sigue exactamente igual.
    elegidos |= {nombres[r] for r in tests if r in cambiados}
    paquete = Path(dirdesc.rstrip("/")).name
    if elegidos:
        # BOOTSTRAP-SELECCION: `test_dev_worktree.py` fija que la selección
        # incluya el módulo que importa el paquete; el chokepoint ya carga el
        # paquete por su cuenta, pero quitar esto rompe ese candado (G-898).
        elegidos |= {nombres[r] for r, imps in tests.items() if paquete in imps}
        elegidos |= {nombres[r] for r, imps in tests.items() if SIEMPRE in imps}
        elegidos |= {nombres[r] for r in tests if Path(r).stem in globales}
    # GATE-SIEMPRE: también si el cambio no toca ningún test (caso de los dos PRs).
    elegidos |= {_nombre_test(r, prefijo) for r in siempre}
    return sorted(elegidos), None


def _afectados(argv: list) -> int:
    parser = argparse.ArgumentParser(prog="python_unittest afectados")
    parser.add_argument("--junit", required=True)
    parser.add_argument("--base", default=None)
    parser.add_argument("--head", default=None)
    parser.add_argument("--dir", default="scripts/tests")
    args = parser.parse_args(argv)
    base = args.base or os.environ.get("GATE_BASE")
    head = args.head or os.environ.get("GATE_HEAD")
    if not base or not head:
        print("afectados: GATE_BASE y GATE_HEAD son obligatorios", file=sys.stderr)
        return 2
    elegidos, motivo = _modulos_afectados(os.getcwd(), base, head, args.dir)
    print(f"[afectados] {' '.join(elegidos or []) or (motivo or 'sin módulos afectados')}")
    if motivo and motivo.startswith("gate_siempre:"):
        print(motivo, file=sys.stderr)
        return 2
    rutas = [os.path.join(args.dir, *m.split(".")) + ".py" for m in elegidos]
    return _correr(["--junit", args.junit, "--workers", "auto", "--", *rutas])



def _reglas(argv: list) -> int:
    """Solo `gate_siempre`: las reglas tempranas que `entregar` corre en sincronia."""
    parser = argparse.ArgumentParser(prog="python_unittest reglas")
    parser.add_argument("--junit", required=True)
    parser.add_argument("--dir", default="scripts/tests")
    # Mismo contrato que `correr`: la config del proyecto lo declara (gate_reglas).
    parser.add_argument("--workers", default="auto")
    args = parser.parse_args(argv)
    siempre = list(_gate_siempre(os.getcwd()))
    if falta := next((r for r in siempre if not os.path.isfile(r)), None):
        print(f"gate_siempre: ruta inexistente {falta}", file=sys.stderr)
        return 2
    prefijo = "" if args.dir in (".", "./") else args.dir.rstrip("/") + "/"
    elegidos = sorted({_nombre_test(r, prefijo) for r in siempre})
    print(f"[reglas] {' '.join(elegidos) or 'sin reglas'}")
    if not elegidos:
        return 0
    rutas = [os.path.join(args.dir, *m.split(".")) + ".py" for m in elegidos]
    return _correr(["--junit", args.junit, "--workers", args.workers, "--", *rutas])


def _main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if not argv:
        print("uso: python_unittest.py correr --junit RUTA [--workers 1|3|auto] -- discover -s DIR | "
              "afectados --junit RUTA | reglas --junit RUTA | rojo {tests}", file=sys.stderr)
        return 2
    modo, resto = argv[0], argv[1:]
    if modo == "correr":
        return _correr(resto)
    if modo == "afectados":
        return _afectados(resto)
    if modo == "reglas":
        return _reglas(resto)
    if modo == "rojo":
        return _rojo(resto)
    print(f"modo desconocido: {modo}", file=sys.stderr)
    return 2


def __getattr__(nombre):
    """PEP 562: compatibilidad con el consumidor externo que aún pide
    `adaptador._Resultado` (scripts/tests/test_dev_worktree.py). Perezoso:
    unittest se importa solo al acceder al nombre, nunca al importar el módulo."""
    if nombre == "_Resultado":
        return _clase_resultado()
    raise AttributeError(f"module {__name__!r} has no attribute {nombre!r}")


if __name__ == "__main__":
    raise SystemExit(_main())
