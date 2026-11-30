#!/usr/bin/env python3
"""PATRONES-DISPERSOS · detector por AST de decisiones repetidas a mano.

Herramienta de consulta, NO candado ni parte del gate (límite del dueño).
Recorre `scripts/` sin `tests/` más `adapters/`, agrupa variantes de grafía del
mismo concepto y lista lo que aparece en >= 3 archivos de producción:

    python3 scripts/patrones.py [raiz] [--min-archivos N] [--todo]

Sin dependencias fuera de la biblioteca estándar. No lanza subprocesos, no
escribe archivos y no mira sets ocultos: solo lee .py y los analiza con ast.
"""
from __future__ import annotations

import argparse
import ast
import re
import sys
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path

from core import main as refmain, paths as _paths
from core.paths import ADAPTERS, QUEUE_DIRNAME  # único punto que conoce adapters y la cola

# Prefijos de ref de git que son solo grafía, no decisión distinta.
REF_PREFIXES = (
    "refs/remotes/origin/", "refs/heads/", "refs/remotes/",
    "refs/tags/", "origin/", "upstream/",
)
_SUFIJO_REF = re.compile(r"\^\{(?:commit|tree)\}$")

# Ruido que no es una decisión de configuración: caracteres sueltos,
# codificaciones y formatos. El guion bajo se conserva (nombres de clave).
_RUIDO = frozenset({
    "utf-8", "utf8", "ascii", "latin-1", "utf-16",
    "__main__", "__init__", ".0f", ".1f", ".2f", ".3f", ".4f",
    "%s", "%d", "rb", "wb", "rt", "true", "false", "none", "null",
})

# Vocabulario de estado/rol/buzón que sí es una decisión de configuración.
VOCABULARIO = frozenset({
    "delivered", "closed", "reported", "pending", "revisado", "integrado",
    "verificado", "in progress", "buzón", "buzon", "inbox", refmain.NOMBRE, "origin",
    "integrada", "abierto", "devuelto", "rechazado", "aprobado", "listo",
})

# Conceptos que ya tienen primitiva y candado (no se buscan de nuevo).
# MAIN-UNA-FUENTE (main), COLA-RUTA-EN-CORE (el nombre de la cola lo da
# core.paths: QUEUE_DIRNAME, sin reescribirlo aquí) y contrato.fuente_puerto
# (harness.py / __init__.py del puerto).
CONOCIDAS = frozenset({refmain.NOMBRE, QUEUE_DIRNAME, "harness.py", "__init__.py"})

# Extensiones de archivo que cuentan como nombre de archivo repetido.
_EXTENSIONES = re.compile(
    r"\.(py|md|json|jsonl|toml|txt|log|db|sh|js|ts|yml|yaml)$")


def es_relevante(texto: str) -> bool:
    """¿Este literal decide algo (ref, ruta, flag, clave, archivo, estado/rol)?"""
    return bool(
        texto.startswith("refs/") or texto.startswith("--")
        or re.match(r"^-[A-Za-z]", texto)
        or "/" in texto or "\\" in texto
        or (texto.startswith(".") and re.match(r"^\.[A-Za-z_]", texto))
        or (re.match(r"^[A-Z][A-Z0-9_]*$", texto) and "_" in texto)
        or texto == "PYTHONPATH"
        or texto.lower() in VOCABULARIO
        or _EXTENSIONES.search(texto)
    )


@dataclass(frozen=True)
class Patron:
    """Un concepto repetido en varios archivos de producción."""
    concepto: str
    tipo: str                      # "literal" | "llamadas"
    grafias: frozenset[str]
    archivos: int
    lineas: tuple[tuple[str, int], ...]   # (ruta posix, línea), ordenadas


def canon(texto: str) -> str:
    """Grafía canónica de un literal: quita prefijos de ref y ruta, baja a mínimas."""
    valor = texto.strip()
    for prefijo in REF_PREFIXES:
        if valor.startswith(prefijo):
            valor = valor[len(prefijo):]
            break
    if valor.startswith("./"):
        valor = valor[2:]
    valor = valor.rstrip("/")
    valor = _SUFIJO_REF.sub("", valor)
    return valor.lower()


def _util(texto: str) -> bool:
    """¿Este literal puede ser una decisión repetida y no ruido?"""
    if len(texto) < 3 or texto in _RUIDO:
        return False
    if not any(c.isalnum() for c in texto):
        return False
    return not texto.isnumeric()


def _archivos(raiz: Path) -> list[Path]:
    """Archivos de producción: scripts/ sin tests/ más adapters/, sin bajar a tests/."""
    encontrados: list[Path] = []
    for carpeta in (raiz / "scripts", raiz / ADAPTERS.name):
        if not carpeta.is_dir():
            continue
        for archivo in sorted(carpeta.rglob("*.py")):
            partes = archivo.relative_to(raiz).parts
            if "tests" in partes or "__pycache__" in partes:
                continue
            if archivo.resolve() == _paths.ruta_vieja("patrones"):
                continue  # el propio detector no es evidencia de deuda
            encontrados.append(archivo)
    return encontrados


def _acumulado() -> dict:
    return {"grafias": set(), "archivos": set(), "lineas": set()}


def _anadir(dato: dict, grafia: str, ruta: str, linea: int) -> None:
    dato["grafias"].add(grafia)
    dato["archivos"].add(ruta)
    dato["lineas"].add((ruta, linea))


def _clave_llamada(nodo: ast.Call) -> str | None:
    """Clave de una llamada con al menos un argumento literal informativo."""
    if isinstance(nodo.func, ast.Name):
        nombre = nodo.func.id
    elif isinstance(nodo.func, ast.Attribute):
        nombre = nodo.func.attr
    else:
        return None
    argumentos = []
    for arg in nodo.args:
        if isinstance(arg, ast.Constant) and isinstance(arg.value, str) and _util(arg.value):
            valor = canon(arg.value)
            if valor and es_relevante(arg.value.strip()):
                argumentos.append(valor)
    if not argumentos:
        return None
    return f"{nombre}({', '.join(argumentos[:2])})"


def detectar(raiz: Path | str, min_archivos: int = 3) -> list[Patron]:
    """Patrones (literales y secuencias de llamadas) en >= `min_archivos` archivos."""
    raiz = Path(raiz).resolve()
    literales: dict[str, dict] = defaultdict(_acumulado)
    secuencias: dict[str, dict] = defaultdict(_acumulado)
    archivos = _archivos(raiz)

    for archivo in archivos:
        try:
            arbol = ast.parse(archivo.read_text(encoding="utf-8"), filename=str(archivo))
        except (OSError, SyntaxError, UnicodeDecodeError):
            continue
        ruta = archivo.relative_to(raiz).as_posix()

        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str) and _util(nodo.value):
                grafia = nodo.value.strip()
                concepto = canon(grafia)
                if concepto and es_relevante(grafia):
                    _anadir(literales[concepto], grafia, ruta, nodo.lineno)

        llamadas = []
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Call):
                clave = _clave_llamada(nodo)
                if clave is not None:
                    llamadas.append((clave, nodo.lineno))
        llamadas.sort(key=lambda par: par[1])
        for tamano in (2, 3):
            for i in range(len(llamadas) - tamano + 1):
                bloque = llamadas[i:i + tamano]
                clave = " → ".join(c for c, _ in bloque)
                _anadir(secuencias[clave], clave, ruta, bloque[0][1])

    patrones: list[Patron] = []
    for tipo, tabla in (("literal", literales), ("llamadas", secuencias)):
        for concepto, dato in tabla.items():
            if len(dato["archivos"]) < min_archivos:
                continue
            patrones.append(Patron(
                concepto=concepto,
                tipo=tipo,
                grafias=frozenset(dato["grafias"]),
                archivos=len(dato["archivos"]),
                lineas=tuple(sorted(dato["lineas"])),
            ))
    return sorted(patrones, key=lambda p: (-p.archivos, p.tipo, p.concepto))


def es_conocida(concepto: str) -> bool:
    """¿Ya tiene primitiva? Se muestra como referencia, nunca como pendiente."""
    return concepto.lower() in CONOCIDAS or "fuente_puerto" in concepto.lower()


def formatear(patrones: list[Patron], raiz: Path | str, total_archivos: int,
              min_archivos: int = 3, todo: bool = False) -> str:
    """Tabla legible por patrón: conteo de archivos, grafías y líneas."""
    raiz = Path(raiz).resolve()
    salida = [f"PATRONES-DISPERSOS · raiz={raiz} · archivos_escaneados={total_archivos} "
              f"· minimo={min_archivos} archivos", ""]

    def seccion(titulo: str, filas: list[Patron]) -> None:
        salida.append(f"== {titulo} ({len(filas)}) ==")
        for patron in filas:
            grafias = ", ".join(sorted(patron.grafias))
            salida.append(f"  [{patron.tipo}] {patron.concepto} | archivos={patron.archivos} "
                          f"| grafias={grafias}")
            for ruta, linea in patron.lineas[:3]:
                salida.append(f"      {ruta}:{linea}")
            if len(patron.lineas) > 3:
                salida.append(f"      ... (+{len(patron.lineas) - 3} lineas)")
        salida.append("")

    pendientes = [p for p in patrones if not es_conocida(p.concepto)]
    conocidas = [p for p in patrones if es_conocida(p.concepto)]
    seccion("PENDIENTES", pendientes)
    if todo:
        seccion("YA PRIMITIVIZADOS (referencia, no pendiente)", conocidas)
    else:
        salida.append(f"== YA PRIMITIVIZADOS: {len(conocidas)} (usa --todo para verlos) ==")
    return "\n".join(salida)


def main(argv: list[str] | None = None) -> int:
    analizador = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    analizador.add_argument("raiz", nargs="?", default=".", help="raíz del repo")
    analizador.add_argument("--min-archivos", type=int, default=3,
                            help="mínimo de archivos de producción (por defecto 3)")
    analizador.add_argument("--todo", action="store_true",
                            help="incluir los conceptos que ya tienen primitiva")
    args = analizador.parse_args(argv)
    raiz = Path(args.raiz).resolve()
    patrones = detectar(raiz, args.min_archivos)
    print(formatear(patrones, raiz, len(_archivos(raiz)), args.min_archivos, args.todo))
    return 0


if __name__ == "__main__":
    sys.exit(main())
