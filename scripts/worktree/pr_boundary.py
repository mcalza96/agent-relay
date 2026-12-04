#!/usr/bin/env python3
"""Chequeo de frontera sobre una PR: materializa el head con git y delega en
`frontera` las reglas puras (AST y texto, sin subprocesos).

R5 (M-1077): saca de `registro.py` la parte con git (`_frontera_en` y
`_exigir_frontera`) para que el módulo de reglas siga sin subprocesos. Fragmentado
en FRONTERA-OK-REGISTRO: la conciliación (violación sin deuda, entrada muerta)
la llama también `entrega.py` sin motivo; el crecimiento, que sí admite el OK
del dueño, se mide solo en `registro.py` (registrar-pr) y `cierre.py` (merge).
"""
from __future__ import annotations

from core import main as refmain
from pathlib import Path
import json
import os
import re
import shutil
import tempfile

from worktree.state import _commit, _ruta_ticket, git


_FRONTERA = "scripts/frontera.txt"
# M-92140: la regla canónica vive en `gate/boundary.py`; `frontera.py` queda
# como legado de instalaciones anteriores. Se busca primero la nueva.
_REGLA_NUEVA = "scripts/gate/boundary.py"
_REGLA = "scripts/frontera.py"
_RUTAS_REGLA = (_REGLA_NUEVA, _REGLA)

_TABLA_LEGADO = Path(__file__).with_name("tabla_legado_destino.json")


def _tabla_borra_python() -> dict:
    """Tabla «legado → destino» como dato (PLAN §2.2), no como código."""
    return json.loads(_TABLA_LEGADO.read_text(encoding="utf-8"))


def _puente_declarado(entry: dict) -> bool:
    """`queda como puente: <motivo>` en el ticket exime del borrado en esa PR."""
    ruta = _ruta_ticket(entry)
    if ruta is None:
        return False
    try:
        texto = ruta.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    return bool(re.search(r"(?mi)^\s*[-*]?\s*queda como puente:\s*\S", texto))


def _es_epic_rust(entry: dict) -> bool:
    """M-175: el chequeo BORRA-PYTHON corre solo si el ticket es de epic-rust.

    Manda la ruta del ticket; si no existe, se mira la fila en epic-*/STATUS.md.
    """
    if not (entry.get("ticket") or entry.get("id")):
        return False
    ruta = _ruta_ticket(entry)
    if ruta is not None:
        return ruta.parent.parent.name == "epic-rust"
    import board.status as status
    ticket = entry.get("ticket") or entry["id"].split("--")[0]
    gestion = entry.get("gestion")
    if not gestion:
        return False
    return any(Path(f).parent.name == "epic-rust"
               for f, _i, _cs in status._filas(gestion, ticket))


def _exigir_borra_python(entry: dict, project: str, main: str, head: str,
                         archivos: list[str], tabla: dict | None = None) -> None:
    """BORRA-PYTHON: tocar un legado obliga a borrar su Python y sus tests.

    Solo corre para tickets de epic-rust (M-175). Solo mira filas sin
    `excepcion` (ticket dueño vivo) ni `quedan` (adapters/JS/sh). El mensaje
    nombra las rutas exactas que faltan borrar.
    """
    if not _es_epic_rust(entry):
        return
    tabla = _tabla_borra_python() if tabla is None else tabla
    tocados = set(archivos)
    filas = [f for f in tabla.get("filas", [])
             if not f.get("excepcion") and not f.get("quedan")
             and (f["legado"] in tocados
                  or any(a.startswith(f["legado"].rstrip("/") + "/") for a in tocados))]
    if not filas or _puente_declarado(entry):
        return
    borrados = {l for l in git(project, "diff", "--diff-filter=D", "--name-only",
                               "--no-renames", f"{main}...{head}").splitlines() if l.strip()}
    faltan = [p for f in filas for p in f.get("borrar", []) if p not in borrados]
    if faltan:
        raise ValueError(
            "registrar-pr no registra: toca el legado "
            f"{', '.join(sorted(f['legado'] for f in filas))} sin borrar su Python; "
            f"borra en esta PR {', '.join(dict.fromkeys(faltan))} "
            "o declara `queda como puente: <motivo>` en el ticket; no se corre el gate")


def _ruta_regla(raiz: Path, base_con_regla: bool = False) -> Path | None:
    """Primera regla presente en el head: la nueva, y si no, la de siempre.

    Fail-closed: si la base tenía regla y el head no trae ninguna, se rechaza.
    """
    for relativa in _RUTAS_REGLA:
        candidata = raiz / relativa
        if candidata.is_file():
            return candidata
    if base_con_regla:
        raise ValueError(f"frontera: el head borró {_REGLA}; la regla no se puede borrar")
    return None


def _regla_del_arbol(ruta: Path):
    """Carga `frontera.py` del head con nombre propio, sin pisar el `frontera` importado.

    REGLA-ARBOL-PUENTE: si en el head es un puente de una línea (ESTRUCTURA-MOVER),
    se carga el módulo destino del mismo árbol, no el puente: su `exec` importaría
    el paquete nuevo desde el proceso, que puede no tenerlo.
    """
    import importlib.util
    from core import bridge
    if "alias(__name__)" in ruta.read_text(encoding="utf-8"):
        destino = ruta.parent.joinpath(*bridge.destino_de(ruta.stem).split("."))
        ruta = destino.with_suffix(".py") if destino.with_suffix(".py").is_file() else destino / "__init__.py"
    spec = importlib.util.spec_from_file_location("_frontera_del_head", ruta)
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


def _base_con_regla(project: str, base_comun: str) -> bool:
    """¿La base común traía regla? Se consulta solo si el head se quedó sin una.

    M-92140: el fail-closed depende de la base únicamente en ese caso; buscar la
    regla en la base antes de materializar el head es una lectura muerta.
    """
    for relativa in _RUTAS_REGLA:
        try:
            git(project, "show", f"{base_comun}:{relativa}")
            return True
        except ValueError:
            continue
    return False


def _frontera_en(project: str, head: str, base: str) -> tuple[str, set, dict, list]:
    """(texto head, violaciones, deuda, crecimientos) del árbol de `head`.

    `frontera.py` es solo AST y texto: el checkout temporal lo hace aquí, con
    git, sin subprocesos dentro del módulo de reglas. La regla se carga del
    propio árbol del head: una PR que la cambia se evalúa con su versión, no
    con la de la skill instalada. La base de comparación es el merge-base de
    `base` y `head`, no el tip de `base`: una PR atrasada no hereda la deuda
    que main pagó después de que la PR partiera (FRONTERA-BASE-COMUN).
    Fail-closed si no se puede materializar el árbol, si la base común tenía
    frontera y el head no, o si la base común tenía regla y el head la borró.
    M-92140: la regla se busca primero en `gate/boundary.py` y solo después en
    `frontera.py`, en el head; la base se consulta solo si el head no trae
    ninguna, para fallar cerrado sin lecturas muertas en el camino normal.
    """
    import gate.boundary as frontera
    base_comun = git(project, "merge-base", _commit(project, base), _commit(project, head))
    try:
        base_txt = git(project, "show", f"{base_comun}:{_FRONTERA}")
    except ValueError:
        base_txt = ""
    head_txt = ""
    deuda = {}
    violaciones = set()
    regla = frontera  # legado: el head no trae regla propia
    temporal = tempfile.mkdtemp(prefix="frontera-")
    try:
        arbol = os.path.join(temporal, "wt")
        git(project, "worktree", "add", "--detach", arbol, _commit(project, head))
        try:
            raiz = Path(arbol)
            ruta = raiz / _FRONTERA
            head_txt = ruta.read_text(encoding="utf-8") if ruta.is_file() else ""
            ruta_regla = _ruta_regla(raiz)
            if ruta_regla is not None:
                regla = _regla_del_arbol(ruta_regla)
            elif _base_con_regla(project, base_comun):
                raise ValueError(f"frontera: el head borró {_REGLA}; la regla no se puede borrar")
            deuda = regla.parse_deuda(head_txt)
            violaciones = regla.violaciones(raiz)
        finally:
            git(project, "worktree", "remove", "--force", arbol)
    finally:
        shutil.rmtree(temporal, ignore_errors=True)
    if not head_txt and not base_txt:
        return "", set(), {}, []  # legado: el repo aún no tiene el mecanismo
    if not head_txt:
        raise ValueError(f"frontera: el head borró {_FRONTERA}; el mecanismo no se puede borrar")
    # Renames del diff, solo `R<NNN>`: las copias `C` no cuentan (el original
    # sigue existiendo y su fila nueva es deuda nueva). La normalización la
    # hace el `frontera` importado, no la regla del head: una PR atrasada sin
    # esta función se mide igual. `crece` sigue sin cambiar de firma.
    renames = {}
    diff = git(project, "diff", "-M", "--name-status", base_comun, _commit(project, head))
    for linea in diff.splitlines():
        partes = linea.split("\t")
        if len(partes) == 3 and partes[0][:1] == "R" and partes[0][1:].isdigit():
            renames[partes[1]] = partes[2]
    renames.update({v: n for v, n in renames_de_movidos(diff).items() if v not in renames})
    return head_txt, violaciones, deuda, regla.crece(
        frontera.renombrar_deuda(base_txt, renames), head_txt)


def renames_de_movidos(diff: str, tabla=None) -> dict[str, str]:
    """FRONTERA-MOVIDOS: `{vieja: nueva}` de los módulos movidos con puente.

    Un MOVER deja un puente en la ruta vieja, así que git no ve un rename: el
    archivo viejo sigue y el nuevo se agrega. Si `--name-status` agrega la ruta
    nueva que `layout.MODULES` declara y la vieja sigue en el árbol, la deuda
    de la vieja es la misma fila con otra ruta, no una entrada nueva.
    """
    from core import layout
    tabla = layout.MODULES if tabla is None else tabla
    agregados, presentes = set(), set()
    for linea in diff.splitlines():
        partes = linea.split("\t")
        if len(partes) == 2:
            (agregados if partes[0] == "A" else presentes).add(partes[1])
    out = {}
    for viejo, (paquete, nuevo) in tabla.items():
        vieja = "scripts/" + viejo.replace(".", "/") + ".py"
        nueva = f"scripts/{paquete}/{'__init__' if nuevo == '__init__' else nuevo}.py"
        if nueva in agregados and vieja in presentes:
            out[vieja] = nueva
    return out


def _estado_frontera(project: str, base: str, head: str):
    """(texto, violaciones, deuda, crecimientos), o None si no hay mecanismo."""
    if not Path(project, _FRONTERA).is_file():
        return None  # repo sin el mecanismo en el checkout (legado o fixture)
    texto, violaciones, deuda, crecimientos = _frontera_en(project, head, base)
    return (texto, violaciones, deuda, crecimientos) if texto else None


def detalle_frontera(faltan: list, muertas: list) -> list:
    """Texto único de las violaciones de frontera."""
    return ([f"violación sin deuda {r} {p}:{d}" for r, p, d in faltan]
            + [f"entrada muerta {r} {p}:{d}" for r, p, d in muertas])


def _frontera_de_main(project: str) -> list:
    """Violaciones de frontera de origin/main; [] sin dato (rige el rechazo de siempre)."""
    import gate.boundary as frontera
    try:
        main = git(project, "rev-parse", refmain.REF)
        _t, violaciones, deuda, _c = _frontera_en(project, main, main)
        return detalle_frontera(*frontera.conciliar(deuda, violaciones))
    except Exception:
        return []


def _conciliar(deuda: dict, violaciones: set, project: str | None = None,
               quien: str | None = None) -> None:
    """Violación sin deuda o entrada muerta: único punto de este rechazo."""
    import gate.boundary as frontera
    faltan, muertas = frontera.conciliar(deuda, violaciones)
    if faltan or muertas:
        detalle = detalle_frontera(faltan, muertas)
        if project and set(detalle) <= set(_frontera_de_main(project)):  # MAIN-ROJO-UNA-REGLA: ya es rojo en main
            raise ValueError("frontera: rojo de base de main, ya avisado; espera el arreglo: "
                             f"{'; '.join(detalle[:8])}" + ("..." if len(detalle) > 8 else ""))
        raise ValueError("frontera: " + "; ".join(detalle[:8])
                         + ("..." if len(detalle) > 8 else "")
                         + ". El código va en su capa (núcleo, puerto o directorio de adapter) "
                           "o se paga la deuda en la misma PR; no se corre el gate")


def _conciliar_frontera(project: str, base: str, head: str, quien: str | None = None) -> None:
    """Solo la conciliación: la llama `entregar`, que no pasa motivo de OK."""
    estado = _estado_frontera(project, base, head)
    if estado is not None:
        _conciliar(estado[2], estado[1], project, quien)


def _archivos_y_borra(entry: dict, project: str, main: str, head: str, diff: str) -> list[str]:
    """Consume el diff que `register_pr` ya pidió y aplica el chequeo BORRA-PYTHON."""
    archivos = sorted(l for l in diff.splitlines() if l.strip())
    _exigir_borra_python(entry, project, main, head, archivos)
    return archivos


def _exigir_frontera(project: str, base: str, head: str, motivo: str | None = None) -> None:
    """Conciliación + crecimiento: `registrar-pr` (con OK) y merge de respaldo."""
    import gate.boundary as frontera
    estado = _estado_frontera(project, base, head)
    if estado is None:
        return
    _texto, violaciones, deuda, crecimientos = estado
    _conciliar(deuda, violaciones, project)
    if crecimientos and not frontera.ok_dueno(motivo):
        raise ValueError(f"frontera: la deuda crece sin OK del dueño ({'; '.join(crecimientos[:5])}). "
                         'Repite con --candados-ok "OK del dueño M-NNN: <motivo>" '
                         "(el motivo y la firma quedan en el recibo)")
