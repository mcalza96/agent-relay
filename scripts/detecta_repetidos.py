#!/usr/bin/env python3
"""Aviso informativo de tests repetidos por herencia y aserciones triviales.

Dos revisiones, el mismo auditor:

    detecta_repetidos.py audita <ruta>...
    detecta_repetidos.py entrega --base <sha> --head <sha> [--repo <dir>]

`audita` revisa un snapshot (archivos o directorios con *.py). `entrega`
compara la base con el head de una entrega y publica el delta. Ambas usan
SHAs completos, emiten regla y ubicaciones en orden estable y distinguen un
fallo de analisis de un analisis sin hallazgos. El aviso es informativo:
sale 0 aunque haya hallazgos; sale 2 solo si el analisis fallo.

Reglas:

* HEREDADO-DUPLICADO: una subclase TestCase que no redefine un metodo
  test_* lo hereda y discovery lo vuelve a recoger con la misma
  preparacion (setUp/setUpClass resueltos al mismo origen). Incluye el
  caso en que la subclase agrega tests nuevos o cambia la jerarquia:
  los heredados no redefinidos se siguen recogiendo dos veces.
* ASERCION-TRIVIAL: `assert True`, `self.assertTrue(True)` y su familia
  constante (`assertFalse(False)`). Un metodo que delega en un helper
  de asercion es valido y no se marca.

Controles negativos (no son hallazgos): un fixture distinto en la
subclase (su propio setUp), un caso con el mismo nombre en otra clase
sin herencia, y literales que prueban un limite distinto.

No ejecuta el codigo analizado: todo es `ast` sobre el texto. Sin
dependencias nuevas, solo stdlib.

Quedan fuera del primer alcance: herencia multiple (C3), bases
importadas de fuera del arbol revisado (no se resuelven: ni hallazgo
ni silencio falso, se documentan como limite), tests generados
dinamicamente (`setattr`, `load_tests`, metaclases) y redefiniciones
que llaman a `super()` (corren una vez: no duplican).
"""
from __future__ import annotations

import argparse
import ast
import subprocess
import sys
from collections import Counter
from dataclasses import dataclass, field

REGLAS = ("HEREDADO-DUPLICADO", "ASERCION-TRIVIAL")
PREPARACION = ("setUp", "setUpClass")


@dataclass
class Hallazgo:
    regla: str
    ruta: str
    linea: int
    simbolo: str
    detalle: str

    def linea_informe(self) -> str:
        return f"{self.regla} {self.ruta}:{self.linea} {self.simbolo} {self.detalle}"


@dataclass
class Clase:
    nombre: str
    ruta: str
    bases: list[str] = field(default_factory=list)
    propios: dict[str, int] = field(default_factory=dict)  # metodo -> linea
    excluidos: set[str] = field(default_factory=set)  # test_* anulado con None
    es_test: bool = False


def _base_nombre(nodo: ast.expr) -> str | None:
    if isinstance(nodo, ast.Name):
        return nodo.id
    if isinstance(nodo, ast.Attribute):
        return nodo.attr
    return None


def clases_en(arbol: ast.AST, ruta: str) -> dict[str, Clase]:
    clases: dict[str, Clase] = {}
    for nodo in arbol.body:
        if not isinstance(nodo, ast.ClassDef):
            continue
        info = Clase(nombre=nodo.name, ruta=ruta,
                     bases=[b for b in (_base_nombre(b) for b in nodo.bases) if b])
        for item in nodo.body:
            if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
                info.propios.setdefault(item.name, item.lineno)
            elif isinstance(item, ast.Assign) and isinstance(item.value, ast.Constant) \
                    and item.value.value is None:
                for destino in item.targets:
                    if isinstance(destino, ast.Name) and destino.id.startswith("test"):
                        info.excluidos.add(destino.id)
            elif isinstance(item, ast.AnnAssign) and isinstance(item.value, ast.Constant) \
                    and item.value.value is None and isinstance(item.target, ast.Name) \
                    and item.target.id.startswith("test"):
                info.excluidos.add(item.target.id)
        clases[nodo.name] = info
    return clases


def marcar_test(clases: dict[str, Clase]) -> None:
    cambio = True
    while cambio:
        cambio = False
        for info in clases.values():
            if info.es_test:
                continue
            for base in info.bases:
                if base == "TestCase" or (base in clases and clases[base].es_test):
                    info.es_test = True
                    cambio = True
                    break


def origen(clases: dict[str, Clase], nombre: str, metodo: str) -> str | None:
    """Clase del arbol donde se define `metodo` para `nombre` (``None``: fuera)."""
    visto: set[str] = set()
    actual: str | None = nombre
    while actual and actual not in visto:
        visto.add(actual)
        info = clases.get(actual)
        if info is None:
            return None
        if metodo in info.propios:
            return actual
        siguientes = [b for b in info.bases if b in clases]
        if len(siguientes) != 1:
            return None if siguientes else None
        actual = siguientes[0]
    return None


def tests_resueltos(clases: dict[str, Clase], nombre: str) -> dict[str, str]:
    """test_* visible desde `nombre` -> clase donde se define."""
    resueltos: dict[str, str] = {}
    orden: list[str] = []
    visto: set[str] = set()
    actual: str | None = nombre
    while actual and actual not in visto:
        visto.add(actual)
        info = clases.get(actual)
        if info is None:
            break
        orden.append(actual)
        siguientes = [b for b in info.bases if b in clases]
        actual = siguientes[0] if len(siguientes) == 1 else None
    for clase in reversed(orden):
        for metodo in clases[clase].excluidos:
            resueltos.pop(metodo, None)
        for metodo in clases[clase].propios:
            if metodo.startswith("test"):
                resueltos[metodo] = clase
    return resueltos


def heredados(clases: dict[str, Clase]) -> list[Hallazgo]:
    out: list[Hallazgo] = []
    for info in clases.values():
        if not info.es_test:
            continue
        internas = [b for b in info.bases if b in clases and clases[b].es_test]
        if len(internas) != 1:
            continue  # multiple o externa: fuera del primer alcance
        base = internas[0]
        prep_sub = tuple(origen(clases, info.nombre, m) for m in PREPARACION)
        prep_base = tuple(origen(clases, base, m) for m in PREPARACION)
        if prep_sub != prep_base:
            continue  # fixture distinto: control negativo
        for metodo, definida in sorted(tests_resueltos(clases, base).items()):
            if metodo in info.propios or metodo in info.excluidos:
                continue  # redefinido o anulado con None: corre una vez o cero
            linea = info.propios.get(metodo, clases[base].propios.get(metodo, 0))
            sub_info = clases[info.nombre]
            out.append(Hallazgo("HEREDADO-DUPLICADO", sub_info.ruta, linea,
                                f"{info.nombre}.{metodo}",
                                f"heredado de {definida} con la misma preparacion"))
    return out


def _es_constante(nodo: ast.expr) -> bool:
    return isinstance(nodo, ast.Constant)


def triviales(arbol: ast.AST, ruta: str) -> list[Hallazgo]:
    out: list[Hallazgo] = []
    pila: list[str] = ["<modulo>"]

    def visita(nodo: ast.AST) -> None:
        if isinstance(nodo, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            pila.append(nodo.name)
            for hijo in ast.iter_child_nodes(nodo):
                visita(hijo)
            pila.pop()
            return
        if isinstance(nodo, ast.Assert):
            prueba = nodo.test
            if _es_constante(prueba) and bool(prueba.value):
                out.append(Hallazgo("ASERCION-TRIVIAL", ruta, nodo.lineno,
                                    ".".join(pila[1:]), "assert con constante verdadera"))
        elif isinstance(nodo, ast.Expr) and isinstance(nodo.value, ast.Call):
            llamada = nodo.value
            func = llamada.func
            nombre = func.attr if isinstance(func, ast.Attribute) else None
            args = llamada.args
            if nombre == "assertTrue" and len(args) == 1 \
                    and _es_constante(args[0]) and bool(args[0].value):
                out.append(Hallazgo("ASERCION-TRIVIAL", ruta, nodo.lineno,
                                    ".".join(pila[1:]), "assertTrue con constante verdadera"))
            elif nombre == "assertFalse" and len(args) == 1 \
                    and _es_constante(args[0]) and not bool(args[0].value):
                out.append(Hallazgo("ASERCION-TRIVIAL", ruta, nodo.lineno,
                                    ".".join(pila[1:]), "assertFalse con constante falsa"))
        for hijo in ast.iter_child_nodes(nodo):
            visita(hijo)

    for hijo in arbol.body:
        visita(hijo)
    return out


def analiza_fuente(texto: str, ruta: str) -> tuple[list[Hallazgo], list[str]]:
    try:
        arbol = ast.parse(texto)
    except SyntaxError as exc:
        return [], [f"{ruta}:{exc.lineno}: no se pudo analizar: {exc.msg}"]
    clases = clases_en(arbol, ruta)
    marcar_test(clases)
    return sorted(heredados(clases) + triviales(arbol, ruta),
                  key=lambda h: (h.regla, h.ruta, h.linea, h.simbolo)), []


def analiza_archivo(ruta: str) -> tuple[list[Hallazgo], list[str]]:
    try:
        with open(ruta, encoding="utf-8") as f:
            texto = f.read()
    except OSError as exc:
        return [], [f"{ruta}: no se pudo leer: {exc}"]
    hallazgos, errores = analiza_fuente(texto, ruta)
    return hallazgos, errores


def recolecta(rutas: list[str]) -> list[str]:
    import os
    archivos: list[str] = []
    for ruta in rutas:
        if os.path.isdir(ruta):
            for raiz, _, nombres in os.walk(ruta):
                for nombre in nombres:
                    if nombre.endswith(".py"):
                        archivos.append(os.path.join(raiz, nombre))
        elif ruta.endswith(".py"):
            archivos.append(ruta)
    return sorted(archivos)


def git(repo: str, *args: str) -> str:
    proc = subprocess.run(["git", "-C", repo, *args], capture_output=True,
                          text=True, timeout=60)
    if proc.returncode != 0:
        raise ValueError(f"git {' '.join(args)}: {proc.stderr.strip()}")
    return proc.stdout


def cmd_audita(argv: argparse.Namespace) -> int:
    archivos = recolecta(argv.rutas)
    if not archivos:
        print("audita: sin archivos .py en las rutas dadas")
        return 2
    hallazgos: list[Hallazgo] = []
    errores: list[str] = []
    for ruta in archivos:
        h, e = analiza_archivo(ruta)
        hallazgos.extend(h)
        errores.extend(e)
    if errores:
        for linea in sorted(errores):
            print(f"FALLO-DE-ANALISIS {linea}")
        return 2
    if not hallazgos:
        print(f"sin hallazgos: {len(archivos)} archivos revisados")
        return 0
    for h in hallazgos:
        print(h.linea_informe())
    print(f"aviso informativo: {len(hallazgos)} hallazgos en {len(archivos)} archivos")
    return 0


def cmd_entrega(argv: argparse.Namespace) -> int:
    try:
        base = git(argv.repo, "rev-parse", argv.base).strip()
        head = git(argv.repo, "rev-parse", argv.head).strip()
    except ValueError as exc:
        print(f"FALLO-DE-ANALISIS {exc}")
        return 2
    print(f"base {base}")
    print(f"head {head}")
    try:
        crudo = git(argv.repo, "diff", "--name-only", "-z", f"{base}..{head}")
    except ValueError as exc:
        print(f"FALLO-DE-ANALISIS {exc}")
        return 2
    cambiados = [p for p in crudo.split("\x00") if p]
    objetivos = sorted(p for p in cambiados if p.endswith(".py"))
    if not objetivos:
        print("sin hallazgos: la entrega no cambia archivos .py")
        return 0
    errores: list[str] = []
    antes: list[Hallazgo] = []
    ahora: list[Hallazgo] = []
    for ruta in objetivos:
        for ref, destino in ((base, antes), (head, ahora)):
            try:
                texto = git(argv.repo, "show", f"{ref}:{ruta}")
            except ValueError:
                continue  # el archivo no existe en esa revision
            h, e = analiza_fuente(texto, f"{ruta}@{ref[:12]}")
            destino.extend(h)
            errores.extend(e)
    if errores:
        for linea in sorted(errores):
            print(f"FALLO-DE-ANALISIS {linea}")
        return 2
    if not ahora and not antes:
        print(f"sin hallazgos: {len(objetivos)} archivos .py revisados")
        return 0
    for h in sorted(ahora, key=lambda h: (h.regla, h.ruta, h.linea, h.simbolo)):
        print(h.linea_informe())

    def _clave(h: Hallazgo) -> tuple[str, str, str]:
        ruta = h.ruta.rsplit("@", 1)[0] if "@" in h.ruta else h.ruta
        return (h.regla, h.simbolo, ruta)

    pendientes = Counter(_clave(h) for h in antes)
    nuevos = []
    for h in ahora:
        clave = _clave(h)
        if pendientes[clave] > 0:
            pendientes[clave] -= 1
        else:
            nuevos.append(h)
    resto = len(ahora) - len(nuevos)
    print(f"aviso informativo: {len(ahora)} hallazgos en head "
          f"({len(nuevos)} nuevos, {resto} heredados de base)")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="modo", required=True)
    a = sub.add_parser("audita", help="revisa un snapshot de archivos o directorios")
    a.add_argument("rutas", nargs="+")
    a.set_defaults(func=cmd_audita)
    e = sub.add_parser("entrega", help="compara la base con el head de una entrega")
    e.add_argument("--base", required=True)
    e.add_argument("--head", required=True)
    e.add_argument("--repo", default=".")
    e.set_defaults(func=cmd_entrega)
    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
