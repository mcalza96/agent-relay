#!/usr/bin/env python3
"""Candados tocados: the assertions a set of commits removes from test files.

    candados.py <repo> <sha>...     one "sha path: line" per removed assertion; exit 1 if any

Puente (RUST-41): la misma API pública; el escaneo puro vive en
`relay gate --payload-json` (`candado.escanear`, `candado.resumir`). El git
y la elección de la base siguen aquí.

A gate changes only with the human's OK (rule 4). A dev that rewrites an assertion to make its own
change pass weakens the gate it is judged by, and a commit message that says «sin debilitar
candados» is a claim, not evidence. This lists every removed assertion line, so the PM sees it
before closing: a rewrite that keeps the gate is justified in the report, anything else needs the
human's OK. A modified assertion counts as removed (its old line is gone).

Why: on 2026-11-04, 13 of the 21 commits that touched tests in one project removed assertion
lines, several of them under a message that said the gates were intact, and nobody checked.
"""
from __future__ import annotations

import re
import subprocess
import sys

from core import receipt_contract as contrato

ASSERTION = re.compile(r"\b(assert\w*|expect)\s*[.(]|\.should\b|\bassert\s")
SKIP = re.compile(r"@unittest\.skip\w*\b|self\.skipTest\s*\(|pytest\.mark\.skip\w*\b")
NUEVO_TEST = re.compile(r"\+\s*(?:def test_\w*|class\s+\w*Test\b|test\s*\()")


def _llamar(carga: dict) -> dict:
    from core import rust_puente
    return rust_puente.llamar("gate", carga)


def _pruebas_de(diff: str, repo: str) -> list:
    """Rutas del diff que el contrato trata como tests (ROJO-POR-CONTRATO)."""
    rutas = []
    for linea in diff.splitlines():
        if linea.startswith("diff --git "):
            ruta = linea.split(" a/", 1)[-1].split(" b/", 1)[0]
            if ruta not in rutas and contrato.es_test(repo, ruta):
                rutas.append(ruta)
    return rutas


def _tuplas(hallados: list) -> list[tuple[str, str, str]]:
    return [(h["referencia"], h["ruta"], h["linea"]) for h in hallados]


def _skips_en_diff(diff: str, ref: str, repo: str) -> list[tuple[str, str, str]]:
    """(ref, path, line) por skip agregado a un test que ya existía (M-2124).

    El diff de un test NUEVO con skip no cuenta: en el mismo hunk aparece la
    función/clase que lo crea. Saltar un test ajeno sí cuenta como candado.
    """
    return _tuplas(_llamar({"op": "candado.escanear", "diff": diff, "referencia": ref,
                            "pruebas": _pruebas_de(diff, repo), "solo": "omisiones"})["hallados"])


def _borrados_en_diff(diff: str, ref: str, repo: str) -> list[tuple[str, str, str]]:
    """(ref, path, line) por cada línea de aserción que el diff elimina de un test.

    ROJO-POR-CONTRATO: «qué es un test» lo decide el mismo `tests_glob` que
    usa `dw.rojo`: un archivo que uno trata como test, el otro también.
    """
    return _tuplas(_llamar({"op": "candado.escanear", "diff": diff, "referencia": ref,
                            "pruebas": _pruebas_de(diff, repo), "solo": "borrados"})["hallados"])


def removed(repo: str, shas: list[str]) -> list[tuple[str, str, str]]:
    """(sha, path, line) for every assertion line the commits remove from a test file."""
    out = []
    for sha in shas:
        try:
            diff = subprocess.run(["git", "-C", repo, "show", "--format=", "--unified=3", sha],
                                  capture_output=True, text=True, timeout=30).stdout
        except (OSError, subprocess.SubprocessError):
            continue
        pruebas = _pruebas_de(diff, repo)
        if not pruebas:
            continue
        out.extend(_tuplas(_llamar({"op": "candado.escanear", "diff": diff,
                                    "referencia": sha, "pruebas": pruebas})["hallados"]))
    return out


def removed_net(repo: str, base: str, head: str) -> list[tuple[str, str, str]]:
    """(head, path, line) por cada aserción que el diff neto base..head borra de un test.

    Lo borrado y reescrito dentro del PR no cuenta: un rework que corrige su
    propio test nuevo, un revert revertido o un merge de sincronización no
    figuran; solo lo que falta en el head respecto de la base.
    """
    try:
        diff = subprocess.run(["git", "-C", repo, "diff", "--unified=3", base, head, "--"],
                              capture_output=True, text=True, timeout=30).stdout
    except (OSError, subprocess.SubprocessError):
        return []
    pruebas = _pruebas_de(diff, repo)
    if not pruebas:
        return []
    return _tuplas(_llamar({"op": "candado.escanear", "diff": diff,
                            "referencia": head, "pruebas": pruebas})["hallados"])


# CANDADOS-REGISTRO-MAIN: la base de los borrados la elige este módulo, igual
# que `approvals.prefirma_de_pr`: origin/main si el repo la tiene, si no la base
# del recibo. register.py solo entrega su `git` (inyectable en los dobles).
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
    # El mismo `git` de register.py: ni un segundo subprocess ni una segunda
    # fuente de main. Sin la ref (o con un doble que no la tiene), cae a la base.
    try:
        base = refmain.sha(project, git=git)
    except Exception:
        base = ""
    base = base or base_recibo
    if not base:
        return []
    try:
        return removed_net(project, git(project, "merge-base", base, head), head)
    except Exception:
        return []


def summary(found: list[tuple[str, str, str]], files: int = 3) -> str:
    """One line for a message: how many, and in which files."""
    return str(_llamar({"op": "candado.resumir",
                        "hallados": [{"referencia": ref, "ruta": ruta, "linea": linea}
                                     for ref, ruta, linea in found],
                        "archivos": files})["texto"])


# R4 (REVISOR-UNA-VUELTA): el armado del texto de candados vive con su lector.
# Antes estaba en worktree/register.py, que rebasó el tope R5 por el disparo del
# revisor del PO; se mueve aquí sin comprimir ni cambiar el texto ni la firma.
def parte_candados(pr: int, head: str, borrados: list) -> str:
    """Parte ya armada del aviso de firma: resumen del gate y comando de un paso."""
    return (f"candados: {summary(borrados)}; "
            f'aprobar --pr {pr} --sha {head} --candados-ok "<M-NNN>: <motivo>"')


def encargo_candados(entry: dict, data: dict, borrados: list) -> str:
    """Encargo al PM para que pida la autorización antes de la firma."""
    ticket = entry.get("ticket") or entry["id"]
    head = data["pr_head"]
    reemplazos = " ".join(f"--reemplazo {ruta}::{linea[:60]}"
                          for _, ruta, linea in borrados)
    comando = (f"relay inbox send --pide candados-ok "
               f"--ticket {ticket} --head {head} {reemplazos} "
               f'"reemplazo declarado en el reporte de {ticket}"')
    return (f"[encargo] PR #{data['pr']} borra {summary(borrados)}; antes de firmar "
            f"pide la autorización con: {comando}")


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    found = removed(argv[0], argv[1:])
    for sha, path, line in found:
        print(f"{sha} {path}: {line}")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
