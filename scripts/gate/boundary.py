#!/usr/bin/env python3
"""Frontera núcleo/adapter: ocho reglas sobre el árbol, sin subprocesos.

Una sola función (`violaciones`) recorre el árbol; `crece` compara la deuda
congelada contra la deuda de la base. Todo es AST y texto, con rutas posix
normalizadas para que CI corra igual en Windows.

Las capas se derivan de la ruta, no de listas de harness:
`scripts/` (núcleo, con `harness.py` como puerto y `tests/` aparte) y
`adapters/<harness>/` (adapter) / `adapters/lib/` (núcleo JS). Los directorios
de primer nivel ajenos a ese par (`.github`, `references`, ...) no son código
gobernado y quedan fuera.
"""
from __future__ import annotations

import ast, core.paths as _paths
import json
import os
import posixpath
import re
import subprocess
import sys
from pathlib import Path

# El gate carga este archivo por ruta desde un árbol temporal, sin scripts/
# en sys.path (igual que hace relay.py). La tabla única está en ese árbol.
sys.path.insert(0, str(_paths.SCRIPTS))
from core.layout import LAYERS, MODULES  # tabla única (ESTRUCTURA-BASE)
# lector único de tiempos y contrato del gate
from core import receipt_contract as contrato

TOPE_NUCLEO = 1000
TOPE_ADAPTER = 600
# TESTS-TRINQUETE: el método de tests se cumple solo. Mismo motor, reglas T.
TOPE_TEST_MS = 10          # decidido por el dueño 2026-11-24 00:1x
VENTANA_TEST = 5           # mediana de las últimas 5 corridas
# R3 (M-1466): el tope y el conjunto versionado se mueven tal cual desde
# test_harness_tope.py, que se borra; test_tope_al_mergear solo cambia el import.
TOPE = TOPE_NUCLEO
SCRIPTS = str(_paths.SCRIPTS)


def _ruta_nueva(clave: str) -> str:
    """Ruta posix del código nuevo de un módulo, según la tabla única."""
    paquete, nuevo = MODULES[clave]
    nombre = "__init__.py" if nuevo == "__init__" else nuevo + ".py"
    return f"scripts/{paquete}/{nombre}"


CAPAS_NUCLEO = frozenset({"", "dw", "hooks"}) | frozenset(LAYERS)
IDENT = frozenset({"id", "name", "attr", "arg", "module"})

# Enseñar en el rechazo: una sola fuente, el registro de REGLAS-COMO-TESTS en
# `.agent-relay/proyecto.toml`. `conciliar` agrega la receta al detalle de la
# violación sin deuda, así el rechazo de `registrar-pr` la muestra sin tocar su
# capa de git. El núcleo no guarda copia de las recetas.
def ensenanza(regla: str) -> str:
    try:
        return contrato.ensenanza(str(_paths.REPO), regla)
    except (OSError, ValueError):
        return ""


def marcadores(raiz: Path | str) -> dict[str, tuple[str, ...]]:
    """Marcador de comentario por extensión, leído de `[lineas]` de la config.

    TOPES-POR-COHESION fase 2: el núcleo no nombra lenguaje; la tabla
    `comentario` la declara el proyecto. Sin tabla no hay marcadores y se
    cuentan todas las líneas no vacías, como antes.
    """
    try:
        datos = contrato.leer(str(raiz))
    except (OSError, ValueError):
        return {}
    tabla = datos.get("lineas", {}) or {}
    brutos = tabla.get("comentario", {}) if isinstance(tabla, dict) else None
    if not isinstance(brutos, dict):
        return {}
    return {str(ext): (tuple(m) if isinstance(m, list) else (str(m),))
            for ext, m in brutos.items() if isinstance(ext, str) and m}


def lineas_codigo(texto: str, marcas: tuple[str, ...] = ()) -> int:
    """Líneas de código: no vacías y no solo-comentario (marcas de la config)."""
    return sum(1 for linea in texto.splitlines()
               if linea.strip() and not any(linea.strip().startswith(m) for m in marcas))


def lineas_de(raiz: Path | str, rel: str) -> int:
    """Conteo R5 de `rel` con la config de `raiz`: reemplazo nombrado de los topes literales."""
    raiz = Path(raiz)
    ruta = raiz / rel
    return lineas_codigo(_leer(ruta), marcadores(raiz).get(ruta.suffix, ()))


def tope_de(raiz: Path | str, rel: str, deuda: str | None = None) -> int:
    """Tope R5 vigente de `rel`: el congelado si tiene entrada, o el absoluto."""
    raiz = Path(raiz)
    if deuda is None:
        ruta = raiz / "scripts" / "frontera.txt"
        deuda = _leer(ruta) if ruta.is_file() else None
    for (regla, ruta_deuda, detalle) in parse_deuda(deuda):
        if regla == "R5" and ruta_deuda == rel and detalle.isdigit():
            return int(detalle)
    return TOPE_NUCLEO if rel.startswith("scripts/") else TOPE_ADAPTER


def tope_registro(raiz: Path | str) -> int:
    """Tope de líneas de `frontera.txt`, declarado en la config (no en el test)."""
    try:
        valor = contrato.leer(str(raiz)).get("topes", {}).get("frontera_lineas")
    except (OSError, ValueError):
        valor = None
    return int(valor) if isinstance(valor, int) else 0


def componentes(texto: str) -> int:
    """LCOM4 aproximado por AST: componentes conexos entre funciones.

    Arista cuando dos funciones comparten un nombre de módulo (global) que
    leen/escriben, o cuando una llama a la otra por nombre. Sin ejecutar código
    y sin reloj: es una medida estructural, no un veredicto.
    """
    try:
        arbol = ast.parse(texto)
    except SyntaxError:
        return 0
    funcs = [n for n in ast.walk(arbol) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))]
    nombres = {f.name for f in funcs}
    glob = {n.id for n in ast.walk(arbol) if isinstance(n, ast.Name)}
    usos, grafo = [], {i: set() for i in range(len(funcs))}
    for i, fn in enumerate(funcs):
        locales = set()
        for nodo in ast.walk(fn):
            if isinstance(nodo, ast.Name):
                locales.add(nodo.id)
            if (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Name)
                    and nodo.func.id in nombres):
                for j, otra in enumerate(funcs):
                    if otra.name == nodo.func.id and j != i:
                        grafo[i].add(j)
        usos.append(locales)
    for i, uno in enumerate(usos):
        for j, dos in enumerate(usos[i + 1:], i + 1):
            if uno & dos & glob:
                grafo[i].add(j)
                grafo[j].add(i)
    vistos, total = set(), 0
    for i in grafo:
        if i in vistos:
            continue
        total += 1
        pila = [i]
        while pila:
            actual = pila.pop()
            if actual in vistos:
                continue
            vistos.add(actual)
            pila.extend(grafo[actual] - vistos)
    return total


def hotspots(raiz: Path | str, dias: int = 14) -> list[tuple[str, int, int, int, str]]:
    """(ruta, líneas de código, churn, componentes, ticket) ordenado por impacto.

    A demanda, sin reloj propio: la ventana la pasa el llamador a git. Solo
    informa (prioriza tickets de refactor); nunca bloquea ni cambia un tope.
    """
    raiz = Path(raiz)
    por_extension = marcadores(raiz)
    tickets = {r: t for (reg, r, _det), t in parse_deuda(
        (raiz / "scripts" / "frontera.txt").read_text(encoding="utf-8")
        if (raiz / "scripts" / "frontera.txt").is_file() else None).items()
        if reg == "R5"}
    churn: dict[str, int] = {}
    try:
        salida = subprocess.run(
            ["git", "-C", str(raiz), "log", f"--since={dias}.days",
             "--name-only", "--format=%H"], capture_output=True, text=True)
        if salida.returncode == 0:
            for linea in salida.stdout.splitlines():
                if linea and not re.fullmatch(r"[0-9a-f]{40}", linea.strip()):
                    ruta = linea.strip()
                    churn[ruta] = churn.get(ruta, 0) + 1
    except (OSError, ValueError):
        pass
    filas = []
    for rel, path in _codigo(raiz):
        if rel.startswith("scripts/tests/"):
            continue
        texto = _leer(path)
        lineas = lineas_codigo(texto, por_extension.get(path.suffix, ()))
        if lineas <= 3:
            continue  # puentes `alias`: churn alto, cero superficie de refactor
        filas.append((rel, lineas, churn.get(rel, 0), componentes(texto),
                      tickets.get(rel, "")))
    return sorted(filas, key=lambda f: (f[2] * max(f[3], 1), f[1]), reverse=True)
_OK_DUENO = re.compile(r"(?i)\bOK\s+del\s+dueño\b")
_CITA = re.compile(r"\bM-\d+\b", re.I)
_JS_EXPORT = re.compile(
    r"\bexport\s+function\s+([A-Za-z_$][\w$]*)"
    r"|\bexport\s*\{([^}]*)\}"
    r"|\bexport\s+default\s+([A-Za-z_$][\w$]*)")
_JS_IMPORT = re.compile(
    r"\bimport\s+(?:[^;\n]*?\s+from\s*)?['\"]([^'\"]+)['\"]"
    r"|\b(?:require|import)\s*\(\s*['\"]([^'\"]+)['\"]\s*\)")
_JS_ID = re.compile(r"[A-Za-z_$][\w$]*")
_JS_TEXTO = re.compile(r"(['\"])([^'\"]*)\1")
_JS_COMENTARIO = re.compile(r"/\*.*?\*/|//[^\n]*", re.S)
_TOKEN = re.compile(r"[^\W_]+")  # palabra = letras/dígitos; '_' y puntuación separan
_DEUDA_RE = re.compile(r"^(R[0-6]|R7|T[1-4])\s+(\S+)\s+#\s*(\S+)\s*$")
# R7 (LANZAR-LECTOR-CANDADO): el literal del directorio de cola solo vive en
# core/paths.py (dueño) y en el lanzar.py. `(?![\w(])` deja fuera el método
# `lanzar` y los tests no hacen política, como en R5.
_LANZAR = re.compile(r"\.lanzar(?![\w(])")
LECTORES_LANZAR = frozenset({"scripts/core/paths.py"}) | frozenset(
    _ruta_nueva(c) for c in ("lanzar",))
_NUMERICAS = frozenset({"R5", "R7"})  # deuda con conteo que solo puede achicar


def _rel(path: Path, raiz: Path) -> str:
    return path.relative_to(raiz).as_posix()


def _posix(texto: str) -> str:
    return texto.replace("\\", "/")


def _r1_ruta(valor: str) -> bool:
    texto = _posix(valor)  # CIERRE: "adapters" como componente de ruta
    return texto == "adapters" or texto.endswith("/adapters") or "adapters/" in texto or "adapters." in texto


def _leer(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def _codigo(raiz: Path):
    """(ruta posix, Path) de .py/.js gobernados, ordenados."""
    for base, sufijos in ((raiz / "scripts", (".py", ".js")),
                          (raiz / "adapters", (".py", ".js"))):
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if path.is_file() and path.suffix in sufijos:
                yield _rel(path, raiz), path


def _modulos_nucleo(raiz: Path) -> set[str]:
    """Nombres importables de primer nivel: stems de la raíz o paquetes.

    Un stem suelto de paquete (`close`, `watch`, `queue`) chocaría con la
    stdlib o con adapters; R3 distingue módulo del núcleo por el nombre que
    realmente se importa (`worktree`, `sweep`, `dw`), nunca por el stem.
    """
    nombres = set()
    scripts = raiz / "scripts"
    if scripts.is_dir():
        for path in scripts.glob("*.py"):
            nombres.add(path.stem)
        for sub in scripts.iterdir():
            if sub.is_dir() and sub.name != "tests" and not sub.name.startswith("."):
                nombres.add(sub.name)
    return nombres


def _familias(raiz: Path) -> dict[str, bool]:
    """Directorio de adapters -> tiene harness.py."""
    out = {}
    base = raiz / "adapters"
    if base.is_dir():
        for hijo in sorted(base.iterdir()):
            if hijo.is_dir():
                out[hijo.name] = (hijo / "harness.py").is_file()
    return out


def _declaradas(raiz: Path, familias: dict[str, bool]) -> set[str]:
    """Familias declaradas bajo adapters/: las de harness y la del gate.

    P7: `adapters/gate` no es un harness, pero el contrato del gate ya declara
    su adapter (`dw/contrato.py`, `ADAPTER`). La familia se reconoce por ese
    archivo, sin mover la ruta pública de la config.
    """
    declaradas = {nombre for nombre, tiene in familias.items() if tiene}
    base = raiz / "adapters"
    if base.is_dir():
        for hijo in sorted(base.iterdir()):
            if hijo.is_dir() and (hijo / contrato.ADAPTER).is_file():
                declaradas.add(hijo.name)
    return declaradas


def _docstrings(arbol: ast.AST) -> set[int]:
    vistos = set()

    def marca(nodo):
        cuerpo = getattr(nodo, "body", None)
        if not cuerpo:
            return
        primero = cuerpo[0]
        if (isinstance(primero, ast.Expr) and isinstance(primero.value, ast.Constant)
                and isinstance(primero.value.value, str)):
            vistos.add(id(primero.value))

    marca(arbol)
    for nodo in ast.walk(arbol):
        if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            marca(nodo)
    return vistos


def _importaciones(node: ast.AST) -> list[str]:
    if isinstance(node, ast.Import):
        return [a.name for a in node.names]
    if isinstance(node, ast.ImportFrom):
        return [node.module or ""]
    return []


def _identificadores(arbol: ast.AST) -> set[str]:
    """Cadenas de código e identificadores (sin docstrings), en minúsculas."""
    doc = _docstrings(arbol)
    out = set()
    for nodo in ast.walk(arbol):
        for campo in IDENT:
            valor = getattr(nodo, campo, None)
            if isinstance(valor, str) and valor:
                out.add(valor.lower())
        if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str):
            if id(nodo) not in doc:
                out.add(nodo.value.lower())
        if isinstance(nodo, ast.alias):
            out.add(nodo.name.lower())
    return out


def _destino_js(path: Path, spec: str, adapters: Path) -> str | None:
    if not spec.startswith("."):
        return None
    normal = Path(posixpath.normpath(_posix(str(Path(path.parent, spec)))))
    try:
        rel = normal.relative_to(adapters)
    except ValueError:
        return None
    return rel.as_posix()


def _marcas(raiz: Path, familias: dict[str, bool]) -> set[str]:
    """Nombres de directorio con harness + MARCAS declaradas en cada adapter."""
    out = {nombre.lower() for nombre, tiene in familias.items() if tiene}
    for nombre, tiene in familias.items():
        if not tiene:
            continue
        ruta = raiz / "adapters" / nombre / "harness.py"
        try:
            arbol = ast.parse(_leer(ruta), filename=str(ruta))
        except (OSError, SyntaxError):
            continue
        for nodo in arbol.body:
            if isinstance(nodo, ast.Assign) and any(
                    isinstance(t, ast.Name) and t.id == "MARCAS" for t in nodo.targets):
                valor = ast.literal_eval(nodo.value)
                if isinstance(valor, (list, tuple, set, frozenset)):
                    out.update(str(m).lower() for m in valor)
    return {m for m in out if m}


def _blanca(raiz: Path) -> set[str]:
    """Primitivas permitidas, leídas del cuerpo del puerto en cualquiera de sus rutas.

    M-1530: las dos rutas se derivan de `contrato.HARNESS`, la primitiva
    única; no hay literal de ruta duplicado ni dependencia de la tabla de
    movimientos. La derivación vive aquí porque el gate carga este archivo
    por ruta con `dw.contrato` ya en caché de main.
    """
    out = {"crear"}
    for rel in (f"scripts/{contrato.HARNESS}",
                f"scripts/{contrato.HARNESS[:-3]}/__init__.py"):
        puerto = raiz / rel
        try:
            arbol = ast.parse(_leer(puerto), filename=str(puerto))
        except (OSError, SyntaxError):
            continue
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.FunctionDef) and not nodo.name.startswith("_"):
                out.add(nodo.name)
            if isinstance(nodo, ast.Attribute) and nodo.attr == "getattr":
                for arg in nodo.args[1:2]:
                    if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                        out.add(arg.value)
            if (isinstance(nodo, ast.Assign) and any(
                    isinstance(t, ast.Name) and t.id == "_PRIMITIVA_CAPACIDAD"
                    for t in nodo.targets) and isinstance(nodo.value, ast.Dict)):
                for clave in nodo.value.keys:
                    if isinstance(clave, ast.Constant) and isinstance(clave.value, str):
                        out.add(clave.value)
    return out


def _decoradores(nodo: ast.AST) -> set[str]:
    """Nombres de decoradores, con o sin llamada (`@lento('x')`, `@integracion`)."""
    if isinstance(nodo, ast.Name):
        return {nodo.id}
    if isinstance(nodo, ast.Attribute):
        return {nodo.attr}
    out: set[str] = set()
    for dec in getattr(nodo, "decorator_list", []):
        out |= _decoradores(dec)
    if isinstance(nodo, ast.Call):
        out |= _decoradores(nodo.func)
    return out


def _nombre_llamada(llamada: ast.Call) -> str:
    func = llamada.func
    if isinstance(func, ast.Name):
        return func.id
    if isinstance(func, ast.Attribute):
        return func.attr
    return ""


def _violaciones_test(rel: str, path: Path) -> set[tuple[str, str, str]]:
    """T1-T3 sobre un archivo de tests, sin ejecutarlo: solo AST.

    T1: el test no llama a subprocess/os.system/git directamente (el fixture
    común es el único que puede). T2: no usa time.sleep real. T3: un test que
    espera un proceso (@integracion) se declara lento con @lento('motivo').
    El detalle es `Clase.test` (o `test_x` si es función suelta), que es la
    misma clave que usa la deuda con `ruta::Clase.test`.
    """
    try:
        arbol = ast.parse(_leer(path), filename=rel)
    except SyntaxError:
        return set()
    dormidas = set()  # `from time import sleep as dormir`
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.ImportFrom) and nodo.module == "time":
            dormidas.update(a.asname or a.name for a in nodo.names if a.name == "sleep")
    halladas = set()
    clases = [n for n in ast.walk(arbol) if isinstance(n, ast.ClassDef)]
    sueltas = [n for n in arbol.body
               if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
               and n.name.startswith("test")]
    for clase in clases + [None]:
        dec_clase = _decoradores(clase) if clase is not None else set()
        miembros = ([n for n in clase.body
                     if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                     and n.name.startswith("test")] if clase is not None else sueltas)
        for fn in miembros:
            id_test = f"{clase.name}.{fn.name}" if clase is not None else fn.name
            decs = _decoradores(fn) | dec_clase
            for nodo in ast.walk(fn):
                if not isinstance(nodo, ast.Call):
                    continue
                func = nodo.func
                if (isinstance(func, ast.Attribute) and isinstance(func.value, ast.Name)
                        and func.value.id == "subprocess"):
                    halladas.add(("T1", rel, id_test))
                if (isinstance(func, ast.Attribute) and isinstance(func.value, ast.Name)
                        and func.value.id == "os" and func.attr == "system"):
                    halladas.add(("T1", rel, id_test))
                if _nombre_llamada(nodo) in ("git", "_git"):
                    halladas.add(("T1", rel, id_test))
                if (isinstance(func, ast.Attribute) and isinstance(func.value, ast.Name)
                        and func.value.id == "time" and func.attr == "sleep"):
                    halladas.add(("T2", rel, id_test))
                if isinstance(func, ast.Name) and func.id in dormidas:
                    halladas.add(("T2", rel, id_test))
            if ("integracion" in decs or "salta_en_rapido" in decs) and "lento" not in decs:
                halladas.add(("T3", rel, id_test))
    return halladas


def violaciones(raiz: Path | str) -> set[tuple[str, str, str]]:
    """(regla, ruta posix, detalle) de todo lo que rompe la frontera."""
    raiz = Path(raiz)
    halladas: set[tuple[str, str, str]] = set()
    familias = _familias(raiz)
    declaradas = _declaradas(raiz, familias)
    modulos = _modulos_nucleo(raiz)
    marcas = _marcas(raiz, familias)
    # R3: la marca también se tokeniza con `_TOKEN`; una marca de varias
    # palabras (session_v2, opencode.db) exige que sus tokens salgan juntos.
    marcas_tokens = {m: _TOKEN.findall(m) for m in marcas}
    blanca = _blanca(raiz)
    fuentes = list(_codigo(raiz))

    # R0: capa por ruta; bajo adapters/ hace falta harness.py.
    for rel, _ in fuentes:
        partes = rel.split("/")
        if partes[0] == "scripts" and len(partes) > 2:
            direct = partes[1]
            if direct not in CAPAS_NUCLEO and direct != "tests":
                halladas.add(("R0", "scripts/" + direct, ""))
        elif partes[0] == "adapters":
            if len(partes) == 2:
                halladas.add(("R0", "adapters", ""))
            elif partes[1] not in declaradas and partes[1] != "lib":
                halladas.add(("R0", "adapters/" + partes[1], ""))

    # R1: solo el puerto arma rutas o imports de adapters/.
    propios = {"scripts/harness.py"} | frozenset(
        _ruta_nueva(c) for c in ("harness", "frontera"))
    for rel, path in fuentes:
        if not rel.startswith("scripts/") or rel.startswith("scripts/tests/") or rel in propios:
            continue
        if path.suffix != ".py":
            continue
        try:
            arbol = ast.parse(_leer(path), filename=rel)
        except SyntaxError:
            continue
        doc = _docstrings(arbol)
        for nodo in ast.walk(arbol):
            if isinstance(nodo, (ast.Import, ast.ImportFrom)) and any(
                    n == "adapters" or n.startswith("adapters.")
                    for n in _importaciones(nodo)):
                halladas.add(("R1", rel, "adapters"))
            if (isinstance(nodo, ast.Constant) and isinstance(nodo.value, str)
                    and id(nodo) not in doc and _r1_ruta(nodo.value)):
                halladas.add(("R1", rel, "adapters"))

    # R2: el núcleo y adapters/lib no nombran un harness.
    objetivos = [(rel, path) for rel, path in fuentes
                 if rel.startswith("scripts/") and not rel.startswith("scripts/tests/")
                 or rel.startswith("adapters/lib/")]
    for rel, path in objetivos:
        texto = _leer(path).lower()
        if path.suffix == ".py":
            try:
                nombres = _identificadores(ast.parse(_leer(path), filename=rel))
            except SyntaxError:
                nombres = set()
        else:
            limpio = _JS_COMENTARIO.sub(" ", texto)
            nombres = {m.group(2).lower() for m in _JS_TEXTO.finditer(limpio)}
            nombres.update(x.lower() for x in _JS_ID.findall(limpio))
        for nombre in nombres:
            toks = _TOKEN.findall(nombre)
            for marca, mt in marcas_tokens.items():
                if mt and any(toks[i:i + len(mt)] == mt
                              for i in range(len(toks) - len(mt) + 1)):
                    halladas.add(("R2", rel, marca))

    # R3, R4, R6: imports y superficie de los adapters.
    for rel, path in fuentes:
        if not rel.startswith("adapters/") or rel.startswith("adapters/lib/"):
            continue
        familia = rel.split("/")[1]
        if path.suffix == ".py":
            try:
                arbol = ast.parse(_leer(path), filename=rel)
            except SyntaxError:
                continue
            for nodo in ast.walk(arbol):
                for importado in _importaciones(nodo):
                    primero = importado.split(".")[0]
                    if primero == "harness":
                        continue
                    if primero in modulos:
                        halladas.add(("R3", rel, primero))
                    if primero in familias and primero != familia:
                        halladas.add(("R6", rel, primero))
            # R3 (CIERRE): la carga por ruta cuenta; solo el puerto se exceptúa.
            for nodo in ast.walk(arbol):
                if not (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute)
                        and nodo.func.attr == "spec_from_file_location"):
                    continue
                for arg in (*nodo.args, *(kw.value for kw in nodo.keywords
                                         if kw.arg == "location")):
                    texto = (_posix(arg.value) if isinstance(arg, ast.Constant)
                             and isinstance(arg.value, str) else "")
                    if ((texto and ("/scripts/" in texto or texto.startswith("scripts/"))
                         and (modulo := Path(texto).stem) != "harness")):
                        halladas.add(("R3", rel, modulo))
            for nodo in ast.walk(arbol):
                if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)) and (
                        not nodo.name.startswith("_") and nodo.name not in blanca):
                    halladas.add(("R4", rel, nodo.name))
        else:
            texto = _leer(path)
            for m in _JS_EXPORT.finditer(texto):
                nombres = ([m.group(1)] if m.group(1) else
                           [p.strip().split()[-1] for p in m.group(2).split(",")
                            if p.strip()] if m.group(2) else [m.group(3)])
                for nombre in nombres:
                    if nombre and not nombre.startswith("_") and nombre not in blanca:
                        halladas.add(("R4", rel, nombre))
            for m in _JS_IMPORT.finditer(texto):
                spec = m.group(1) or m.group(2)
                destino = _destino_js(path, spec, raiz / "adapters")
                if destino and destino.split("/", 1)[0] not in (familia, "lib"):
                    halladas.add(("R6", rel, destino))

    # R5: tope por archivo, 1.000 en el núcleo y 600 en adapters. Cuenta código,
    # no saltos: comprimir comentarios no cambia el conteo (fase 2). Un archivo
    # con entrada R5 en frontera.txt emite siempre su violación con el conteo
    # actual, aunque esté bajo el tope (REFACTOR-NO-CRECE): así el refactor que
    # lo reparte ve el crecimiento y borra la entrada cuando termina.
    ruta_deuda = raiz / "scripts" / "frontera.txt"
    con_entrada = {r for (reg, r, _det) in parse_deuda(
        _leer(ruta_deuda) if ruta_deuda.is_file() else None) if reg == "R5"}
    por_extension = marcadores(raiz)
    for rel, path in fuentes:
        if rel.startswith("scripts/tests/"):
            continue  # los candados prueban, no hacen política (como en test_harness_tope)
        texto = _leer(path)
        n = lineas_codigo(texto, por_extension.get(path.suffix, ()))
        tope = TOPE_NUCLEO if rel.startswith("scripts/") else TOPE_ADAPTER
        if n > tope or rel in con_entrada:
            halladas.add(("R5", rel, str(n)))
        # R7: el literal del directorio de cola solo puede estar en core/paths.py
        # (dueño) y en el lanzador (`lanzar.py`). El detalle es el nº de
        # apariciones: deuda congelada que solo achica, como el trinquete de R5.
        # Se mide sobre la misma lectura de R5 para no subir el costo por archivo.
        if rel not in LECTORES_LANZAR:
            n7 = len(_LANZAR.findall(texto))
            if n7:
                halladas.add(("R7", rel, str(n7)))

    # T1-T3: el método de construir tests. Solo AST, sobre scripts/tests/.
    for rel, path in fuentes:
        if rel.startswith("scripts/tests/") and path.suffix == ".py":
            halladas |= _violaciones_test(rel, path)
    return halladas


def parse_deuda(texto: str | None) -> dict[tuple[str, str, str], str]:
    """ clave (regla, ruta, detalle) -> ticket; comments y vacías fuera.

    Las reglas R usan `ruta:detalle`; las T usan `ruta::Clase.test` para que el
    nombre del test (con puntos) no se confunda con el detalle de una regla R.
    """
    deuda = {}
    for linea in (texto or "").splitlines():
        linea = linea.strip()
        if not linea or linea.startswith("#"):
            continue
        m = _DEUDA_RE.match(linea)
        if not m:
            raise ValueError(f"entrada no reconocida en frontera.txt: {linea!r}")
        regla, ruta_detalle, ticket = m.groups()
        sep = "::" if regla.startswith("T") else ":"
        ruta, _, detalle = ruta_detalle.partition(sep)
        deuda[(regla, ruta, detalle)] = ticket
    # Dos topes distintos para la misma ruta no son conjuntos: `_cubre` usa
    # `any` y dejaría pasar el más laxo. Falla cerrado en el lector único.
    topes: dict[tuple[str, str], str] = {}
    for regla, ruta, detalle in deuda:
        if regla not in _NUMERICAS:
            continue
        clave = (regla, ruta)
        if clave in topes and topes[clave] != detalle:
            raise ValueError(f"dos topes para {regla} {ruta}: "
                             f"{topes[clave]} y {detalle} en frontera.txt")
        topes[clave] = detalle
    return deuda


# Formato de cada entrada (la regex canónica vive aquí):
#   ^(R[0-6]|R7|T[1-4])\s+(\S+)\s+#\s*(\S+)\s*$
# El test de base común clona esta fuente para derivar la regla con y sin T1.


def formatear_deuda(deuda: dict[tuple[str, str, str], str]) -> str:
    lineas = []
    for (regla, ruta, detalle), ticket in sorted(deuda.items()):
        sep = "::" if regla.startswith("T") else ":"
        final = f"{ruta}{sep}{detalle}" if detalle else ruta
        lineas.append(f"{regla} {final}  # {ticket}")
    return "\n".join(lineas) + ("\n" if lineas else "")


def renombrar_deuda(texto: str | None, renames: dict[str, str]) -> str:
    """Reemplaza la ruta de cada clave por `renames.get(ruta, ruta)`, puro.

    La regla, el detalle y el ticket quedan intactos; solo cambia la ruta.
    Con `renames` vacío devuelve el texto canónico de la base.
    """
    deuda = parse_deuda(texto)
    normalizada = {(regla, renames.get(ruta, ruta), detalle): ticket
                   for (regla, ruta, detalle), ticket in deuda.items()}
    return formatear_deuda(normalizada)


def crece(deuda_base: str | None, deuda_head: str | None,
          clases: dict[str, str] | None = None) -> list[str]:
    """Entradas nuevas o topes más altos: deuda que crece sin OK del dueño.

    Sin deuda en la base (el congelamiento inicial) no hay crecimiento: esa
    primera frontera.txt es la línea base de la hoja de ruta.

    Fase 3: un pedido `clase: bug` puede reescribir el tope R5 de su archivo
    hasta el tope absoluto citando su ticket (que ya está en la entrada). Una
    mejora no; pasar el absoluto nunca. `clases` es ticket -> clase, la aporta
    el llamador; la regla pura no lee la gestión ni la red.
    """
    base, head = parse_deuda(deuda_base), parse_deuda(deuda_head)
    if not base:
        return []
    clases = clases or {}
    topes_base = {clave[:2]: clave[2] for clave in base if clave[0] in _NUMERICAS}
    cambios = []
    for clave, ticket in sorted(head.items()):
        if clave in base:
            continue
        if clave[0] in _NUMERICAS and clave[:2] in topes_base:
            viejo = topes_base[clave[:2]]
            if clave[2].isdigit() and viejo.isdigit() and int(clave[2]) > int(viejo):
                tope = TOPE_NUCLEO if clave[1].startswith("scripts/") else TOPE_ADAPTER
                if not (clave[0] == "R5" and clases.get(ticket) == "bug"
                        and int(clave[2]) <= tope):
                    cambios.append(f"tope mayor {clave[1]} {viejo}->{clave[2]}  # {ticket}")
            continue  # achicar el tope no es crecer
        cambios.append(f"entrada nueva {clave[0]} {clave[1]}"
                       + (f":{clave[2]}" if clave[2] else "") + f"  # {ticket}")
    return cambios


def _cubre(deuda: dict[tuple[str, str, str], str], v: tuple[str, str, str]) -> bool:
    regla, ruta, detalle = v
    if regla in _NUMERICAS and detalle.isdigit():
        return any(r == regla and p == ruta and t.isdigit() and int(t) >= int(detalle)
                   for (r, p, t) in deuda)
    return (regla, ruta, detalle) in deuda


def conciliar(deuda: dict[tuple[str, str, str], str],
              halladas: set[tuple[str, str, str]],
              cerrados: tuple[str, ...] = ()) -> tuple[list, list]:
    """(violaciones sin deuda, entradas muertas): ambas listas deben estar vacías.

    T (alcance 4): el detalle de la violación sin deuda lleva la receta, así el
    mensaje de `registrar-pr` enseña qué fixture o reloj usar y dónde está sin
    que la capa de git tenga que cambiar. La deuda sigue con la clave canónica.

    Fase 3: una entrada R5 cuyo ticket está cerrado caduca: es «entrada muerta»
    y la conciliación exige borrarla, aunque el archivo siga emitiendo. Los
    tickets cerrados los aporta el llamador; la regla no lee gestión ni red.
    """
    faltan = sorted(v for v in halladas if not _cubre(deuda, v))
    faltan = [(r, p, f"{d}  — {ensenanza(r)}" if ensenanza(r) else d)
              for r, p, d in faltan]
    vivas = {v[:2] for v in halladas}
    cerrados = set(cerrados)
    muertas = sorted(k for k in deuda
                     if (k[0] in _NUMERICAS and (k[0], k[1]) not in vivas
                         or k[0] not in _NUMERICAS and k not in halladas)
                     or (k[0] == "R5" and deuda[k] in cerrados))
    return faltan, muertas


# --- T4: tope de tiempo. El gate SOLO guarda la duración; la regla la lee aquí.
# TESTS-TRINQUETE: hermana de `gates.jsonl`; el gate la escribe y T4 la lee.
# El puente vive aquí (no en gate.py) para que el tope del gate no crezca.
DURACIONES = "duraciones-tests.jsonl"


def mediana(valores) -> float | None:
    """Mediana de una secuencia de números, o None si está vacía."""
    orden = sorted(float(v) for v in valores)
    if not orden:
        return None
    mitad = len(orden) // 2
    return (orden[mitad] if len(orden) % 2 else
            (orden[mitad - 1] + orden[mitad]) / 2)


def _ventana_por_id(datos: dict, ventana: int) -> dict:
    """Últimas `ventana` entradas por clave: única definición de la ventana."""
    return {k: v[-ventana:] for k, v in datos.items()}


def indices_ventana_duraciones(lineas, ventana: int = VENTANA_TEST) -> set[int]:
    """Índices de las últimas `ventana` líneas por id de un JSONL de duraciones.

    La misma ventana que `historial_duraciones`, sobre líneas crudas: el
    recorte descarta lo que el tope por test nunca mira. Una línea sin `id`
    legible no es corrida de ningún test y también se descarta.
    """
    por_id: dict[str, list[int]] = {}
    for i, linea in enumerate(lineas):
        try:
            id_test = json.loads(linea)["id"]
        except (ValueError, KeyError, TypeError):
            continue
        if not isinstance(id_test, str):
            continue
        por_id.setdefault(id_test, []).append(i)
    return {i for indices in _ventana_por_id(por_id, ventana).values()
            for i in indices}


def tiempos(ruta: str) -> dict[str, list[float]]:
    """Historial de tiempos en ms por id, desde el JSONL del cronómetro.

    El JUnit se lee una sola vez en el lector único (`_leer_junit`, abajo);
    aquí solo se lee el JSONL hermano de `gates.jsonl` (TIEMPOS-JUNIT, enmienda 1).
    """
    historial: dict[str, list[float]] = {}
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
    return historial


def historial_duraciones(ruta: Path | str | None, ventana: int = VENTANA_TEST) -> dict:
    """id `ruta::Clase.test` -> últimas `ventana` duraciones en ms.

    Una sola fuente, leída por el lector único (`_leer_junit`, abajo): el
    JSONL hermano de `gates.jsonl`, alimentado tanto por el cronómetro de
    unittest como por el `time` de los `testcase` del JUnit. Sin archivo (o
    sin `ventana` corridas de un test) no hay juicio posible.
    """
    if not ruta or not Path(ruta).is_file():
        return {}
    return _ventana_por_id(tiempos(str(ruta)), ventana)


def _puerta(carga: dict) -> dict:
    """`relay gate` por el camino real: sin doble para ops `gate` (RUST-41 R6)."""
    from core import rust_puente
    return rust_puente.llamar("gate", carga)


def _mezclar_junit(primero: dict | None, segundo: dict) -> dict:
    """Une dos resúmenes del JUnit: suma conteos y concatena nombres."""
    return _puerta({"op": "junit.unir", "primero": primero, "segundo": segundo})["unido"]


def conteo(resumen: dict | None) -> dict | None:
    """El conteo de la fila, siempre del JUnit leído por `_leer_junit`."""
    return _puerta({"op": "junit.conteo", "resumen": resumen})["conteo"]


def _fallos(resumen: dict | None) -> list | None:
    """Nombres del JUnit: único lector de fallos del gate."""
    return _puerta({"op": "junit.fallos", "resumen": resumen})["nombres"]


def _registrar_tiempos(ruta: str, corrida: dict[str, list[float]]) -> None:
    """Anexa al JSONL los tiempos de una corrida, sin cambiar el veredicto."""
    if not corrida:
        return
    try:
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "a", encoding="utf-8") as f:
            for id_test, valores in corrida.items():
                for ms in valores:
                    f.write(json.dumps({"id": id_test, "ms": ms},
                                       ensure_ascii=False) + "\n")
    except OSError:
        pass


def _parsear(ruta: str, test_max_s: float = 0, conocidos: frozenset = frozenset()) -> tuple:
    """Único parseo del JUnit: (resumen|None, aviso|None, tiempos por id).

    `nombres` usa `classname > name`, el formato de `fallos-conocidos.txt` de
    vitest. `flaky` cuenta `<flakyFailure>`/`<rerunFailure>` aparte: son aviso,
    no cambian `fallos` ni el veredicto. Por encima del tope no se parsea
    ninguna parte, incluidos los tiempos (enmienda 1).
    """
    salida = _puerta({"op": "junit.leer", "ruta": ruta,
                      "test_max_s": test_max_s, "conocidos": sorted(conocidos)})
    return salida["resumen"], salida["aviso"], salida["tiempos"]


def _leer_junit_xml(ruta: str, test_max_s: float = 0) -> tuple:
    """(resumen|None, aviso|None) para el trinquete; un solo parseo."""
    resumen, aviso, _ = _parsear(ruta, test_max_s)
    return resumen, aviso


def _conocidos(temporal: str, project: str) -> frozenset:
    """Nombres de `fallos_conocidos` (contrato), leídos del árbol probado: un nombre por línea, `#` comenta."""
    relativo = contrato.fallos_conocidos(project)
    try:
        with open(os.path.join(temporal, relativo), encoding="utf-8") as f:
            return frozenset(ln.strip() for ln in f if ln.strip() and not ln.lstrip().startswith("#"))
    except (OSError, TypeError):
        return frozenset()


def _leer_junit(temporal: str, relativo: str, project: str) -> tuple:
    """(resumen|None, avisos) del JUnit declarado. Nunca lanza.

    El único parseo devuelve el resultado y los tiempos a la vez: el JUnit
    grande no se vuelve a abrir para tomar los tiempos (enmienda 1).
    """
    import core.thresholds as umbrales
    criterios = umbrales.leer(project)
    conocidos = _conocidos(temporal, project)
    resumen, aviso, corrida = _parsear(os.path.join(temporal, relativo),
                                       criterios["pt_test_max_s"], conocidos)
    if resumen is None:
        return None, [aviso]
    fallos_max, test_max_s = criterios["pt_fallos_max"], criterios["pt_test_max_s"]
    avisos = []
    if conocidos - set(resumen["conocidos"]):
        avisos.append(f"{len(conocidos - set(resumen['conocidos']))} fallos conocidos ya pasan: sácalos de la lista")
    if resumen["tests"] == 0:
        avisos.append("el JUnit no trae ningún test")
    if resumen["fallos"] > fallos_max:
        avisos.append(f"gate verde con {resumen['fallos']} tests fallando en el JUnit")
    if resumen["flaky"]:
        avisos.append(f"flaky: {resumen['flaky']}")
    if resumen["lentos"]:
        tope_txt = str(int(test_max_s)) if float(test_max_s) == int(test_max_s) else str(test_max_s)
        detalle = ", ".join(f"{d['nombre']} ({d['segundos']:.1f} s)" for d in resumen["lentos"])
        avisos.append(f"{len(resumen['lentos'])} tests sobre {tope_txt} s: {detalle}")
    # TIEMPOS-JUNIT (solo aviso): el mismo parseo alimenta el JSONL hermano de
    # `gates.jsonl`; este mismo módulo juzga la mediana de las últimas 5 corridas.
    try:
        import core.config as gestion
        ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", DURACIONES)
        _registrar_tiempos(ruta, corrida)
        avisos.extend(avisos_tiempo(tiempos(ruta), project))
    except Exception:
        pass
    return resumen, avisos


def _leer_junits(temporal: str, relativos: list, project: str) -> tuple:
    """(resumen unido, avisos) de cada JUnit declarado. Nunca lanza.

    Sin ningún archivo no hay veredicto (None, como `_leer_junit` con uno
    solo); un JUnit ausente suma su aviso pero no tapa los que sí se
    generaron: la fase que no corrió (p. ej. Rust sin crates tocados, o la
    que sigue a un rojo) no invalida el conteo de la que sí corrió.
    """
    unido, avisos = None, []
    for relativo in relativos:
        resumen, propios = _leer_junit(temporal, relativo, project)
        avisos.extend(propios)
        if resumen is not None:
            unido = _mezclar_junit(unido, resumen)
    if unido is None:
        return None, avisos or ["junit declarado y no generado"]
    return unido, avisos


def _resumen(hallados: list, archivos: int = 3) -> str:
    """Una línea para un mensaje: cuántos y en qué archivos."""
    return str(_puerta({"op": "candado.resumir",
                        "hallados": [{"referencia": ref, "ruta": ruta, "linea": linea}
                                     for ref, ruta, linea in hallados],
                        "archivos": archivos})["texto"])


def hallados_en_diff(diff: str, referencia: str, repo) -> list:
    """(referencia, ruta, linea) que el diff borra u omite en tests (RUST-41 R6).

    Chokepoint único del escaneo: el git y la base los pone el llamador; la
    elección de pruebas y el escaneo viven aquí, sobre el binario real.
    """
    pruebas = contrato.pruebas_en_diff(diff, repo)
    if not pruebas:
        return []
    hallados = _puerta({"op": "candado.escanear", "diff": diff,
                        "referencia": referencia, "pruebas": pruebas})["hallados"]
    return [(h["referencia"], h["ruta"], h["linea"]) for h in hallados]


def borrados_de_pr(project: str, base_recibo: str, head: str, git=None) -> list:
    """Asserts que el diff neto contra origin/main borra, con la regla del gate.

    La base del recibo de un retry es el fork viejo: medir contra ella cuenta
    lo que la sincronización trajo de main como si la PR lo hubiera borrado.
    Fail-closed: sin git o sin refs que responder, no se afirma ningún borrado.
    """
    from core import main as refmain
    from worktree.state import git as git_de_repo
    if git is None:
        git = git_de_repo
    try:
        base = refmain.sha(project, git=git)
    except Exception:
        base = ""
    base = base or base_recibo
    if not base:
        return []
    neto = git(project, "merge-base", base, head)
    try:
        diff = git(project, "diff", "--unified=3", neto, head, "--")
    except Exception:
        return []
    return hallados_en_diff(diff, head, project)


def borrados_por_shas(repo: str, shas: list) -> list:
    """(sha, path, line) por cada línea de aserción que los commits borran."""
    out = []
    for sha in shas:
        try:
            diff = subprocess.run(["git", "-C", repo, "show", "--format=", "--unified=3", sha],
                                  capture_output=True, text=True, timeout=30).stdout
        except (OSError, subprocess.SubprocessError):
            continue
        out.extend(hallados_en_diff(diff, sha, repo))
    return out


def cupo_carril() -> int:
    """Tope del carril extra: 0 lo apaga; ausente o inválido, default 1 (fail-closed)."""
    import core.thresholds as umbrales
    try:
        efectivo = max(0, int(umbrales.gate_carril_entrega_efectiva()))
    except (AttributeError, TypeError, ValueError):
        efectivo = max(0, int(getattr(umbrales, "gate_carril_entrega", 1)))
    return int(_puerta({"op": "carril.cupo", "valor": efectivo, "defecto": 1})["cupo"])


def reclamo_carril(pedidos, concurrencia, carril, clave=None):
    """El encolado que puede reclamarse, o None. No muta `pedidos`."""
    ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                       key=clave or (lambda p: p.get("seq", 0)))
    elegido = _puerta({"op": "carril.reclamar",
                       "pedidos": [{"id": p.get("id"), "estado": p.get("estado"),
                                    "tipo": p.get("tipo"), "seq": p.get("seq", 0)}
                                   for p in pedidos],
                       "concurrencia": concurrencia, "carril": carril,
                       "orden": [p.get("id") for p in ordenados]})["id"]
    if elegido is None:
        return None
    return next((p for p in ordenados if p.get("id") == elegido), None)


def violaciones_tiempo(historial: dict, *, tope_ms: float = TOPE_TEST_MS,
                       ventana: int = VENTANA_TEST, lentos=()) -> set[tuple[str, str, str]]:
    """T4: tests con `ventana` corridas y mediana sobre `tope_ms` sin @lento.

    `lentos` son ids `ruta::Clase.test` declarados con `lento('motivo')`; el
    gate los lee del marcador. Los que no juntan `ventana` corridas no se juzgan.
    """
    declarados = set(lentos)
    halladas = set()
    for id_test, valores in historial.items():
        if id_test in declarados or len(valores) < ventana:
            continue
        if mediana(valores[-ventana:]) > tope_ms:
            ruta, sep, detalle = id_test.partition("::")
            halladas.add(("T4", ruta, detalle))
    return halladas


def topes_tiempo(proyecto: str | None = None) -> dict:
    """Topes de tiempo desde `[tiempos]` de la config del proyecto (lector único).

    Sin configuración rige `TOPE_TEST_MS` (el tope propio de agent-relay): el
    núcleo no sube ningún tope por su cuenta. `por_clase` lleva fragmentos del
    id `archivo::test` → ms (D-12/D-13: lógica 10 ms, pantallas 100 ms); gana
    el fragmento más específico. Una config rota cae al tope propio sin tumbar
    el gate, igual que `umbrales.leer`.
    """
    topes: dict = {"defecto": TOPE_TEST_MS, "por_clase": {}}
    if not proyecto:
        return topes
    try:
        import core.config as config_nucleo
        cfg = config_nucleo.leer(proyecto).get("tiempos", {})
        if "tope_ms" in cfg:
            topes["defecto"] = float(cfg["tope_ms"])
        por_clase = cfg.get("por_clase", {})
        if isinstance(por_clase, dict):
            topes["por_clase"] = {str(k): float(v) for k, v in por_clase.items()}
    except (OSError, ValueError, TypeError):
        pass
    return topes


def avisos_tiempo(historial: dict, proyecto: str | None = None, *,
                  ventana: int = VENTANA_TEST, topes: dict | None = None) -> list[str]:
    """Avisos (nunca rojo) por test con mediana de `ventana` sobre su tope.

    Con menos de `ventana` corridas no hay juicio posible: no hay aviso. El
    mensaje trae el id `archivo::test` (nombre y archivo), la mediana y el tope.
    """
    topes = topes_tiempo(proyecto) if topes is None else topes
    defecto = float(topes.get("defecto", TOPE_TEST_MS))
    por_clase = topes.get("por_clase", {}) or {}
    avisos = []
    for id_test, valores in sorted(historial.items()):
        if len(valores) < ventana:
            continue
        media = mediana(valores[-ventana:])
        tope = defecto
        for clave in sorted(por_clase, key=len, reverse=True):
            if clave in id_test:
                tope = float(por_clase[clave])
                break
        if media > tope:
            avisos.append(f"{id_test}: mediana {media:g} ms en {ventana} corridas "
                          f"sobre {tope:g} ms")
    return avisos


def ok_dueno(motivo: str | None) -> bool:
    """El motivo del recibo trae la cita explícita del dueño (`OK del dueño M-NNN`)."""
    texto = motivo or ""
    return bool(_OK_DUENO.search(texto) and _CITA.search(texto))


# --- R3 (M-1466): veredicto y archivos_nucleo, movidos tal cual de
# --- test_harness_tope.py. `violaciones` sigue siendo solo AST/texto; el
# --- subproceso vive aquí, fuera de los tests de frontera (que inyectan lista).


def veredicto(topes, tamanos):
    """Fallos del candado 3 como lista de mensajes (vacia = verde).

    Puro y testeable sin disco: `topes` es ruta->tope (tope-nucleo.txt) y
    `tamanos` es ruta->lineas. Solo falla lo que el flujo no arregla solo:
    sobre el tope, sobre 1.000 sin excepcion, o excepcion con tope <= 1.000.
    Quedar bajo el tope (incluido bajo 1.000 con excepcion) es verde: el
    flujo baja el tope en la misma PR antes del gate.
    """
    fallos = []
    for ruta in sorted(topes):
        tope = topes[ruta]
        if tope <= TOPE:
            fallos.append(f"{ruta}: el tope {tope} ya cabe en 1.000, saca la excepcion")
    for ruta in sorted(tamanos):
        n = tamanos[ruta]
        if ruta in topes:
            if n > topes[ruta]:
                fallos.append(f"{ruta}: {n} lineas pasan el tope {topes[ruta]}")
        elif n > TOPE:
            fallos.append(f"{ruta}: {n} lineas pasan de 1.000 sin excepcion")
    return fallos


def archivos_nucleo(scripts=SCRIPTS):
    """Todos los .py versionados de scripts/ salvo tests/.

    TOPE-AL-MERGEAR: `git ls-files`, no el walk del disco. El walk veia
    cualquier .py no versionado que un test dejara en `scripts/` durante la
    suite y el veredicto dejaba de ser funcion del arbol (mismo tree, rojo
    y verde en corridas seguidas). Sin git (o si falla), cae al walk de
    antes para no romper corridas fuera de un repo.
    """
    versionados = _versionados(scripts)
    if versionados is not None:
        repo = os.path.dirname(os.path.abspath(scripts))
        return [os.path.join(repo, rel) for rel in versionados]
    out = []
    for raiz, dirs, ficheros in os.walk(scripts):
        dirs[:] = sorted(d for d in dirs
                         if d != "tests" and not d.startswith(".") and d != "__pycache__")
        for fn in sorted(ficheros):
            if fn.endswith(".py"):
                out.append(os.path.join(raiz, fn))
    return out


def _versionados(scripts):
    """Rutas `scripts/...` versionadas con .py fuera de tests/, o None sin git."""
    try:
        proc = subprocess.run(["git", "-C", scripts, "ls-files"],
                              capture_output=True, text=True, timeout=60)
    except (OSError, ValueError):
        return None
    if proc.returncode:
        return None
    rels = []
    for linea in proc.stdout.splitlines():
        linea = linea.strip()
        if not linea.endswith(".py"):
            continue
        if linea == "tests" or linea.startswith("tests/"):
            continue
        rels.append("scripts/" + linea)
    return sorted(rels)


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
