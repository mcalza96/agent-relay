#!/usr/bin/env python3
"""Épicas de auditoría de solo lectura: medir, validar y muestrear tablas `archivo:línea`.

    auditoria.py fase0 <repo> <EPIC.md> [--alcance carpeta ...]
    auditoria.py validar <repo> <reporte.md> --base <SHA>
    auditoria.py muestrear <repo> <reporte.md> N --base <SHA> [--semilla S]

`fase0` trae origin/main, corre el comando `git grep …` que declara la épica sobre ese SHA y
escribe el piso: líneas y archivos por carpeta, más la tabla esqueleto (`archivo:línea`,
fragmento; clase y criticidad en blanco) y la línea `**Criticidad:**` que el dev llena.
`validar` comprueba que cada `archivo:línea` exista en la base, que su fragmento esté en esa
línea y que la línea `**Criticidad:**` cuadre con el recuento de la tabla; sale con 1 si no.
`muestrear` elige N filas al azar y muestra la línea real (`git show base:ruta`).

Por qué (2026-11-17, TEMPORIZADORES en costos): «19 ocurrencias» eran 18, «9 Bajas» eran 10 y
el piso `git grep -c | wc -l` contaba archivos (20), no líneas (25). Tres números corregidos a
mano que el script da exactos.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths
import argparse
import collections
import random
import re
import shlex
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(_paths.SCRIPTS))
from board.auto_close import _celdas as celdas  # noqa: E402

NIVELES = ("Crítica", "Alta", "Media", "Baja")
SPAN = re.compile(r"(`+)(.+?)\1")
REF = re.compile(r"^([^\s:`]+):(\d+(?:\s*[-,]\s*\d+)*)$")
DECLARADA = re.compile(r"\*\*Criticidad:\*\*(.*)")
CUENTA = re.compile(r"(\d+)\s+(Crítica|Alta|Media|Baja)s?\b")


def git(repo: str, *args: str) -> str:
    r = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if r.returncode:
        raise ValueError(f"git {' '.join(args)}: {r.stderr.strip()}")
    return r.stdout


def _span(texto: str) -> str:
    return f"`` {texto} ``" if "`" in texto else f"`{texto}`"


# `git grep -O<prog>` / `--open-files-in-pager=<prog>` ejecuta un programa: el comando viene de un
# archivo de gestión que cualquier agente edita, así que solo pasan estas opciones; el resto son
# patrones, la revisión y pathspecs.
OPCIONES = "nEPiwclI"


def _solo_opciones_permitidas(args: list[str]) -> None:
    resto = iter(args)
    for a in resto:
        if a == "--":
            return  # lo que sigue son pathspecs
        if a == "-e":
            next(resto, None)  # el patrón puede empezar con «-»
        elif a.startswith("-") and (a.startswith("--") or not set(a[1:]) <= set(OPCIONES)):
            raise ValueError(f"opción «{a}» no permitida en el comando de la épica; "
                             f"solo -n -E -P -i -w -c -l -I -e -- y pathspecs")


def comando_de(epic: str) -> list[str]:
    """El primer `git grep …` entre comillas invertidas de la épica; nada más se ejecuta."""
    m = re.search(r"`(git grep [^`]+)`", Path(epic).read_text(encoding="utf-8"))
    if not m:
        raise ValueError(f"{epic}: sin comando `git grep …` de medición")
    argv = shlex.split(m.group(1))
    _solo_opciones_permitidas(argv[2:])
    if "-n" not in argv and not any(a.startswith("-") and not a.startswith("--") and "n" in a for a in argv[2:]):
        argv.insert(2, "-n")
    return argv


def fase0(repo: str, epic: str, alcance: list[str] | None = None) -> str:
    argv = comando_de(epic)
    git(repo, "fetch", "-q", "origin", refmain.NOMBRE)
    sha = git(repo, "rev-parse", refmain.COMMIT).strip()
    corrido = [sha if a == refmain.REMOTO else a for a in argv]
    if sha not in corrido:
        raise ValueError("el comando de la épica debe buscar en origin/main")
    r = subprocess.run(["git", "-C", repo, *corrido[1:]], capture_output=True, text=True)
    if r.returncode not in (0, 1):
        raise ValueError(f"{' '.join(argv)}: {r.stderr.strip()}")
    filas = []
    for linea in r.stdout.splitlines():
        _, ruta, n, texto = linea.split(":", 3)
        if not alcance or any(ruta == a.rstrip("/") or ruta.startswith(a.rstrip("/") + "/") for a in alcance):
            filas.append((ruta, int(n), texto.strip()))
    por = collections.defaultdict(lambda: [0, set()])
    for ruta, _, _ in filas:
        carpeta = ruta.split("/", 1)[0] if "/" in ruta else "."
        por[carpeta][0] += 1
        por[carpeta][1].add(ruta)
    salida = [f"**Base:** origin/main `{sha}` (traído con fetch). **Comando:** `{' '.join(argv)}`"
              + (f" · alcance {', '.join(alcance)}" if alcance else ""),
              "", f"**Piso:** {len(filas)} líneas en {len({f[0] for f in filas})} archivos.", "",
              "| carpeta | líneas | archivos |", "|---|---|---|"]
    salida += [f"| `{c}` | {v[0]} | {len(v[1])} |" for c, v in sorted(por.items())]
    salida += ["", "**Criticidad:** " + " · ".join(f"? {n}" for n in NIVELES), "",
               f"| # | archivo:línea ({sha[:8]}) | fragmento | clase | crit. |", "|---|---|---|---|---|"]
    for i, (ruta, n, texto) in enumerate(filas, 1):
        corto = texto if len(texto) <= 120 else texto[:119] + "…"
        salida.append(f"| {i} | `{ruta}:{n}` | {_span(corto).replace('|', chr(92) + '|')} |  |  |")
    return "\n".join(salida) + "\n"


def filas_de(reporte: str) -> list[dict]:
    """Filas de toda tabla cuya cabecera tenga una columna `archivo:línea`."""
    out, cols = [], None
    for numero, linea in enumerate(Path(reporte).read_text(encoding="utf-8").splitlines(), 1):
        c = celdas(linea)
        if c is None:
            cols = None
            continue
        bajo = [x.lower() for x in c]
        if any(x.startswith("archivo") for x in bajo):
            cols = {k: next((i for i, x in enumerate(bajo) if x.startswith(k)), None)
                    for k in ("archivo", "fragmento", "crit")}
            continue
        if cols is None or set("".join(c)) <= set("-: "):
            continue
        celda = lambda k: c[cols[k]].replace("\\|", "|") if cols[k] is not None and cols[k] < len(c) else ""
        refs = []
        for _, texto in SPAN.findall(celda("archivo")):
            m = REF.match(texto.strip())
            if m:
                lineas = []
                for parte in re.split(r"\s*,\s*", m.group(2)):
                    a, _, b = parte.partition("-")
                    lineas += [(int(a), int(b or a))]
                refs.append((m.group(1), lineas))
        frag = SPAN.search(celda("fragmento"))
        out.append({"linea": numero, "refs": refs, "fragmento": frag.group(2).strip() if frag else None,
                    "crit": (re.findall(r"[^\W\d_]+", celda("crit")) or [""])[0]})
    return out


VENTANA = 40  # el cuerpo de un setInterval puede cerrar ~35 líneas más abajo (EscanerQr.tsx:97→130)
TOKEN = re.compile(r"[A-Za-z_$][\w$]*|\d+(?:\.\d+)?")


def _calza(fragmento: str, citada: str, siguientes: list[str]) -> bool:
    """Los identificadores y números del fragmento aparecen en orden: el primero en la línea
    citada, el resto dentro de las VENTANA líneas que siguen. Tolera abreviar (`…`), tipos y
    saltos de línea omitidos; no tolera citar un sitio que no es."""
    pedidos = TOKEN.findall(fragmento)
    if not pedidos or pedidos[0] not in TOKEN.findall(citada):
        return False
    reales = iter(TOKEN.findall(" ".join([citada, *siguientes])))
    return all(t in reales for t in pedidos)


class Base:
    def __init__(self, repo: str, base: str):
        self.repo, self.base, self.cache = repo, git(repo, "rev-parse", f"{base}^{{commit}}").strip(), {}

    def lineas(self, ruta: str) -> list[str] | None:
        if ruta not in self.cache:
            try:
                self.cache[ruta] = git(self.repo, "show", f"{self.base}:{ruta}").splitlines()
            except ValueError:
                self.cache[ruta] = None
        return self.cache[ruta]


def validar(repo: str, reporte: str, base: str) -> list[str]:
    b, problemas = Base(repo, base), []
    filas = filas_de(reporte)
    if not filas:
        return [f"{reporte}: sin tabla con columna archivo:línea"]
    for f in filas:
        donde = f"{reporte}:{f['linea']}"
        if not f["refs"]:
            problemas.append(f"{donde}: sin `archivo:línea`")
            continue
        candidatos = []
        for ruta, rangos in f["refs"]:
            contenido = b.lineas(ruta)
            if contenido is None:
                problemas.append(f"{donde}: {ruta} no existe en {b.base[:8]}")
                continue
            for a, z in rangos:
                if not 1 <= a <= z <= len(contenido):
                    problemas.append(f"{donde}: {ruta}:{a}{'-' + str(z) if z != a else ''} fuera del archivo"
                                     f" ({len(contenido)} líneas en {b.base[:8]})")
                    continue
                candidatos += [(contenido[i - 1], contenido[i:i + VENTANA]) for i in range(a, z + 1)]
        if f["fragmento"] is None:
            problemas.append(f"{donde}: sin fragmento entre comillas invertidas")
        elif candidatos and not any(_calza(f["fragmento"], c, sig) for c, sig in candidatos):
            problemas.append(f"{donde}: el fragmento «{f['fragmento']}» no está en las líneas citadas")
        if f["crit"] not in NIVELES:
            problemas.append(f"{donde}: criticidad «{f['crit']}» no es una de {', '.join(NIVELES)}")
    recuento = collections.Counter(f["crit"] for f in filas)
    declaradas = [m.group(1) for m in map(DECLARADA.search, Path(reporte).read_text(encoding="utf-8").splitlines()) if m]
    if not declaradas:
        problemas.append(f"{reporte}: falta la línea **Criticidad:** con el resumen")
    for decl in declaradas:
        dicho = {nivel: int(n) for n, nivel in CUENTA.findall(decl)}
        for nivel in NIVELES:
            if dicho.get(nivel, 0) != recuento[nivel]:
                problemas.append(f"{reporte}: **Criticidad:** dice {dicho.get(nivel, 0)} {nivel},"
                                 f" la tabla tiene {recuento[nivel]}")
    return problemas


def muestrear(repo: str, reporte: str, n: int, base: str, semilla: int | None = None) -> str:
    b, filas = Base(repo, base), [f for f in filas_de(reporte) if f["refs"]]
    elegidas = sorted(random.Random(semilla).sample(filas, min(n, len(filas))), key=lambda f: f["linea"])
    salida = []
    for f in elegidas:
        salida.append(f"## {reporte}:{f['linea']} · fragmento «{f['fragmento']}» · {f['crit']}")
        for ruta, rangos in f["refs"]:
            contenido = b.lineas(ruta) or []
            for a, z in rangos:
                for i in range(a, z + 1):
                    real = contenido[i - 1] if 0 < i <= len(contenido) else "(no existe)"
                    salida.append(f"{ruta}:{i} @ {b.base[:8]}: {real}")
    return "\n".join(salida) + "\n"


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    f0 = sub.add_parser("fase0", help="piso por carpeta y tabla esqueleto sobre origin/main recién traído")
    f0.add_argument("repo"); f0.add_argument("epic"); f0.add_argument("--alcance", nargs="+")
    v = sub.add_parser("validar", help="cada archivo:línea, su fragmento y el recuento de criticidad")
    v.add_argument("repo"); v.add_argument("reporte"); v.add_argument("--base", required=True)
    m = sub.add_parser("muestrear", help="N filas al azar con la línea real de la base")
    m.add_argument("repo"); m.add_argument("reporte"); m.add_argument("n", type=int)
    m.add_argument("--base", required=True); m.add_argument("--semilla", type=int)
    a = p.parse_args(argv)
    try:
        if a.cmd == "fase0":
            print(fase0(a.repo, a.epic, a.alcance), end="")
        elif a.cmd == "muestrear":
            print(muestrear(a.repo, a.reporte, a.n, a.base, a.semilla), end="")
        else:
            problemas = validar(a.repo, a.reporte, a.base)
            for x in problemas:
                print(x)
            if problemas:
                return 1
            print(f"ok: {a.reporte} cuadra con {a.base}")
    except (OSError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
