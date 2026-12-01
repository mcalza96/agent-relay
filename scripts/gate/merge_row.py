"""FILA-MERGE-COLA-ANTICIPADA: la fila de merge por proyecto (GATE-SIMPLE, reglas R1 a R3).

Invariante: todo commit de `origin/main` tiene un árbol sobre el que la suite
completa pasó antes de que el commit entrara.

- R1. main solo avanza con un push de la fila a la rama local remota (ver `refmain.LOCAL`).
- R2. Cada `F_k` es el commit de fusión armado en local (padres: la fusión
  anterior y el head de la PR k) y es el mismo commit que la completa probó.
- R3. El push es fast-forward y en orden: F_k se empuja solo cuando F_{k-1} ya
  entró; si main avanzó por fuera, la cadena se rearma desde la primera F
  (es el único caso en que se repite una prueba).

Aquí viven las primitivas (candado del proyecto, fusión, push, confirmación);
el orden y la suite los lleva `cierre.mergear_cadena`.
"""
from __future__ import annotations

from core import main as refmain
from core import receipt_contract
import contextlib
import fcntl
import json
import os
import subprocess
import time

import core.config as gestion

from core import receipt_contract as _contrato

CONFIRMACIONES = 6  # lecturas de GitHub tras el push
ESPERA_CONFIRMACION_S = 2.0


class Conflicto(ValueError):
    """La fusión con el main leído tiene conflictos de texto."""


class MainAvanzo(ValueError):
    """El push fue rechazado porque main avanzó por fuera; la cadena se rearma."""


@contextlib.contextmanager
def candado(project: str):
    """Un solo merge a la vez por proyecto: `<gestion>/.sesiones/merge.lock`."""
    carpeta = os.path.join(gestion.raiz_gestion(project), ".sesiones")
    os.makedirs(carpeta, exist_ok=True)
    with open(os.path.join(carpeta, "merge.lock"), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


def _git(project: str, *args: str, extra: tuple = ()) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *extra, "-C", project, *args], capture_output=True, text=True)


def _fusion_temporal(project: str, main: str, head: str, motivo: str, *, mensaje: str | None = None) -> tuple:
    """(tree, commit) de la fusión head↔main, sin tocar índice ni worktree."""
    def correr(*args, extra=()):
        proc = _git(project, *args, extra=extra)
        if proc.returncode:
            raise ValueError(f"git {' '.join(args)}: {proc.stderr.strip()}")
        return proc.stdout.strip()
    tree = correr("merge-tree", "--write-tree", "--no-messages", main, head).splitlines()[0].strip()
    nombre = _git(project, "config", "user.name").stdout.strip() or "agent-relay"
    correo = _git(project, "config", "user.email").stdout.strip() or "agent-relay@local"
    ident = ("-c", f"user.name={nombre}", "-c", f"user.email={correo}") if mensaje else ("-c", "user.name=gate", "-c", "user.email=gate@local")
    fusion = correr("commit-tree", tree, "-p", main, "-p", head, "-m", mensaje or f"fusion temporal: {motivo}", extra=ident)
    return tree, fusion


def misma_fusion(project: str, a: str, b: str, main: str | None = None) -> bool:
    """Una aprobación sobre `a` vale para `b` si su fusión con main da el mismo
    árbol; conflicto o error, no. Ante fallo de git o sha inválido, False.
    Fail-closed: sin árbol para comparar, no hay herencia."""
    if a == b:
        return True
    try:
        if main is None:
            proc = _git(project, "rev-parse", refmain.REF)
            main = "" if proc.returncode else proc.stdout.strip()
        arboles = [_git(project, "merge-tree", "--write-tree", "--no-messages", main, x)
                   for x in (a, b)]
        if not main or any(p.returncode for p in arboles):
            return False
        return arboles[0].stdout.splitlines()[0].strip() == arboles[1].stdout.splitlines()[0].strip()
    except Exception:
        return False


def traer_main(project: str) -> str:
    """Trae origin/main y devuelve el commit leído (el M de la fila)."""
    for args in (("fetch", "origin", refmain.NOMBRE), ("rev-parse", refmain.REF)):
        proc = _git(project, *args)
        if proc.returncode:
            raise ValueError(f"git {' '.join(args)}: {proc.stderr.strip()}")
    return proc.stdout.strip()


def _de_origin(project: str) -> str:
    url = _git(project, "remote", "get-url", "origin").stdout.strip().rstrip("/")
    partes = url.removesuffix(".git").replace(":", "/").split("/")
    return partes[-2] if len(partes) >= 2 and partes[-2] else "origin"


def mensaje_fusion(project: str, number: int, vista: dict) -> str:
    """Conserva la forma que deja GitHub: «Merge pull request #N from <owner>/<rama>»."""
    dueno = ((vista.get("headRepositoryOwner") or {}).get("login")) or _de_origin(project)
    rama = vista.get("headRefName") or f"pr-{number}"
    titulo = (vista.get("title") or "").strip()
    return f"Merge pull request #{number} from {dueno}/{rama}" + (f"\n\n{titulo}" if titulo else "")


def fusion(project: str, main: str, head: str, number: int, vista: dict) -> str:
    """F: la fusión de `main` y `head` con el mensaje de GitHub. Conflicto → `Conflicto`."""
    # Único punto de gate y mergear: `_fusion_temporal` solo se llama desde
    # aquí, pero la previa ya corre `merge-tree`, así que el driver se fija
    # antes de esa primera lectura (perezoso y barato).
    receipt_contract.asegurar_driver_registros(project)
    previa = _git(project, "merge-tree", "--write-tree", "--no-messages", "--name-only", main, head)
    if previa.returncode == 1:
        raise Conflicto(f"el PR #{number} atrasa origin/main con conflictos de texto: "
                        "no se tocó main ni la rama. Si el pedido no está en línea, reubícalo "
                        f"con `{_contrato.HERRAMIENTA} reubicar`; si está en línea, ponla al día con "
                        f"`{_contrato.HERRAMIENTA} linea sincronizar`; después vuelve a registrar el PR "
                        "y repite; no se mergeó")
    return _fusion_temporal(project, main, head, f"PR #{number}", mensaje=mensaje_fusion(project, number, vista))[1]


def armar_cadena(project, base, pasos):
    """F_1..F_n anticipada: F_k fusiona F_{k-1} (o `base` si k = 1) con head_k.

    Un solo punto de armado: reutiliza `fusion`, sin segunda implementación.
    `pasos` es [(number, head, vista)]; devuelve [F_1, .., F_n]. Conflicto en
    un paso alza `Conflicto` igual que la fusión simple, salvo el solape con
    la F de adelante (COLA-SIN-RECHAZO-POR-SOLAPE): si la primera fusión
    choca contra esa F que aún no mergeó, se prueba contra main. Si contra
    main también choca, sí rechaza; la cola decidirá luego si la de adelante
    entró o cayó y rearmará sobre el main que corresponda.
    """
    fusiones, anterior = [], base
    for indice, (number, head, vista) in enumerate(pasos):
        try:
            anterior = fusion(project, anterior, head, number, vista)
        except Conflicto as conflicto:
            if indice:  # F propia de la cadena: conflicto entre PRs, se mantiene
                raise
            try:
                main = traer_main(project)
            except ValueError:
                raise conflicto from None  # sin main leído, fail-closed
            if not main or main == anterior:
                raise  # la base ya era main: conflicto real, no solape
            anterior = fusion(project, main, head, number, vista)
        fusiones.append(anterior)
    return fusiones


def empujar(project: str, fusion_probada: str, main: str) -> None:
    """R1: push de F a la rama local de main, sin hooks. `MainAvanzo` si main se movió."""
    proc = _git(project, "push", "--no-verify", "origin", f"{fusion_probada}:{refmain.LOCAL}")
    if proc.returncode == 0:
        return
    if _git(project, "fetch", "origin", refmain.NOMBRE).returncode == 0 and traer_main(project) != main:
        raise MainAvanzo(f"origin/main avanzó mientras se probaba {fusion_probada[:12]}")
    raise ValueError(f"git push origin {fusion_probada[:12]}:{refmain.LOCAL}: {proc.stderr.strip()}; no se mergeó")


def confirmar(project: str, number: int, vista_pr) -> None:
    """GitHub debe marcar la PR como mergeada tras el push; si no, error explícito."""
    vista: dict = {}
    for i in range(CONFIRMACIONES):
        vista = vista_pr(project, number)
        if vista.get("state") == "MERGED":
            return
        if i + 1 < CONFIRMACIONES:
            time.sleep(ESPERA_CONFIRMACION_S)
    raise ValueError(f"main avanzó con la fusión de la PR #{number} pero GitHub no la marcó mergeada: "
                     f"{json.dumps(vista)}; cuando GitHub la marque, `mergear` retoma el cierre")
