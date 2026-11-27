#!/usr/bin/env python3
"""Runner de unittest que deja un JUnit XML (solo biblioteca estándar).

`correr --junit RUTA -- discover -s DIR` (o una lista de módulos) corre unittest
con el mismo descubrimiento y orden que `python3 -m unittest`, y escribe un
`testsuite` con un `testcase` por test. El código de salida es el de unittest.

Cómo emitir JUnit (JUNIT-OBLIGATORIO, alcance 3)
------------------------------------------------
El gate exige la capacidad `resultados`: declara en `.scrum.toml` la MISMA ruta
que pasas a `--junit`. Sin `junit` el gate termina en error aunque la suite
pase; con `junit` declarado, un XML ausente, inválido o vacío es rojo de
infraestructura, nunca verde:

    # .scrum.toml
    gate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests"
    junit = "reports/junit.xml"

    $ python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s scripts/tests

El XML se escribe al terminar la corrida, con `failure`/`error` por caso
fallido; el gate lee ahí el conteo y los nombres, no las líneas `FAIL:`/`ERROR:`
del log. Un proyecto sin JUnit nativo debe usar este adapter (o emitir el mismo
contrato XML) para que el gate pueda dar un veredicto.
"""
from __future__ import annotations

import argparse
import os
import sys
import time
import tomllib
import unittest
import xml.etree.ElementTree as ET


class _Resultado(unittest.TextTestResult):
    """TextTestResult que acumula casos para volcarlos a JUnit."""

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

    startTest = _comenzar
    addSuccess = _ok
    addFailure = _fallo
    addError = _error
    addSkip = _salto
    addExpectedFailure = _esperado
    addUnexpectedSuccess = _inesperado
    addSubTest = _subtest
    escribir = _escribir


def _suite(resto: list) -> tuple:
    """Igual que `python3 -m unittest`: discover -s DIR o lista de módulos."""
    cargador = unittest.TestLoader()
    if resto and resto[0] == "discover":
        directorio, patron = ".", "test*.py"
        i = 1
        while i < len(resto):
            a = resto[i]
            if a in ("-s", "-t", "-p") and i + 1 < len(resto):
                if a == "-s":
                    directorio = resto[i + 1]
                elif a == "-p":
                    patron = resto[i + 1]
                i += 2
            else:
                i += 1
        banderas = [a for a in resto if a in ("-q", "-v", "-f", "-b")]
        return cargador.discover(directorio, patron), banderas
    banderas = [a for a in resto if a in ("-q", "-v", "-f", "-b")]
    return cargador.loadTestsFromNames([a for a in resto if a not in banderas]), banderas


def _correr(argv: list, suite=None) -> int:
    parser = argparse.ArgumentParser(prog="python_unittest correr")
    parser.add_argument("--junit", required=True, help="ruta del XML a escribir")
    parser.add_argument("resto", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    sys.path.insert(0, os.getcwd())  # igual que `python3 -m unittest`: el cwd es raíz de imports
    resto = args.resto[1:] if args.resto and args.resto[0] == "--" else args.resto
    suite, banderas = (suite, []) if suite is not None else _suite(resto)
    verbosidad = 2 if "-v" in banderas else (0 if "-q" in banderas else 1)
    resultado = unittest.TextTestRunner(stream=sys.stdout, verbosity=verbosidad,
                                        resultclass=_Resultado).run(suite)
    resultado.escribir(args.junit)
    if resultado.testsRun == 0:
        return 5  # el mismo código que `python3 -m unittest` con suite vacía
    return 0 if resultado.wasSuccessful() else 1


def _junit_de_config(raiz: str) -> str | None:
    """La ruta del JUnit del contrato; la lee el adaptador, no el núcleo."""
    for nombre in (".scrum.toml", "scrum.toml"):
        try:
            with open(os.path.join(raiz, nombre), "rb") as f:
                datos = tomllib.load(f)
        except (OSError, tomllib.TOMLDecodeError):
            continue
        tabla = datos.get("project")
        if isinstance(tabla, dict):
            datos = {**tabla, **datos}
        return datos.get("junit") or None
    return None


def _rojo(rutas: list) -> int:
    """`rojo {tests}`: corre los tests del PR sobre la base y deja el JUnit del contrato."""
    junit = _junit_de_config(os.getcwd())
    if junit is None:
        print("rojo: junit no declarado en .scrum.toml", file=sys.stderr)
        return 2
    # Mismo descubrimiento que `python3 -m unittest`: el cwd es raíz de imports,
    # y los subprocesos heredan la ruta (lo que antes armaba `dw.rojo._argv_rojo`).
    os.environ["PYTHONPATH"] = os.pathsep.join(
        [p for p in [os.getcwd(), os.environ.get("PYTHONPATH", "")] if p])
    # ROJO-COMO-DISCOVER: cada test se carga como lo carga el gate canónico
    # (`discover -s <su carpeta>`), no como `scripts.tests.X`: el paquete
    # ejecutaría `tests/__init__.py`, que el gate nunca importa (M-4287).
    cargador = unittest.TestLoader()
    suite = unittest.TestSuite(cargador.discover(os.path.dirname(r) or ".", os.path.basename(r))
                               for r in rutas)
    return _correr(["--junit", junit], suite)


def _main(argv=None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if not argv:
        print("uso: python_unittest.py correr --junit RUTA -- discover -s DIR | modulos...",
              file=sys.stderr)
        return 2
    if argv[0] == "correr":
        return _correr(argv[1:])
    if argv[0] == "rojo":
        return _rojo(argv[1:])
    print("uso: python_unittest.py correr ... | rojo {tests}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(_main())
