#!/usr/bin/env python3
"""BARRIDO-MAQUINA: un barrido por máquina, cuota por proyecto e hijos con tope.

El plist único pasa los repos en `ProgramArguments`. La pasada decide barato
qué proyectos tienen trabajo, los ordena por su marca de barrido, reparte el
presupuesto P y corre cada uno en un hijo con tope igual a su cuota. Un hijo
que vence o falla se anota y no tumba a los siguientes.

Vive aparte de `barrido.py` por decisión del dueño (2026-11-26): el barrido del
núcleo no crece de 983 líneas y la deuda R5 no sube.
"""
from __future__ import annotations

import math
import os
import subprocess
import sys
import time

from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento

import sweep.sweep as barrido
import core.consumer as consumidor
import launcher.background_cost as costo_fondo
import wakeup.wake as despertar
import core.config as gestion
import messaging.mailbox as inbox
import wakeup.sessions as pm_sessions
import core.projects as proyectos
import core.thresholds as umbrales
import wakeup.wake_loop as wake_nucleo


def en_celda(fn, *args, **kwargs):
    """Corre una pasada del fondo con la celda que `sincronizar` acaba de escribir.

    `check` y `lanzables` leen esa celda (desfase de a lo más una vuelta) en vez
    de derivar de nuevo. El ámbito vive aquí y no en `barrido.py`: la deuda R5
    no sube y el núcleo se queda en 983 líneas (M-907/M-921).
    """
    import board.status as status
    with status.con_fondo():
        return fn(*args, **kwargs)


def tiene_trabajo(repo: str, *, root: str | None = None, debe=None) -> bool:
    """¿Hay trabajo en este proyecto? Regla barata de FONDO-SUB10, sin procesos.

    `despertar.debe_despertar` decide por buzón (sesión + no-leídos + no
    anunciados). Un buzón sin sesión registrada también cuenta: su correo
    huérfano sigue necesitando el check y el archivo de esta pasada.
    """
    root = root if root is not None else wake_nucleo.mailbox_root(repo)
    debe = debe if debe is not None else despertar.debe_despertar
    registros = pm_sessions.registry(root)
    for pm in registros:
        try:
            if debe(root, pm):
                return True
        except (Exception, SystemExit):
            continue
    for pm in inbox.mailboxes(root):
        if pm in registros:
            continue
        try:
            if any(m.unread for m in inbox.messages(root, pm)):
                return True
        except (Exception, SystemExit):
            continue
    return False


def ordenar_por_atencion(repos, *, raiz=None) -> list[str]:
    """Primero el proyecto cuya marca de barrido es más antigua (sin inanición)."""
    raiz = raiz or wake_nucleo.mailbox_root

    def antiguedad(repo: str) -> float:
        try:
            return os.path.getmtime(os.path.join(raiz(repo), barrido.BARRIDO_MARCA))
        except (Exception, SystemExit):
            return 0.0

    return sorted(dict.fromkeys(repos), key=lambda r: (antiguedad(r), r))


def cuota_para(restante: float, pendientes: int, minimo: float) -> float:
    """`restante / pendientes` sin bajar del mínimo por proyecto con trabajo."""
    if pendientes <= 0:
        return 0.0
    if restante <= 0:
        return 0.0
    return max(restante / pendientes, minimo)


def repartir(repos, *, presupuesto=None, minimo=None, usado=None) -> dict[str, float]:
    """Cuota por proyecto: lo que uno no usa pasa a los siguientes.

    `usado` (repo -> segundos consumidos) permite repartir con el gasto real de
    los que ya corrieron; sin él se asume que cada uno agota su cuota.
    """
    presupuesto = umbrales.barrido_presupuesto_s if presupuesto is None else presupuesto
    minimo = umbrales.barrido_cuota_minima_s if minimo is None else minimo
    usado = usado or {}
    restante = float(presupuesto)
    cuotas: dict[str, float] = {}
    repos = list(repos)
    for i, repo in enumerate(repos):
        cuotas[repo] = cuota_para(restante, len(repos) - i, minimo)
        restante = max(0.0, restante - float(usado.get(repo, cuotas[repo])))
    return cuotas


def _es_doble(fn) -> bool:
    """True si un test sustituyó el callable por un doble (sin efecto real)."""
    return hasattr(fn, "assert_called_with")


def barrer_en_hijo(repo: str, cuota_s: float, *, root: str | None = None,
                   correr=None, reloj=None) -> bool:
    """Corre la pasada de un proyecto con tope duro `cuota_s`; nunca tumba la pasada.

    `correr(argv, timeout=...)` es el doble de los candados. En la suite no se
    lanza ningún proceso (mismo protocolo que los tests del núcleo): se llama a
    `barrer` en este proceso para que apliquen los dobles; si el test dobló
    `subprocess.run`, se usa ese doble para poder verificar el `timeout`. Un
    fallo o vencimiento deja su línea en `.wakes.log` y en `costo-fondo.jsonl`
    del proyecto y devuelve False.
    """
    reloj = reloj or time.time
    t0 = reloj()
    try:
        root = root if root is not None else wake_nucleo.mailbox_root(repo)
    except (Exception, SystemExit):
        root = None
    argv = [sys.executable, str(_paths.ruta_nueva("barrido")), repo]
    try:
        if correr is not None:
            correr(argv, timeout=cuota_s)
        elif _es_doble(subprocess.run) or not gestion.en_suite():
            subprocess.run(argv, check=True, timeout=cuota_s,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        else:
            barrido.barrer(repo)
    except (Exception, SystemExit) as exc:
        if root is not None:
            try:
                wake_nucleo.log(root, "barrido",
                                f"{repo}: hijo falló ({type(exc).__name__}: {exc})")
            except (Exception, SystemExit):
                pass
        costo_fondo.anotar("sweep", root or repo, t0 * 1000.0,
                           f"error: {type(exc).__name__}")
        return False
    return True


def marcar_atencion(repos, *, raiz=None, reloj=None) -> None:
    """Actualiza la marca de barrido de los atendidos, sin inanición.

    Se toca en orden inverso al de la pasada con instantes crecientes: quien
    corrió último queda con la marca más antigua y empieza la vuelta siguiente.
    Best-effort: un buzón mudo no tumba la pasada.
    """
    reloj = reloj or time.time
    raiz = raiz or wake_nucleo.mailbox_root
    t = reloj()
    for i, repo in enumerate(reversed(list(repos))):
        try:
            marca = os.path.join(raiz(repo), barrido.BARRIDO_MARCA)
            if not os.path.isdir(os.path.dirname(marca)):
                continue
            if not os.path.exists(marca):
                open(marca, "w").close()
            momento = t + i
            os.utime(marca, (momento, momento))
        except (Exception, SystemExit):
            pass


def barrer_maquina(repos, *, presupuesto=None, minimo=None, tiene=None,
                   orden=None, raiz=None, correr=None, reloj=None) -> list[str]:
    """Una pasada del barrido único sobre los repos del único plist.

    Decide con `tiene_trabajo`, ordena por marca, reparte P con piso y corre
    cada proyecto en un hijo. El gasto real se descuenta del restante, así lo
    que uno no usa pasa a los siguientes; si solo uno tiene trabajo recibe P.
    Con un solo repo no hay reparto que decidir: recibe P completo y se barre
    aunque no haya no-leídos (el check y el archivo siguen debiendo correr).
    """
    reloj = reloj or time.time
    raiz = raiz or wake_nucleo.mailbox_root
    repos = list(repos)
    tiene = tiene or (lambda repo: len(repos) == 1 or tiene_trabajo(repo))
    orden = orden or (lambda candidatos: ordenar_por_atencion(candidatos, raiz=raiz))
    candidatos = []
    for repo in dict.fromkeys(repos):
        try:
            if tiene(repo):
                candidatos.append(repo)
        except (Exception, SystemExit):
            continue
    if not candidatos:
        return []
    pendientes = list(orden(candidatos))
    minimo = umbrales.barrido_cuota_minima_s if minimo is None else minimo
    restante = float(presupuesto if presupuesto is not None
                     else umbrales.barrido_presupuesto_s)
    salidas: list[str] = []
    atendidos: list[str] = []
    for i, repo in enumerate(pendientes):
        cuota = cuota_para(restante, len(pendientes) - i, minimo)
        if cuota <= 0:
            salidas.append(f"{repo}: sin cuota, se salta")
            continue
        try:
            root = raiz(repo)
        except (Exception, SystemExit):
            root = None
        t0 = reloj()
        ok = barrer_en_hijo(repo, cuota, root=root, correr=correr, reloj=reloj)
        gasto = max(0.0, min(reloj() - t0, cuota))
        restante = max(0.0, restante - gasto)
        atendidos.append(repo)
        salidas.append(f"{repo}: " + ("barrido" if ok else "error, sigue el siguiente"))
    marcar_atencion(atendidos, raiz=raiz, reloj=reloj)
    return salidas


def _sincronizar_status(root: str | None) -> None:
    """STATUS-TRAS-MERGE: la pasada tras el merge también escribe el STATUS.

    Marca el barrido como reciente, y con eso el fondo omite su pasada
    siguiente: si no sincroniza aquí, la fila del ticket mergeado queda
    vieja hasta el próximo evento (de noche, horas) y `lanzables` no ve
    liberados a los tickets que dependen de él. Best-effort: un fallo no
    tumba la pasada.
    """
    if not root:
        return
    import board.status as status  # perezoso, como en la pasada del fondo
    try:
        status.sincronizar(os.path.dirname(os.path.abspath(root)))
    except (Exception, SystemExit):
        pass


def _tras_merge(repo: str, root: str, *, reloj=None) -> bool:
    """Una pasada de este proyecto: barrido, marcas y fila de costo; no encadena."""
    reloj = reloj or time.time
    t0 = reloj() * 1000.0
    salidas = barrido.barrer(repo)
    omitido = any("otro barrido en curso" in str(s) for s in salidas or [])
    if not omitido:
        _sincronizar_status(root)
    barrido.marcar_barrido(repo)
    marcar_atencion([repo], raiz=lambda _repo: root, reloj=reloj)
    costo_fondo.anotar(
        "sweep", root, t0,
        "omitido: otro barrido en curso" if omitido else "hizo: tras-merge")
    return False


def _repo_de(root: str) -> str | None:
    """Repo registered for this mailbox; None when the gestion has none.

    RUST-32: local copy of the retired `state_notices.repo_de`.
    """
    gestion = os.path.dirname(os.path.abspath(root))
    for entrada in proyectos.lista():
        try:
            if os.path.realpath(entrada.get("gestion") or "") == os.path.realpath(gestion):
                return entrada.get("repo") or None
        except (OSError, ValueError):
            continue
    return None


def main(argv: list[str] | None = None) -> int:
    """`relay barrido_maquina <buzón>`: consumidor suelto de un solo proyecto.

    Sin reloj propio: la cadencia la pone `asegurar` (flock + generación) y el
    arriendo usa el presupuesto de una pasada. Los merges seguidos se funden.
    """
    argv = sys.argv[1:] if argv is None else list(argv)
    if len(argv) != 1 or argv[0].startswith("-"):
        print("uso: barrido_maquina <buzón>", file=sys.stderr)
        return 2
    try:
        root = gestion.buzon(argv[0])
    except ValueError as exc:
        print(f"barrido_maquina: {exc}", file=sys.stderr)
        return 2
    repo = _repo_de(root)
    if not repo:
        print(f"barrido_maquina: {root} sin repo registrado", file=sys.stderr)
        return 1
    consumidor.correr(
        "barrido_maquina", root,
        lambda: _tras_merge(repo, root),
        relanzar=lambda: proyectos.suelto("barrido_maquina", root),
        tope=math.inf, plazo_s=umbrales.barrido_presupuesto_s)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
