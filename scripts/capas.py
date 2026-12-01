#!/usr/bin/env python3
"""Deuda de capas: imports que suben de capa, con nombre nuevo (ESTRUCTURA-BASE).

Mismo contrato que `frontera.txt`: una arista que sube sin entrada en
`capas.txt` es roja; una entrada muerta también; el archivo solo baja.
Las entradas usan `<paquete>/<nuevo>` de `core.layout` aunque el archivo
siga en su lugar viejo, así ningún movimiento edita este archivo.

Cuenta imports de nivel módulo, diferidos (dentro de funciones) y las cargas
por cadena `importlib.import_module("…")` / `__import__("…")` con constante.
"""
from __future__ import annotations

import argparse
import ast
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from core.layout import LAYERS, MODULES, capa, nombre  # noqa: E402

SCRIPTS = Path(__file__).resolve().parent
_DEUDA_RE = re.compile(r"^C1\s+(\S+)\s+->\s+(\S+)\s+#\s*(\S+)\s*$")


def _inverso() -> dict[tuple[str, str], str]:
    """(paquete, nuevo) → nombre viejo, para módulos ya movidos."""
    return {valor: clave for clave, valor in MODULES.items()}


def _canonico(objetivo: str, inv: dict) -> str | None:
    """Clave de `MODULES` de un objetivo escrito con nombre viejo o nuevo.

    B2: el codemod reescribe los imports a `<paquete>.<nuevo>`. Sin esta
    normalización la arista desaparece y la deuda cae sin que `capas.txt`
    haya cambiado. Se compara siempre en clave canónica.
    """
    if objetivo in MODULES:
        return objetivo
    partes = objetivo.split(".")
    if len(partes) >= 2:
        return inv.get((partes[0], partes[1]))
    return None


def _clave_de_archivo(path: Path, scripts: Path, inv: dict) -> str | None:
    rel = path.relative_to(scripts).as_posix()
    if rel.endswith(".py"):
        rel = rel[:-3]
    partes = rel.split("/")
    if len(partes) == 1:
        return partes[0] if partes[0] in MODULES else None
    if partes[0] == "dw" and len(partes) == 2:
        clave = "dw." + partes[1]
        return clave if clave in MODULES else None
    if (partes[0], partes[1]) in inv:
        return inv[(partes[0], partes[1])]
    return None


def _objetivos(arbol: ast.AST, paquete_rel: str):
    """Nombres importados por un AST (module-level, diferidos y por cadena)."""
    encontrados = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            encontrados.update(a.name for a in nodo.names)
        elif isinstance(nodo, ast.ImportFrom):
            base = nodo.module or ""
            if nodo.level:
                base = ".".join(p for p in paquete_rel.split(".") if p) + (
                    "." + base if base else "")
            if base:
                encontrados.add(base)
            for alias in nodo.names:
                if alias.name == "*":
                    continue
                # `from paquete import modulo` sin alias es un símbolo del
                # paquete, no un módulo importado: no cuenta como arista.
                if alias.asname or not base:
                    encontrados.add(base + "." + alias.name if base else alias.name)
        elif isinstance(nodo, ast.Call):
            func = nodo.func
            llamado = func.attr if isinstance(func, ast.Attribute) else (
                func.id if isinstance(func, ast.Name) else "")
            if llamado in ("import_module", "__import__") and nodo.args:
                arg = nodo.args[0]
                if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                    encontrados.add(arg.value)
    return encontrados


def aristas(scripts: Path | str = SCRIPTS) -> set[tuple[str, str]]:
    """Pares (viejo, viejo) donde el imports sube de capa."""
    scripts = Path(scripts)
    inv = _inverso()
    por_archivo = {}
    rutas = [p for p in scripts.rglob("*.py")
             if "tests" not in p.relative_to(scripts).parts
             and "__pycache__" not in p.parts]
    for path in rutas:
        clave = _clave_de_archivo(path, scripts, inv)
        if clave is not None:
            por_archivo[path] = clave
    suben = set()
    for path, origen in por_archivo.items():
        try:
            arbol = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
        except (OSError, SyntaxError, ValueError):
            continue
        paquete_rel = "dw" if origen.startswith("dw.") else ""
        for objetivo in _objetivos(arbol, paquete_rel):
            canonico = _canonico(objetivo, inv)
            if canonico is not None and canonico != origen:
                if capa(origen) < capa(canonico):
                    suben.add((origen, canonico))
    return suben


def deuda(scripts: Path | str = SCRIPTS) -> set[tuple[str, str, str]]:
    """Aristas en formato canónico `(origen nuevo, destino nuevo, ticket)`."""
    return {(nombre(o), nombre(d), "ESTRUCTURA-BASE") for o, d in aristas(scripts)}


def formatear(deuda_set) -> str:
    return "".join(f"C1 {o} -> {d}  # {t}\n"
                   for o, d, t in sorted(deuda_set))


def parse(texto: str | None) -> set[tuple[str, str, str]]:
    entradas = set()
    for linea in (texto or "").splitlines():
        linea = linea.strip()
        if not linea or linea.startswith("#"):
            continue
        m = _DEUDA_RE.match(linea)
        if not m:
            raise ValueError(f"entrada no reconocida en capas.txt: {linea!r}")
        entradas.add(m.groups())
    return entradas


def _pares(entradas):
    """El ticket es metadata: la deuda se compara por arista, como en frontera."""
    return {(o, d) for o, d, _t in entradas}


def violaciones(guardada, actual) -> tuple[list, list]:
    """(aristas sin entrada, entradas muertas): ambas listas deben estar vacías."""
    guardada = parse(guardada) if isinstance(guardada, str) else guardada
    return (sorted(_pares(actual) - _pares(guardada)),
            sorted(_pares(guardada) - _pares(actual)))


def crece(base: str | None, head: str | None) -> list[str]:
    """Aristas nuevas: la deuda solo puede bajar (crece = rojo)."""
    vieja, nueva = _pares(parse(base)), _pares(parse(head))
    if not vieja:
        return []
    return [f"C1 {o} -> {d}" for o, d in sorted(nueva - vieja)]


def ejecutar(argv=None) -> int:
    """Se llama desde `__main__`; no se llama `main` para no ser comando de relay."""
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--lista", action="store_true",
                    help="imprime las entradas canónicas en vez del conteo")
    ap.add_argument("--repo", default=None, help="raíz con scripts/ (por defecto, la de este archivo)")
    args = ap.parse_args(argv)
    scripts = (Path(args.repo) / "scripts").resolve() if args.repo else SCRIPTS
    actual = deuda(scripts)
    if args.lista:
        sys.stdout.write(formatear(actual))
    else:
        print(len(actual))
    return 0


if __name__ == "__main__":
    sys.exit(ejecutar())
