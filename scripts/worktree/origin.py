#!/usr/bin/env python3
"""Origen del registro oficial del gate (GATE-ORIGEN, RUST-42, puente).

Misma API que antes; el recorte de la fila vive en el binario
(`relay gate_cola --payload-json`, ops `evidencia.for_book` y
`evidencia.book_row`). La sonda de origen y el append siguen aquí: son
lectura y mecánica del llamador, no decisión.

REGISTRO-MINIMO: el libro lleva la fila liviana; ya no hay archivo de
detalle aparte. El escritor único es el chokepoint: `gate.py` sigue
armando la fila completa.
"""
from __future__ import annotations

import json
import os
from pathlib import Path

from worktree.state import _proyectos_del_buzon, git
import core.thresholds as umbrales
from core import rust_puente


# LIBRO-GATE-INDEXADO: un solo tope (el K del ticket) para los avisos de tiempo de la fila.
LIBRO_AVISOS_TIEMPO = umbrales.libro_gate_avisos_k


def para_libro(avisos: list | None) -> list | None:
    """Avisos tal como van a la fila de `gates.jsonl` (LIBRO-SIN-AVISOS-GLOBALES).

    Los avisos de tiempo de `frontera` juzgan el historial global, no la
    corrida: cada fila copiaba la misma lista de ~530 tests. La fila guarda
    los primeros y un resumen; el detalle vive en el JSONL de duraciones y
    `frontera.avisos_tiempo` lo recalcula.
    """
    if not avisos:
        return avisos
    return rust_puente.llamar("gate_cola", {"op": "evidencia.for_book", "avisos": list(avisos),
                                             "tope": int(LIBRO_AVISOS_TIEMPO)})["avisos"]


TOPE_FILA_BYTES = 64 * 1024


def fila_para_libro(fila: dict) -> dict:
    """La fila tal como se escribe en `gates.jsonl`: única puerta de tamaño del libro.

    LIBRO-SIN-AVISOS-GLOBALES + LIBRO-GATE-INDEXADO. Sin mutar la fila del llamador.
    """
    return dict(rust_puente.llamar("gate_cola", {"op": "evidencia.book_row", "fila": dict(fila),
                                                 "tope": int(LIBRO_AVISOS_TIEMPO)})["fila"])


def _origen_registrado(project: str, gestion_dir: str, *, git=None) -> tuple:
    """(registrado, motivo): si `project` es el repo del proyecto registrado.

    Solo hay evidencia positiva de origen ajeno cuando `project` resuelve a
    un repo git Y la gestión conoce proyectos que resuelven a otro repo: ese
    caso no escribe (el gate igual corre como diagnóstico). Todo lo demás es
    best-effort y conserva el comportamiento de hoy.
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
