#!/usr/bin/env python3
"""Origen del registro oficial del gate (GATE-ORIGEN).

Dice si un `project` es el repo del proyecto registrado y es el único punto
que escribe `gates.jsonl` (`_registrar_gate`): deja de escribir solo ante
evidencia positiva de clon ajeno (el `--git-common-dir` de `project` no
coincide con el del proyecto de la gestión; un worktree comparte el del
repo, un clon ajeno trae el suyo). Sin evidencia (sin buzón, `project` no
resuelve a un repo git, o el buzón no conoce proyectos) se escribe como
siempre (best-effort). Desde un clon ajeno el gate igual corre como
diagnóstico pero no deja fila, y lo dice por stderr nombrando el motivo.
`gate.py` lo re-exporta para cierre y registro.

El `git` que se usa es el de los flujos del gate (`dw.gate.git`, resuelto
pereyoso para romper el ciclo): todos los dobles de la suite lo parchan ahí.

REGISTRO-MINIMO: el libro lleva la fila liviana (`fila_para_libro`: conteos, `fallos` y
avisos acotados); ya no hay archivo de detalle aparte. El escritor único es el chokepoint:
`gate.py` sigue armando la fila completa.
"""
from __future__ import annotations

import json
import os
from pathlib import Path

from worktree.state import _proyectos_del_buzon, git
import core.thresholds as umbrales


# LIBRO-GATE-INDEXADO: un solo tope (el K del ticket) para los avisos de tiempo de la fila.
LIBRO_AVISOS_TIEMPO = umbrales.libro_gate_avisos_k


def para_libro(avisos: list | None) -> list | None:
    """Avisos tal como van a la fila de `gates.jsonl` (LIBRO-SIN-AVISOS-GLOBALES).

    Los avisos de tiempo de `frontera` juzgan el historial global, no la
    corrida: cada fila copiaba la misma lista de ~530 tests (108 de 111 MB
    del libro). La fila guarda los primeros y un resumen; el detalle vive en
    el JSONL de duraciones y `frontera.avisos_tiempo` lo recalcula.
    """
    if not avisos:
        return avisos
    tiempo = [a for a in avisos if isinstance(a, str) and " ms en " in a and ": mediana " in a]
    if len(tiempo) <= LIBRO_AVISOS_TIEMPO:
        return avisos
    resto = [a for a in avisos if a not in tiempo]
    return resto + tiempo[:LIBRO_AVISOS_TIEMPO] + [
        f"{len(tiempo) - LIBRO_AVISOS_TIEMPO} avisos de tiempo más ({len(tiempo)} en total; "
        "detalle en frontera.avisos_tiempo)"]


TOPE_FILA_BYTES = 64 * 1024


def fila_para_libro(fila: dict) -> dict:
    """La fila tal como se escribe en `gates.jsonl`: única puerta de tamaño del libro.

    LIBRO-SIN-AVISOS-GLOBALES + LIBRO-GATE-INDEXADO. Del libro solo se leen
    conteos y `fallos`; el detalle completo vive en el log del gate. Sin mutar la fila del llamador:
    - `avisos`: acotados por `para_libro`; `avisos_n` guarda la cantidad real.
    - `junit`: sin las listas (`nombres` duplica `fallos`; `errores_mensajes`,
      `lentos`, etc. se descartan); quedan los contadores.
    """
    out = dict(fila)
    if isinstance(out.get("avisos"), list):
        out["avisos_n"] = len(out["avisos"])
        out["avisos"] = para_libro(out["avisos"])
    junit = out.get("junit")
    if isinstance(junit, dict) and any(isinstance(v, list) for v in junit.values()):
        out["junit"] = {k: v for k, v in junit.items() if not isinstance(v, list)}
    return out


def _origen_registrado(project: str, gestion_dir: str, *, git=None) -> tuple:
    """(registrado, motivo): si `project` es el repo del proyecto registrado.

    Solo hay evidencia positiva de origen ajeno cuando `project` resuelve a
    un repo git Y la gestión conoce proyectos que resuelven a otro repo: ese
    caso no escribe (el gate igual corre como diagnóstico). Todo lo demás es
    best-effort y conserva el comportamiento de hoy: sin buzón
    (`<gestion>/inbox` no existe) no hay registro contra el que comparar; si
    `project` ni siquiera es un repo git, o el buzón no conoce ningún
    proyecto, no hay con qué contrastar y se escribe. El protocolo de tests
    (dobles con proyectos temporales no-git y gestiones temporales sin
    lanzamientos) exige esa compatibilidad: 15 candados preexistentes escriben
    en esas condiciones. `motivo` nombra por qué no (para el aviso).
    """
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    try:
        propio = str(Path(git(project, "rev-parse", "--path-format=absolute",
                               "--git-common-dir")).resolve())
    except Exception:
        # Sin sonda no hay con qué contrastar: best-effort (el `git` real
        # puede estar bloqueado por el protocolo-tests en unitarios, o el
        # proyecto no es un repo). La sonda es total: nunca lanza.
        return True, ""
    raiz = os.path.join(gestion_dir, "inbox")
    if not os.path.isdir(raiz):
        return True, ""
    try:
        conocidos = _proyectos_del_buzon(raiz)
    except Exception:
        conocidos = []
    esperados: list = []
    for cand in conocidos:
        try:
            ref = str(Path(git(cand, "rev-parse", "--path-format=absolute",
                               "--git-common-dir")).resolve())
        except Exception:
            continue
        if ref not in esperados:
            esperados.append(ref)
        if ref == propio:
            return True, ""
    if not conocidos:
        return True, ""
    if not esperados:
        return False, (f"{project} es de origen desconocido: ningún proyecto conocido de la "
                       f"gestión {gestion_dir} resolvió a un repo git")
    return False, (f"{project} es un clon ajeno: su --git-common-dir ({propio}) no coincide "
                    f"con el del proyecto registrado ({', '.join(esperados)})")


def _registrar_gate(project: str, fila: dict) -> None:
    """Agrega 1 fila a `<gestion>/.sesiones/gates.jsonl` (append atómico).

    Solo escribe si `project` es el repo del proyecto registrado (ver
    `_origen_registrado`); desde un clon ajeno el gate igual corre como
    diagnóstico pero no deja fila, y lo dice por stderr.

    Best-effort: si falla, avisa por stderr y el gate NO falla. El detalle
    pesado se recorta antes del append (`fila_para_libro`).
    """
    import sys
    import core.config as gestion
    from gate import runner as _puerta  # perezoso: este punto vive re-exportado ahí y los dobles también
    try:
        gestion_dir = gestion.raiz_gestion(project)
        registrado, motivo = _origen_registrado(project, gestion_dir, git=_puerta.git)
        if not registrado:
            print(f"aviso: gate de diagnóstico, no se registra en {_puerta.GATES}: {motivo}",
                  file=sys.stderr)
            return
        base = os.path.join(gestion_dir, ".sesiones", _puerta.GATES)
        os.makedirs(os.path.dirname(base), exist_ok=True)
        liviana = fila_para_libro(fila)
        linea = json.dumps(liviana, ensure_ascii=False)
        if len(linea.encode("utf-8")) > TOPE_FILA_BYTES:
            print(f"aviso: fila de {_puerta.GATES} de {len(linea) // 1024} KB (tope "
                  f"{TOPE_FILA_BYTES // 1024} KB): revisa qué campo crece", file=sys.stderr)
        with open(base, "a", encoding="utf-8") as f:
            f.write(linea + "\n")
            f.flush()
            os.fsync(f.fileno())
    except Exception as exc:
        print(f"aviso: no se pudo registrar el gate en {_puerta.GATES}: {exc}",
              file=sys.stderr)

