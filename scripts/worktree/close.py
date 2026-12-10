"""Cierre, merge, rebase y descarte de pedidos.

Puente fino (RUST-64): el git, la porcelana y los recibos se recogen aquí
(los seams `git`, `_ancestor` y `nucleo` siguen inyectables para los
dobles); las decisiones puras viven en `relay request close`
(`close.verificar_cierre`, `close.sello`) y en `relay rules`
(`trailer.*`). `mergear`, `rebase`, `descartar`, la skill y el preview
siguen aquí hasta RUST-61/62/65/66/68.
"""
from __future__ import annotations
from core import main as refmain
from datetime import datetime
from core import rust_puente
import contextlib
import time
import fcntl
import json
import os
import re
import subprocess
import sys
from gate.runner import _carga_1m, _clasificar_total, _registrar_gate, _registrar_total, _traer_revision, SOLO_TESTS, TopeExcedido, gate
from worktree.approvals import exigir as _exigir_aprobacion, _registrar_candados_ok, MSJ_SIN_ROJO_CON_PEDIDO, ui_de_pr as _ui_de_pr
from worktree.state import LANZAR_DIR, _ancestor, _detener, _entry, git, receipt
from core import receipt_contract as _contrato
from gate import merge_row as fila_merge
from worktree import merged_pr as pr_mergeada
from worktree.register import _exigir_frontera, _pedido_de_pr, _pedidos_de_pr, _preview_pr
from messaging.store import abrir_estado, crear_dir_estado  # RUST-25: único escritor



def _exigir_capacidades_harness(project: str, base: str, head: str) -> None:
    import harness
    try:
        base_source = _contrato.fuente_puerto(git, project, base := git(project, "merge-base", base, head))  # solo lo que trae la PR
        head_source = _contrato.fuente_puerto(git, project, head)
    except ValueError:
        return  # repo sin puerto (fixtures): no hay matriz que verificar
    # Decisión del dueño (2026-11-22 16:5x): la compuerta entra a main junto
    # con F1, así que no se aplica a la fusión que la introduce. Se detecta
    # porque la base aún no trae F1 (ni la compuerta ni el ticket F2); en
    # cuanto F1 está en main, rige para toda PR posterior que toque el puerto.
    if ("exigir_capacidades_nuevas" not in base_source
            or ("TICKET_F2" not in base_source and "TICKET_F2" in head_source)):
        return
    def fuentes(ref):
        rutas = git(project, "ls-tree", "-r", "--name-only", ref, os.path.basename(harness._dir_adapters())).splitlines()
        return {ruta.split("/")[1]: git(project, "show", f"{ref}:{ruta}")
                for ruta in rutas if ruta.endswith("/" + _contrato.HARNESS)}
    renombres = {v.split("/")[1]: u.split("/")[1] for estado, u, v in (
        l.split("\t") for l in git(project, "diff", "-M", "--name-status",
                                   base, head, "--", os.path.basename(harness._dir_adapters())).splitlines()
        if l.startswith("R"))}
    harness.exigir_capacidades_nuevas(base_source, head_source,
                                      fuentes(head), fuentes(base), renombres)


def _nativo(accion: str, root: str, *args: str) -> dict:
    """Runs `relay dev_worktree <accion> root … --completo`: the full receipt back, the
    error text without the CLI's «No retires manualmente» line."""
    r = subprocess.run([str(rust_puente._binario()), "dev_worktree", accion, str(root), *args,
                        "--completo"], capture_output=True, text=True)
    if r.returncode:
        raise ValueError(r.stderr.removeprefix("error: ").split("\nNo retires manualmente")[0].strip())
    print(r.stderr, end="", file=sys.stderr)
    return json.loads(r.stdout)


def close_sin_merge(root: str, request_id: str, reporte: str, db_path: str = "") -> dict:
    """RUST-66 step 2: the read-only close is native (`cerrar --sin-merge`)."""
    return _nativo("cerrar", root, "--pedido", request_id, "--sin-merge", "--reporte", reporte)


def rebase(root: str, request_id: str, db_path: str = "", mode: str | None = None) -> dict:
    """RUST-66 step 2: `relay dev_worktree reubicar` is native; the records
    merge driver (Python, `fusionar_registro`) is ensured before it merges."""
    if not mode:
        from core.receipt_contract import asegurar_driver_registros
        asegurar_driver_registros(_entry(root, request_id)["project"])
    return _nativo("reubicar", root, "--pedido", request_id, *([f"--{mode}"] if mode else []))


def close(root: str, request_id: str, integrated_sha: str, db_path: str = "", synchronize: bool = False) -> dict:
    """RUST-66: the close is native (`relay dev_worktree cerrar --pedido`); the full receipt back."""
    return _nativo("cerrar", root, "--pedido", request_id, "--integrado", integrated_sha,
                   *(["--sincronizar"] if synchronize else []))


def _actualizar_skill_instalada(root: str, pm: str | None, ticket: str | None = None,
                               pr: int | None = None, forzar: bool = False) -> str | None:
    """Trae la skill instalada al día tras el merge por el punto único (SKILL-SIGUE-MAIN).

    Delega en `skill_al_dia.sincronizar()` (fetch + `verificar()`): el mismo
    fast-forward limpio, avisos a sesiones y aviso al PO (una vez por sha) que
    usa el barrido. Best-effort: si no se puede sincronizar devuelve None y el
    merge queda intacto; el aviso ya lo mandó `verificar()`, sin duplicarlo.
    """
    from core import installation
    import sweep.skill_sync as skill_al_dia  # R3 (M-2281): acción directa; arista en capas.txt
    if skill_al_dia.sincronizar(raiz_buzon=root, forzar=forzar) is not None:
        return None
    try:
        return git(str(installation.skill_dir()), "rev-parse", "HEAD")
    except Exception:
        return None




@contextlib.contextmanager
def _etapa(etapas: dict | None, nombre: str):
    """Suma el tiempo real de esta etapa a `etapas`; con None no mide nada."""
    t0 = time.perf_counter()
    try:
        yield
    finally:
        if etapas is not None:
            etapas[nombre] = etapas.get(nombre, 0.0) + time.perf_counter() - t0


def _fusionar(project: str, number: int, revisado: str, vista: dict, ticket, pedido, main: str,
              candados_ok: str | None = None) -> str:
    """RUST-66: la cadena es `relay dev_worktree fusionar` (candados, F, gate heredando, turno y empuje)."""
    extra = ["--fila", pedido["id"]] if pedido else ["--base", main]
    extra += ["--candados-ok", candados_ok] if (candados_ok or "").strip() else []
    r = subprocess.run([str(rust_puente._binario()), "dev_worktree", "fusionar", project, "--project", project,
                        "--pr", str(number), "--head", revisado, "--vista", json.dumps(fila_merge._vista(vista)),
                        *extra, *(["--ticket", ticket] if ticket else [])], capture_output=True, text=True)
    print(r.stderr if r.returncode == 0 else "", end="", file=sys.stderr)
    error = {3: TopeExcedido, 4: fila_merge.Conflicto}.get(r.returncode, ValueError)
    if r.returncode:
        raise error(r.stderr.removeprefix("error: ").strip())
    return json.loads(r.stdout)["fusion"]


def _ejecutar_merge(project: str, number: int, revisado: str, candados_ok: str | None = None, *,
                    ticket: str | None = None, post_merge: dict | None = None,
                    etapas: dict | None = None, vista: dict | None = None,
                    _pedido: dict | None = None) -> str:
    """FILA-MERGE-COLA-ANTICIPADA: arma F fuera del candado, corre la completa
    sobre ese F y empuja ese mismo F; solo el empuje va bajo el candado del
    proyecto. Sin reintento ciego: si main avanzó por fuera, la cadena se
    rearma sobre el main nuevo. Con pedido de la cola, la base es la F del merge
    que va delante (o main si no hay) y la F propia se deja en el pedido para
    el de atrás. Devuelve F; GitHub debe marcar la PR mergeada."""
    vista = vista or pr_mergeada._vista_pr(project, number)
    with _etapa(etapas, "fetch"):
        main = fila_merge.traer_main(project)
    _exigir_frontera(project, main, revisado, candados_ok)  # FRONTERA-UNICA: respaldo del registro
    with _etapa(etapas, "gate"):
        fusion = _fusionar(project, number, revisado, vista, ticket, _pedido, main, candados_ok)
    if _pedido is not None:
        _pedido["fusion"] = fusion
    with _etapa(etapas, "merge"):
        fila_merge.confirmar(project, number, pr_mergeada._vista_pr)
    if post_merge is not None:
        with _etapa(etapas, "post"):
            _actualizar_skill_instalada(post_merge["root"], post_merge.get("pm"), ticket=ticket, pr=number)
    return fusion


def _merge_pr(project: str, number: int, head, candados_ok: str | None = None, *,
              ticket: str | None = None, post_merge: dict | None = None,
              harness_matrix_gate: bool = False, merge_auto: bool = False,
              etapas: dict | None = None, _pedido: dict | None = None) -> str:
    """Mergea solo el head dado (función: se evalúa si falta el merge) y cierra el total.
    FILA-MERGE-COLA-ANTICIPADA: un camino; la completa corre sobre el commit fusionado F y ese F
    es el que se empuja a main (`_ejecutar_merge`); solo el empuje va bajo el candado. En rojo no mergea.
    Sin fila total en el camino encolado (el worker escribe su total al completar)."""
    estado = pr_mergeada._vista_pr(project, number)
    if estado.get("state") != "MERGED":
        revisado = head()  # head cambiado: sin fila (mecanismo 24: lo dice el error)
        if post_merge is not None:
            _exigir_aprobacion(project, post_merge["root"], number, revisado)
        inicio = datetime.now().astimezone().isoformat(timespec="seconds")
        carga = _carga_1m()
        resultado, motivo, clasificado = "error", "error", False
        try:
            estado = pr_mergeada._vista_pr(project, number)  # puede haber entrado ya
            if estado.get("state") == "MERGED":
                sha = (estado.get("mergeCommit") or {}).get("oid")
                if not sha:
                    raise ValueError(f"PR #{number} no quedó mergeado: {estado}")
            else:
                with _etapa(etapas, "revision"):
                    git(project, "fetch", "origin", refmain.NOMBRE)
                    _traer_revision(project, number, revisado)
                if harness_matrix_gate:
                    _exigir_capacidades_harness(project, git(project, "rev-parse", refmain.REF), revisado)
                sha = _ejecutar_merge(project, number, revisado, candados_ok, ticket=ticket,
                                      post_merge=post_merge, etapas=etapas, vista=estado,
                                      _pedido=_pedido)
            resultado, motivo = "ok", "arbol-exacto"
        except fila_merge.Conflicto:
            resultado, motivo, clasificado = "error", "conflicto", True
            raise
        except Exception as exc:
            if not clasificado:
                resultado, motivo = _clasificar_total(exc)
            raise
        finally:
            _registrar_total(project, ticket, number, inicio, carga, etapas or {},
                             resultado=resultado, motivo=motivo, regate="omitido")
    elif not (sha := (estado.get("mergeCommit") or {}).get("oid")):
        raise ValueError(f"PR #{number} no quedó mergeado: {estado}")
    git(project, "fetch", "origin", refmain.NOMBRE)  # el cierre busca el commit de merge en origin/main
    return sha


def _exigir_rojo_registrado(data: dict, number: int) -> None:
    """El PR trae el rojo de registrar-pr o una excepción; `SOLO_TESTS` se acepta sola.

    El --sin-rojo manual exige la decisión del dueño en el CLI; la excepción
    automática de tests no la pide. Sin una ni otra, re-registra.
    """
    if (data.get("rojo") or {}).get("head") == data.get("pr_head"):
        return
    if (data.get("sin_rojo") or "").strip():
        return
    raise ValueError(
        f"el PR #{number} se registró sin rojo ni excepción --sin-rojo: vuelve a registrar-pr "
        "(o declara la excepción de refactor con OK del dueño); no se mergeó")


def _mergear_linea(root: str, name: str, pedidos: list, pr: int, db_path: str,
                    candados_ok: str | None = None, *, head: str | None = None,
                    merge_auto: bool = False, _pedido: dict | None = None) -> dict:
    """El PR de una línea: merge del head que el PM registró (ya gateado), cierre de la línea y aviso al PM.

    Un solo camino: `_merge_pr` prueba la fusión F y empuja ese F a main."""
    entradas = [(_entry(root, i), json.loads(receipt(root, i).read_text())) for i in pedidos]
    if any("preview" not in data for _, data in entradas) and not merge_auto and _ui_de_pr(root, pr) is not False:
        raise ValueError(f"registra el preview de la línea (registrar-preview --linea {name}) antes del merge")
    for _, data in entradas:
        _exigir_rojo_registrado(data, pr)
    entry, data = entradas[0]
    if _pedido is None:  # M-742: ya firmado; el motivo viaja en el pedido
        for i in pedidos:
            _registrar_candados_ok(root, i, candados_ok)
    head_fn = (lambda: head) if head is not None else (
        lambda: _preview_pr(entry, data, pr, None, require_open=True)["pr_head"])
    sha = _merge_pr(entry["project"], pr, head_fn, candados_ok, ticket=entry.get("ticket"),
                    harness_matrix_gate=any(data.get("harness_matrix_gate") for _, data in entradas),
                    post_merge={"root": root, "pm": entry["pm"]},
                    merge_auto=merge_auto, etapas={} if merge_auto else None,
                    _pedido=_pedido)
    extra = [*(["--pr-head", head] if head else []), *(["--candados-ok", candados_ok] if (candados_ok or "").strip() else [])]
    return _nativo("cerrar_tras_merge", root, "--linea", name, "--pedido", pedidos[0], "--pr", str(pr), "--sha", sha, *extra)


def cerrar_merge_pedido(root: str, request_id: str, entry: dict, data: dict,
                        number: int, sha: str, db_path: str,
                        candados_ok: str | None = None) -> dict:
    """RUST-66 step 2: `relay dev_worktree cerrar_tras_merge` is native."""
    extra = ["--candados-ok", candados_ok] if (candados_ok or "").strip() else []
    return _nativo("cerrar_tras_merge", root, "--pedido", request_id, "--pr", str(number), "--sha", sha, *extra)


# MERGE-RECHAZO-FILA: el `error:` de `mergear` deja una fila en el escritor del gate.
_RECHAZOS_MERGE = (("sin-gate", "sin-gate"), ("candados", "candados"),
                   ("preview", "preview"), ("solape", "solapamiento|conflicto|compartidos|solape"),
                   ("head-movido", "head|ahead|reubica"), ("cola", "cola"), ("tope", "tope"))


def _rechazo_merge(exc: BaseException, entry, data, pr, head, root) -> None:
    """Fila `mergear`/`rechazo`; resuelve el proyecto sin `entry` (línea y sin pedido)."""
    detalle = str(exc); motivo = next((c for c, p in _RECHAZOS_MERGE if re.search(p, detalle, re.I)), "error"); proyecto = (entry or {}).get("project") or (data or {}).get("project")
    if not proyecto:  # recibo del pedido de la PR: el mismo dato que usa `_mergear_linea`
        proyecto = next((p for i in _pedidos_de_pr(root, pr) if (p := json.loads(receipt(root, i).read_text()).get("project"))), None)
    if not proyecto: import core.projects as proyectos; proyecto = next((r for r, d in proyectos.leer().items() if d.get("gestion") and os.path.realpath(d["gestion"]) == os.path.realpath(os.path.dirname(os.path.abspath(root)))), None)
    if not proyecto: print(f"rechazo de merge PR #{pr}: sin proyecto; no se registra la fila del gate", file=sys.stderr); return
    _registrar_gate(proyecto, dict(inicio=datetime.now().astimezone().isoformat(timespec="seconds"),
        proyecto=os.path.basename(os.path.abspath(proyecto)), ticket=(entry or data or {}).get("ticket"), pr=(data or {}).get("pr", pr),
        sha=head or (data or {}).get("pr_head"), etapa="mergear", resultado="rechazo",
        motivo=motivo, detalle=detalle))


def mergear(root: str, request_id: str | None, pr: int | None, db_path: str,
            candados_ok: str | None = None, *, sin_rojo: str | None = None,
            head: str | None = None, merge_auto: bool = False,
            _pedido: dict | None = None) -> dict:
    """Merge del head revisado + cierre + aviso al PM (--match-head-commit, bajo el candado `.merge.lock` de la cola).

    La completa corre en `_merge_pr` sobre la fusión F; si ya está mergeado, retoma el cierre."""
    crear_dir_estado(os.path.join(root, LANZAR_DIR))
    with abrir_estado(os.path.join(root, LANZAR_DIR, ".merge.lock"), "a+") as _candado_merge:
        fcntl.flock(_candado_merge, fcntl.LOCK_EX)
        try:
            if request_id is None:
                if pr is None:
                    raise ValueError("indica --pedido o --pr")
                found = _pedidos_de_pr(root, pr)
                if not found:
                    raise ValueError(f"PR #{pr} sin pedido: no hay retoque propio; crea el pedido con un PM")
                lineas = {_entry(root, i).get("linea") for i in found}
                if len(lineas) == 1 and None not in lineas:
                    return _mergear_linea(root, lineas.pop(), found, pr, db_path, candados_ok, head=head, merge_auto=merge_auto, _pedido=_pedido)
                request_id = _pedido_de_pr(root, pr)
            if (sin_rojo or "").strip() and sin_rojo.strip() != SOLO_TESTS:
                raise ValueError(MSJ_SIN_ROJO_CON_PEDIDO)
            entry = _entry(root, request_id)
            data = json.loads(receipt(root, request_id).read_text())
            if "pr" not in data:
                raise ValueError("el PM debe registrar-pr antes del merge")
            number = data["pr"]
            ya_mergeada = pr_mergeada._puerta_mergear(entry["project"], data, number, merge_auto)
            if _pedido is None: _registrar_candados_ok(root, request_id, candados_ok)  # M-742
            head_fn = (lambda: head) if head is not None else (
                lambda: _preview_pr(entry, data, pr, None, require_open=True)["pr_head"])
            sha = ya_mergeada if ya_mergeada is not None else _merge_pr(
                entry["project"], number, head_fn, candados_ok, ticket=entry.get("ticket"),
                harness_matrix_gate=data.get("harness_matrix_gate", False),
                post_merge={"root": root, "pm": entry["pm"]},
                merge_auto=merge_auto, etapas={} if merge_auto else None, _pedido=_pedido)
            if ya_mergeada is not None:
                _actualizar_skill_instalada(root, entry["pm"],
                                            ticket=entry.get("ticket"), pr=number)
        except (ValueError, OSError, KeyError) as exc:
            _rechazo_merge(exc, locals().get("entry"), locals().get("data"), pr, head, root)
            raise
        return cerrar_merge_pedido(root, request_id, entry, data, number, sha,
                                   db_path, candados_ok)


# PO-TECNICO (dueño 2026-11-24): sin retoque propio; `mergear` rechaza el PR sin pedido
# con un mensaje que manda a crear el pedido con un PM.
TOPE_RETOQUE = 150


#: Closed relaunch cause list (RELANZAR-MOTIVO). Mirrors
#: `relay-log::relaunch_cause::RELAUNCH_CAUSES`: the single closed list lives
#: in Rust; this tuple only validates the `--detener` bridge before forwarding.
CAUSAS = ("rojo-dev", "alcance-partido", "bug-flujo", "choque-pr", "premisa-falsa")


def descartar(root: str, request_id: str, causa: str, db_path: str = "", detener: bool = False) -> dict:
    """RUST-66 step 2: `relay dev_worktree descartar` is native. `--detener` first interrupts
    the dev's turn through the Python harness port (until the harness chain, RUST-55).
    RELANZAR-MOTIVO: `causa` is one of the closed CAUSAS (no free text)."""
    if causa not in CAUSAS:
        raise ValueError(
            "descartar exige --causa de la lista cerrada: " + "|".join(CAUSAS))
    if detener:
        try:
            entry = _entry(root, request_id)
        except ValueError:
            entry = None  # never launched: nothing to interrupt
        if entry is not None:
            _detener(root, entry)
    return _nativo("descartar", root, "--pedido", request_id, "--causa", causa)
