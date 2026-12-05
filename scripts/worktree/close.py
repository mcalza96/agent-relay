"""Cierre, merge, rebase y descarte de pedidos."""
from __future__ import annotations
from core import main as refmain
from core import receipt_contract
from pathlib import Path
from datetime import datetime
from worktree import branch_guard
import concurrent.futures
import contextlib
import fcntl
import gate.queue as gate_cola
import core.config as gestion
import json
import os
import re
import core.roles as roles
import shutil
import subprocess
import sys
import time
import core.thresholds as umbrales
from gate.runner import TopeExcedido, _candados_borrados, _carga_1m, _clasificar_total, _registrar_gate, _registrar_total, _traer_revision, MAIN, SOLO_TESTS, gate, gate_heredando
from worktree.approvals import exigir as _exigir_aprobacion, _registrar_candados_ok, MSJ_SIN_ROJO_CON_PEDIDO, ui_de_pr as _ui_de_pr
from worktree.lines import _borrar_rama_remota, line_requests, _line_path, revertir_integra, close_line, discard_line
from worktree.state import LANZAR_DIR, SOLO_LECTURA, CheckoutConCambios, _ancestor, _binding, cabeza_o_huerfano, _clean, _commit, _detener, _entry, _gitdir, _id, _idle, _integrated, _location, _manual, _retirar_worktree, _traer_main, close_command, git, lane, marker_coincide, metadata, receipt
from worktree import state as _nucleo
from core import receipt_contract as _contrato
from gate import merge_row as fila_merge
from worktree import merged_pr as pr_mergeada
from gate.merge_row import _fusion_temporal  # FILA-MERGE-ARBOL-EXACTO: vive en la fila; gate lo pide aquí
from worktree.register import _exigir_frontera, _pedido_de_pr, _pedidos_de_pr, _preview_pr
from messaging.store import escribir_estado, proyectar_recibo, abrir_estado, crear_dir_estado, borrar_estado  # RUST-25: único escritor


def _transicionar(root, pedido, a=None, **datos):
    return proyectar_recibo(root, pedido, a, _path=receipt(root, pedido), **datos)


def _en_main(project: str, commit: str) -> bool:
    """Solo origin/main prueba: el main local del checkout compartido no es fuente."""
    try:
        return _ancestor(project, commit, git(project, "rev-parse", refmain.REF))
    except ValueError:
        return False


def _traer_main_con_aviso(project: str) -> str | None:
    try:
        _traer_main(project)
    except CheckoutConCambios as exc:
        return f"checkout {exc.checkout} sin sincronizar: tiene cambios rastreados; sincronízalo allí sin descartarlos"
    return None


def _ya_cerrado(project: str, data: dict, sha: str) -> dict:
    """Recibo `closed`: éxito sin tocar nada si su `verified` está en lo integrado; si no, falla."""
    verified = data.get("verified")
    if not verified or not _ancestor(project, verified, sha):
        raise ValueError(f"--integrado {sha[:12]} no está en {refmain.REMOTO}: usa un SHA que contenga la entrega; el recibo sigue verified")
    return data


def _releer_ya_cerrado(path: Path, project: str, sha: str) -> dict | None:
    """Relee antes de cada transición final: si otro cierre ganó, devuelve su recibo."""
    actual = json.loads(path.read_text())
    return _ya_cerrado(project, actual, sha) if actual.get("status") == "closed" else None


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


def close_sin_merge(root: str, request_id: str, reporte: str, db_path: str) -> dict:
    """Cierra un pedido de solo lectura: retira worktree y rama ancla sin merge. La fila la mueve el módulo de estado."""
    entry = _entry(root, request_id)
    path = receipt(root, request_id)
    keys = ("id", "project", "branch", "base", "gestion", "directory", "session")
    tenia_recibo = path.exists()
    data = json.loads(path.read_text()) if tenia_recibo else {key: entry.get(key) for key in keys}
    if any(data.get(key) != entry.get(key) for key in keys):
        raise ValueError("el recibo no corresponde al lanzamiento")
    if data.get("status") == "closed":
        return data
    found = lane(entry["gestion"], entry.get("ticket", ""))
    if found != SOLO_LECTURA:
        raise ValueError(f"{entry.get('ticket')}: Lane «{found or 'sin fila única en epic-*/STATUS.md'}»; "
                         f"--sin-merge solo cierra tickets con Lane «{SOLO_LECTURA}» y no adivina")
    report = Path(reporte).resolve()
    if (not report.is_file() or not report.read_text(encoding="utf-8").strip()
            or Path(entry["gestion"]).resolve() not in report.parents):
        raise ValueError("--reporte debe ser un archivo no vacío dentro de la carpeta de gestión")
    project, directory = entry["project"], entry["directory"]
    branch_ref = f"refs/heads/{entry['branch']}"
    _idle(root, entry)
    # LINEA-REVERT: si el pedido está integrado en su línea, se saca revirtiendo
    # antes de retirar nada; el revert también cubre la pausa (mismo chokepoint).
    revertido = revertir_integra(root, entry, "cerrado sin merge")
    if Path(directory).exists():
        if not marker_coincide(metadata(directory), entry):
            raise ValueError("metadata no coincide")
        _clean(directory)
    present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref],
                             capture_output=True, text=True)
    tip = present.stdout.strip() if present.returncode == 0 else None
    if tip and not revertido and subprocess.run(["git", "-C", project, "diff", "--quiet", entry["base"], tip]).returncode:
        raise ValueError("la rama trae cambios; un ticket de solo lectura no deja commits (usa el cierre con merge)")
    _retirar_worktree(project, directory, forzado=True)
    if tip:
        branch_guard.delete_branch_if_free(project, branch_ref, tip, excluir=directory, git=git)
    campos = {k: v for k, v in data.items() if k not in ("id", "status")}
    return _transicionar(root, request_id, "closed", _esperado=data if tenia_recibo else None,
                        sin_merge=True, reporte=str(report), **campos)


def _reubicando_git(directory: str) -> str | None:
    """Modo de la reubicación en curso, o None."""
    return next((modo for name, modo in (("MERGE_HEAD", "merge"), ("rebase-merge", "rebase"), ("rebase-apply", "rebase"))
                 if (Path(directory) / git(directory, "rev-parse", "--git-path", name)).exists()), None)


def rebase(root: str, request_id: str, db_path: str, mode: str | None = None) -> dict:
    """Lleva la entrega al main actual; solo pedidos sin línea (los de línea, `integrar`)."""
    entry = _entry(root, request_id)
    path = receipt(root, request_id)
    if not path.exists():
        raise ValueError("falta una entrega con commit")
    data = json.loads(path.read_text())
    if any(data.get(key) != entry.get(key) for key in ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite reubicar")
    if entry.get("linea"):
        raise ValueError(
            f"el pedido {request_id} está en la línea {entry['linea']}: no se reubica por pedido; "
            f"el PM lo integra con `{_contrato.HERRAMIENTA} integrar {root} --pedido {request_id}` y pone "
            f"la línea al día con `{_contrato.HERRAMIENTA} linea sincronizar {root} --linea {entry['linea']}`")
    _idle(root, entry)
    directory, project = entry["directory"], entry["project"]
    if not marker_coincide(metadata(directory), entry):
        raise ValueError("metadata no coincide")
    pending = data.get("reubicando")
    if mode is None:
        if pending:
            raise ValueError("reubicación en curso; usa --continuar o --abortar")
        if git(directory, "rev-parse", "HEAD") != data["commit"]:
            raise ValueError("el worktree avanzó después de entregar")
        _clean(directory)
        # Los registros por línea se fusionan como conjuntos: el driver se
        # asegura aquí, antes del `merge-tree` de SOLO-CONFLICTO y del `merge`.
        # `_fusion_temporal` no es punto común de esta rama (reubicar usa git
        # merge en el worktree), así que el punto perezoso va en cada rama.
        receipt_contract.asegurar_driver_registros(project)
        # REUBICAR-SOBRE-ORIGIN: el main local del checkout compartido nadie lo
        # sincroniza; la base es `MAIN` (origin/main), la misma que usan gate y merge.
        target = MAIN
        onto = git(project, "rev-parse", target)
        if subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor", onto, data["commit"]]).returncode == 0:
            return data
        # SOLO-CONFLICTO: la fila ya integra una PR registrada con fusión limpia.
        if data.get("pr") and subprocess.run(["git", "-C", project, "merge-tree", "--write-tree", "--no-messages", onto, data["commit"]], capture_output=True).returncode == 0:
            raise ValueError(f"no hace falta reubicar: la fusión del pedido con origin/main {onto[:12]} es limpia y la fila de merge la integra; reubica solo con conflicto")
        pending = {"desde": data["commit"], "sobre": onto}
        _transicionar(root, request_id, _esperado=data, reubicando=pending)
        data = dict(data, reubicando=pending)
        if subprocess.run(["git", "-C", directory, "merge", "--no-ff", "-m", f"Sincroniza {entry['branch']} con main {onto[:12]}", onto], capture_output=True).returncode:
            raise ValueError(f"conflicto al reubicar sobre {target.removeprefix('refs/remotes/')} {onto[:12]}: resuélvelo en {directory}, "
                             "haz git add y repite con --continuar (o --abortar)")
    elif not pending:
        raise ValueError("no hay reubicación en curso")
    elif mode == "abortar":
        if modo_git := _reubicando_git(directory):
            git(directory, modo_git, "--abort")
        if git(directory, "rev-parse", "HEAD") != pending["desde"]:
            raise ValueError("el worktree no volvió a la entrega original; requiere revisión")
        _transicionar(root, request_id, _esperado=data, _quitar=("reubicando",))
        data = dict(data)
        data.pop("reubicando", None)
        return data
    else:
        unresolved = git(directory, "diff", "--name-only", "--diff-filter=U")
        if unresolved:
            raise ValueError("conflictos sin resolver: " + ", ".join(unresolved.splitlines()))
        if modo_git := _reubicando_git(directory):
            args = ["commit", "--no-edit"] if modo_git == "merge" else ["rebase", "--continue"]
            done = subprocess.run(["git", "-C", directory, "-c", "core.editor=true", *args],
                                  capture_output=True, text=True)
            if done.returncode:
                raise ValueError(f"git {modo_git}: {(done.stderr or done.stdout).strip()}")
    head = git(directory, "rev-parse", "HEAD")
    if git(directory, "symbolic-ref", "HEAD") != f"refs/heads/{entry['branch']}":
        raise ValueError("el worktree no quedó en la rama del pedido")
    git(project, "merge-base", "--is-ancestor", pending["sobre"], head)
    git(project, "merge-base", "--is-ancestor", pending["desde"], head)
    _clean(directory)
    cambios = {"commit": head, "reubicada": data.get("reubicada", []) + [pending]}
    if "preview_current" in data:
        cambios["preview_current"] = False
    _transicionar(root, request_id, _esperado=data, _quitar=("reubicando",), **cambios)
    return {**{k: v for k, v in data.items() if k != "reubicando"}, **cambios}


def _preview_extra(entry: dict, data: dict) -> str | None:
    """Cwd del preview cuando es un worktree detached adicional, validado."""
    preview = data.get("preview")
    if not preview or preview.get("cwd") == entry["directory"]:
        return None
    cwd = preview["cwd"]
    if not Path(cwd).exists():
        return None
    if (not _gitdir(cwd) or metadata(cwd)
            or git(cwd, "rev-parse", "--abbrev-ref", "HEAD") != "HEAD"
            or git(cwd, "rev-parse", "HEAD") != preview["sha"]):
        raise ValueError("el worktree de preview cambió; se conserva")
    return cwd


def close_manual(root: str, request_id: str, integrated_sha: str, synchronize: bool = False) -> dict:
    """Retiro post-merge sin recibo (DREAM-R1, D-12): mismo criterio y estado final que `close`,
    sin suites (M-154), sesión ni preview; no escribe recibo.
    """
    import messaging.mailbox as inbox
    request_id = _id(request_id)
    entry = _manual(root, request_id)
    if entry is None:
        raise ValueError("pedido sin lanzamiento único registrado")
    project = _binding(root, entry["project"])
    sha = _commit(project, integrated_sha)
    branch_ref = f"refs/heads/{entry['branch']}"
    present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref],
                             capture_output=True, text=True)
    tip = present.stdout.strip() if present.returncode == 0 else None
    if tip is None:
        raise ValueError(f"la rama {entry['branch']} no existe; no hay entrega manual que cerrar")
    directory = entry["directory"]
    if Path(directory).exists():
        if git(directory, "rev-parse", "HEAD") != tip:
            raise ValueError("el worktree avanzó después de entregar")
        _clean(directory)
    _integrated(entry, sha, tip)
    aviso = _traer_main_con_aviso(project) if synchronize else None
    if not _en_main(project, sha):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga la entrega (el tip actual o un ancestro posterior a su integración) y repite el cierre")
    with inbox.launch_lock(root):
        if not _en_main(project, sha):
            raise ValueError("main cambió y --integrado ya no está en main; repite con el SHA actual")
        present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref],
                                 capture_output=True, text=True)
        if present.returncode != 0 or present.stdout.strip() != tip:
            raise ValueError("la rama avanzó durante el cierre")
        if Path(directory).exists():
            if git(directory, "rev-parse", "HEAD") != tip:
                raise ValueError("el worktree avanzó durante el cierre")
            _clean(directory)
        _retirar_worktree(project, directory)
        branch_guard.delete_branch_if_free(project, branch_ref, tip, excluir=directory, git=git)
        return {"id": request_id, "project": project, "branch": entry["branch"],
                "directory": directory, "base": entry["base"], "commit": tip,
                "status": "closed", "manual": True, "verified": sha, **({"sin-sincronizar": aviso} if aviso else {})}


def close(root: str, request_id: str, integrated_sha: str, db_path: str, synchronize: bool = False) -> dict:
    """Cierra entrega integrada: verifica, apaga preview y retira worktree y rama; sin suites
    (gate en registrar-pr). --integrado acepta cualquier SHA de main con la entrega.
    """
    try:
        entry = _entry(root, request_id)
    except ValueError as exc:
        if str(exc) != "pedido sin lanzamiento único registrado":
            raise
        return close_manual(root, request_id, integrated_sha, synchronize)
    path = receipt(root, request_id)
    if not path.exists():
        raise ValueError("falta una entrega con commit")
    data = json.loads(path.read_text())
    if any(data.get(key) != entry.get(key) for key in ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") == "superseded":
        raise ValueError(f"entrega superada por {data.get('superseded_by')}; no se cierra: "
                         f"retírala con descartar --pedido {request_id} --motivo \"<texto>\"")
    project, directory = entry["project"], entry["directory"]
    if data.get("status") == "closed":
        if data.get("preview"):
            import worktree.preview_process as preview_process
            preview_process.stop(data["preview"])
        return _ya_cerrado(project, data, _commit(project, integrated_sha))
    _idle(root, entry)
    sha = _commit(project, integrated_sha)
    reanudado = data["status"] == "verified"
    if not _en_main(project, sha) or (reanudado and not _en_main(project, data.get("verified", sha))):
        raise ValueError(f"--integrado {sha[:12]} no está en {refmain.REMOTO}: usa un SHA que contenga la entrega; el recibo sigue verified")
    tip = _commit(project, data["commit"])
    esperados = pr_mergeada._esperados_cierre(project, data, tip)
    aviso = _traer_main_con_aviso(project) if synchronize else None
    tip_en_main = _en_main(project, tip)
    if "preview" not in data and not tip_en_main:
        raise ValueError("falta registrar preview o --sin-preview; no se retira la entrega")
    exists = Path(directory).exists()
    md = metadata(directory) if exists else None
    cabeza, huerfano = None, False
    if reanudado and exists and md is None and not (Path(directory) / ".git").exists():
        if directory != _location(project, entry["id"])[0]:
            raise ValueError("metadata no coincide")
        subprocess.run(["git", "-C", project, "worktree", "unlock", directory], capture_output=True)
        shutil.rmtree(directory)
        git(project, "worktree", "prune")
    elif exists:
        if not marker_coincide(md, entry):
            raise ValueError("metadata no coincide")
        if not reanudado:
            cabeza, huerfano = cabeza_o_huerfano(directory, tip_en_main)
            if not huerfano and cabeza not in esperados and not (tip_en_main and _en_main(project, cabeza)):
                raise ValueError("el worktree avanzó después de entregar")
    elif not tip_en_main and data.get("verified") != sha:
        raise ValueError("el worktree desapareció antes del cierre; requiere revisión")
    _integrated(entry, sha, tip)
    import worktree.deploy as despliegue
    present = subprocess.run(["git", "-C", project, "rev-parse", "--verify",
                              f"refs/heads/{entry['branch']}"], capture_output=True, text=True)
    actual = present.stdout.strip() if present.returncode == 0 else None
    if reanudado:
        if actual is not None and not _en_main(project, actual):
            raise ValueError(f"la rama {entry['branch']} apunta a {actual[:12]}, fuera de origin/main: "
                             "falta integrar ese commit; el recibo sigue verified")
    elif actual is not None and actual not in esperados and not (tip_en_main and _en_main(project, actual)):
        raise ValueError("la rama avanzó durante el cierre")
    extra = _preview_extra(entry, data) if not reanudado else None
    if extra is not None:
        _integrated(entry, sha, data["preview"]["sha"])
        _clean(extra)
    if not reanudado and data.get("preview"):
        import worktree.preview_process as preview_process
        preview_process.stop(data["preview"])
    cambios = {"verified": sha, **({"sin-sincronizar": aviso} if aviso else {})}
    if tip_en_main and (not exists or cabeza != tip or "preview" not in data or "pr" not in data):
        cambios["cerrado-por"] = f"integracion-en-main {sha}"
    if cerrado := _releer_ya_cerrado(path, project, sha):
        return cerrado
    data = _transicionar(root, request_id, "verified", _esperado=data, **cambios)
    if extra is not None and Path(extra).exists():
        git(project, "worktree", "remove", extra)
    _retirar_worktree(project, directory, forzado=huerfano)
    if actual is not None:
        branch_guard.delete_branch_if_free(project, f"refs/heads/{entry['branch']}", actual, excluir=directory, git=git)
    cierre = {"despliegue": despliegue.estado(project, sha)}
    if motivo := _borrar_rama_remota(project, entry["branch"]):
        cierre["rama-remota"] = motivo
    if cerrado := _releer_ya_cerrado(path, project, sha):
        return cerrado
    data = _transicionar(root, request_id, "closed", **cierre)
    texto = despliegue.aviso(data["despliegue"])
    if texto:
        print(texto, file=sys.stderr)
    return data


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


_ESPERA_REINTENTO_S = 10  # reintento corto del merge (solo ante Base branch was modified)


@contextlib.contextmanager
def _etapa(etapas: dict | None, nombre: str):
    """Suma el tiempo real de esta etapa a `etapas`; con None no mide nada."""
    if etapas is None:
        yield
        return
    t0 = time.perf_counter()
    try:
        yield
    finally:
        etapas[nombre] = etapas.get(nombre, 0.0) + time.perf_counter() - t0


def _veredicto_cadena(puerta, fusion, base, number):
    """Puerta de una F: verde (True, "") o rojo atribuido (False, detalle).

    El tope excedido no es culpa de la PR: se propaga sin atribuir rojo.
    """
    try:
        puerta(fusion, base, number)
    except TopeExcedido:
        raise
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "rojo"
        return (False, detalle)
    return (True, "")


def mergear_cadena(project, pasos, *, ticket=None, etapas=None,
                   _puerta=None, _vista=None, _base=None,
                   _registrar=None, _listo=None):
    """Cola anticipada (§1–5): arma F_1..F_n sobre la base con `fila_merge.fusion`,
    corre las suites en paralelo (tope `gate_cola.concurrencia()`, sin otro tope)
    y empuja en orden bajo el candado (solo el empuje va dentro).

    `_registrar` publica cada F apenas se arma, antes de la suite: la fila de
    atrás puede armar sobre ella. `_listo` solo se consulta para empujar: si la
    fila de adelante salió roja, devuelve su base y se rearman las pendientes.

    Si F_j sale roja se descarta y se rearman y reprueban solo las k > j, sin la
    PR j; el rojo se le atribuye solo a ella. Si main avanza por fuera, la cadena
    se rearma desde la primera F. Devuelve (empujados, rojos): [(number, F)] y
    {number: detalle}. `pasos` es [(number, head, vista)].
    """
    puerta = _puerta or (lambda fusion, base, numero: gate_heredando(  # MERGE-ROJO-DE-BASE
        gate, project, fusion, base, ticket=ticket, pr=numero, etapa="mergear"))
    ver_vista = _vista or pr_mergeada._vista_pr
    pendientes = list(pasos)
    with _etapa(etapas, "fetch"):
        base = _base if _base is not None else fila_merge.traer_main(project)
    empujados, rojos = [], {}
    while pendientes:
        cadena = fila_merge.armar_cadena(project, base, pendientes)
        if _registrar is not None:
            _registrar(cadena)  # F anticipada antes de la suite: la de atrás ya arma sobre ella
        with concurrent.futures.ThreadPoolExecutor(max_workers=gate_cola.concurrencia()) as pool:
            veredictos = list(pool.map(lambda args: _veredicto_cadena(puerta, *args),
                                       zip(cadena, [base, *cadena[:-1]],
                                           [n for n, _, _ in pendientes])))
        for (number, head, vista), fusion, (ok, detalle) in zip(
                list(pendientes), cadena, veredictos):
            if not ok:
                rojos[number] = detalle
                pendientes = [p for p in pendientes if p[0] != number]
                break
            if (ver_vista(project, number).get("headRefOid") or head) != head:
                raise ValueError(f"el head del PR #{number} cambió durante el gate; "
                                 "repite registrar-pr; no se mergeó")
            if _listo is not None and (nueva := _listo(base)) is not None and nueva != base:
                base = nueva  # la de adelante salió roja: rearmar sin ella y probar de nuevo
                break
            try:
                with _etapa(etapas, "merge"), fila_merge.candado(project):
                    fila_merge.empujar(project, fusion, base)
            except fila_merge.MainAvanzo:
                with _etapa(etapas, "fetch"):
                    nuevo = fila_merge.traer_main(project)
                if nuevo == base:
                    raise ValueError("main no avanzó tras el rechazo del push; no se mergeó")
                base = nuevo
                break
            base = fusion
            empujados.append((number, fusion))
            pendientes.pop(0)
    return empujados, rojos


def turno_fila(pedido: dict, base: str | None = None) -> str | None:
    """F de adelante apenas se arma; con `base`, None si ya empujó y entró.

    Si la fila de adelante salió roja o no cambia en `gate_tope_s` (umbral de
    configuración), devuelve la base sobre la que se rearma; None = main.
    """
    raiz = gestion.raiz_gestion(pedido["project"])
    tope = umbrales.leer(raiz).get("gate_tope_s", umbrales.POR_DEFECTO["gate_tope_s"])
    inicio = time.monotonic()
    while True:
        merges = sorted((p for p in gate_cola._leer(raiz) if p.get("tipo") == "merge"),
                        key=gate_cola._orden)
        idx = next((i for i, p in enumerate(merges) if p["id"] == pedido["id"]), 0)
        anterior = merges[idx - 1] if idx else None
        if anterior is None:
            return None
        if base is None:
            # TURNO-ROJO-A-MAIN / CLOSE-NO-CRECE: terminada sin empujar no hereda F muerta ni main viejo.
            if anterior.get("estado") != "corriendo" or anterior.get("fusion"):
                return (anterior["fusion"] if anterior.get("empujado")
                        or anterior.get("estado") == "corriendo" else None)
        else:
            if anterior.get("empujado") == base:
                return None
            if anterior.get("estado") != "corriendo":
                # TURNO-FILA-TERMINADA: terminada, solo obliga a rearmar si la cadena propia se armó sobre su F.
                return None if base != anterior.get("fusion") else anterior.get("base") or fila_merge.traer_main(pedido["project"])
        if time.monotonic() - inicio >= tope:
            return anterior.get("base") if base is None else (anterior.get("base") or fila_merge.traer_main(pedido["project"]))
        time.sleep(0.01)


def _registrar_fila(pedido: dict, **campos) -> None:
    """Escribe campos en la fila del pedido (bajo el candado de la cola)."""
    raiz = gestion.raiz_gestion(pedido["project"])
    with gate_cola._bloqueo(raiz):
        filas = gate_cola._leer(raiz)
        for fila in filas:
            if fila["id"] == pedido["id"]:
                fila.update(campos)
        gate_cola._escribir(raiz, filas)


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
    _candados_borrados(project, revisado, candados_ok)
    with _etapa(etapas, "fetch"):
        main = fila_merge.traer_main(project)
    _exigir_frontera(project, main, revisado, candados_ok)  # FRONTERA-UNICA: respaldo del registro
    if _pedido is not None:
        _registrar_fila(_pedido, base=_pedido.get("base"))  # la usa el de atrás si este sale rojo
    base = (_pedido or {}).get("base") or main
    registrar = (lambda cadena: _registrar_fila(_pedido, fusion=cadena[0])) if _pedido else None
    listo = (lambda actual: turno_fila(_pedido, actual)) if _pedido else None
    empujados, rojos = mergear_cadena(project, [(number, revisado, vista)],
                                      ticket=ticket, etapas=etapas, _base=base,
                                      _registrar=registrar, _listo=listo)
    if rojos:
        raise ValueError(rojos[number])
    ((_, fusion),) = empujados
    if _pedido is not None:
        _pedido["fusion"] = fusion  # la fila de atrás arma sobre esta F
        _registrar_fila(_pedido, fusion=fusion, empujado=fusion)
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


def _barrido_tras_merge(root: str) -> None:
    """Dispara el barrido completo tras un cierre de `mergear`, best-effort.

    Cada cierre lo lanza como consumidor suelto; flock y generación funden los
    merges seguidos en una sola pasada. `gh pr merge`/la UI no pasan por aquí:
    los cubre el próximo cierre de `mergear` sobre esa PR (atajo `ya_mergeada`),
    que llega a este mismo punto. Nunca cambia el resultado ni el error del merge.
    """
    try:
        import core.projects as proyectos  # núcleo, como ya hace `_rechazo_merge`
        proyectos.suelto("barrido_maquina", root)
    except (Exception, SystemExit):
        pass


def _cerrar_merge_linea(root: str, name: str, entradas: list, result: dict,
                        pedidos: list, pr: int, sha: str,
                        candados_ok: str | None = None) -> dict:
    """Cierre de la linea tras el merge + aviso al PM (la llama el PM o el worker)."""
    import messaging.routing as ruteo
    if not entradas:
        return result
    vivos = result.get("vivos") or []
    tras = (f"; queda abierta con pedidos vivos posteriores al head: {', '.join(vivos)}, su entrega entra a la línea" if vivos else "")
    aviso = f"Aviso: {result['sin-sincronizar']}. " if result.get("sin-sincronizar") else ""
    pm = entradas[0][0].get("pm") or (roles.po() if aviso else None)
    ruteo.enviar(root, "resultado", "mergear", texto=(
               f"[encargo] línea {name} integrada: PR #{pr} mergeado en main {sha[:12]}; cerrados "
               f"{', '.join(i.split('--')[0] for i in result['cerrados'])}"
               f"{'; sin integrar: ' + ', '.join(result['sin_integrar']) if result['sin_integrar'] else ''}"
               f"{tras}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               f"{aviso}El tablero deriva el estado de los recibos."), pm=pm,
                 **ruteo.hecho_merge(pr, (entradas[0][1] or {}).get("pr_head"), "ok"))
    _barrido_tras_merge(root)
    return result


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
    # `close_line` deriva el head de los recibos; aquí solo el head firmado.
    try:
        result = close_line(root, name, sha, db_path, synchronize=True, pr_head=head)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre de la línea quedó pendiente: {exc}. "
                         f"Cuando se resuelva: {_contrato.HERRAMIENTA} cerrar {root} --linea {name} --integrado {sha} "
                         "--sincronizar") from exc
    return _cerrar_merge_linea(root, name, entradas, result, pedidos, pr, sha, candados_ok)


def cerrar_merge_pedido(root: str, request_id: str, entry: dict, data: dict,
                        number: int, sha: str, db_path: str,
                        candados_ok: str | None = None) -> dict:
    """Cierre del pedido tras el merge + aviso al PM (lo llama el PM o el worker)."""
    import messaging.routing as ruteo
    try:
        result = close(root, request_id, sha, db_path, synchronize=True)
    except ValueError as exc:
        return _nucleo.cierre_pendiente(root, request_id, entry, data, number, sha, exc, close_command(root, request_id, sha), _en_main(entry["project"], sha) if entry.get("project") else False)
    _barrido_tras_merge(root)
    if data.get("status") == "closed" or (result.get("status") == "closed" and (ruta := receipt(root, request_id)).exists() and "cierre-pendiente" in json.loads(ruta.read_text())):
        return result  # reintento: el PM ya fue avisado
    despliegue = (result.get("despliegue") or {}).get("estado", "desconocido")
    aviso = f"Aviso: {result['sin-sincronizar']}. " if result.get("sin-sincronizar") else ""
    pm = entry.get("pm") or (roles.po() if aviso else None)
    ruteo.enviar(root, "resultado", "mergear", texto=(
               f"[encargo] {entry['id'].split('--')[0]} integrado: PR #{number} mergeado en main {sha[:12]} "
               f"(pedido {request_id}); preview apagado, worktree y rama retirados, despliegue {despliegue}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               f"{aviso}El tablero deriva el estado de los recibos."), pm=pm,
                 **ruteo.hecho_merge(number, data.get("pr_head"), "ok"))
    return result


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


def _descartar_pendiente(root: str, request_id: str, motivo: str) -> dict:
    """DESCARTAR-PENDIENTE: saca de la cola un pedido nunca lanzado (sin worktree ni sesión),
    renombrándolo a `<id>.json.discarded`; bajo `launch_lock`, idempotente.
    """
    from datetime import datetime
    request_id = _id(request_id)
    base = os.path.join(root, LANZAR_DIR, f"{request_id}.json")
    actual = next((c for c in (base, base + ".blocked") if os.path.isfile(c)), None)
    if actual is None:
        hecho = base + ".discarded"
        if os.path.isfile(hecho):
            return json.loads(Path(hecho).read_text())
        raise ValueError("pedido sin lanzamiento único registrado")
    data = json.loads(Path(actual).read_text())
    if data.get("id") != request_id:
        raise ValueError("el pedido en cola no corresponde")
    if data.get("status") not in ("pending", "blocked"):
        raise ValueError(f"el pedido en cola está en «{data.get('status')}»; "
                         "solo pending o blocked se descarta sin lanzar")
    data.update(status="discarded", motivo=motivo.strip(),
                fecha=datetime.now().astimezone().isoformat(timespec="seconds"))
    escribir_estado(base + ".discarded", data)
    borrar_estado(actual)
    return data


def _es_stub_sin_entrega(path: Path) -> bool:
    """Recibo sin commit de un pedido que nunca entregó: se retira como `abort`."""
    if not path.exists():
        return False
    data = json.loads(path.read_text())
    return data.get("status") in ("lanzado", "encolado", "bloqueado", "sin_entrega") \
        and not data.get("commit")


def retirar_restos(project: str, entry: dict, tip: str | None, extra: str | None = None,
                   retirar=_retirar_worktree) -> None:
    """Único retiro de worktree, preview extra y rama: lo comparten `descartar` y `reap`.

    Cada llamador declara el chokepoint de retiro: `descartar` lo nombra y el
    candado MCP-HUERFANOS comprueba que el retiro pasa por él.
    """
    retirar(project, entry["directory"], forzado=True)
    if extra is not None:
        retirar(project, extra, forzado=True)
    branch_ref = f"refs/heads/{entry['branch']}"
    present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref],
                             capture_output=True, text=True)
    if tip is not None and present.returncode == 0:
        branch_guard.delete_branch_if_free(project, branch_ref, tip, excluir=entry["directory"], git=git, gestion=entry.get("gestion"), pedido=entry.get("id"))


def retirar_no_finales(root: str, ticket: str, motivo: str, db_path: str) -> dict:
    """Un `dropped`/`deferred` retira los pedidos no finales del ticket; las entregas siguen."""
    if not motivo or not motivo.strip():
        raise ValueError("retirar los pedidos de un ticket exige un motivo")
    import messaging.mailbox as inbox
    from worktree.state import FINAL, launch_records, recibos
    estados = {pid: datos.get("status") for pid, datos, _ in recibos(root)}
    retirados, conservados = [], []
    for entry in launch_records(root):
        if entry.get("ticket") != ticket or not entry.get("id"):
            continue
        pid = entry["id"]
        sit = estados.get(pid)
        if sit in FINAL or (sit is not None and sit not in
                            ("encolado", "lanzado", "bloqueado", "sin_entrega")):
            conservados.append(pid)
            continue
        descartar(root, pid, motivo, db_path)
        retirados.append(pid)
    return {"ticket": ticket, "retirados": retirados, "conservados": conservados,
            "aviso": f"; conservado {', '.join(conservados)} (entrega con PR)" if conservados else ""}


def descartar(root: str, request_id: str, motivo: str, db_path: str, detener: bool = False) -> dict:
    """Retira pedido no integrado: apaga preview, retira worktree y rama forzados, marca
    descartado (idempotente). Sin recibo (ni stub de lanzamiento) delega en
    `entrega.abort`; sin lanzamiento pasa a `.discarded` con su motivo.
    """
    import messaging.mailbox as inbox
    from datetime import datetime
    from worktree.lines import retirar_si_huerfana as _sin_vivos
    if not motivo or not motivo.strip():
        raise ValueError("descartar exige --motivo no vacío")
    gate_cola.retirar_pedido(os.path.dirname(os.path.abspath(root)), root, request_id)
    with inbox.launch_lock(root):
        try:
            entry = _entry(root, request_id)
        except ValueError as exc:
            if str(exc) != "pedido sin lanzamiento único registrado":
                raise
            return _descartar_pendiente(root, request_id, motivo)
        path = receipt(root, request_id)
        if _es_stub_sin_entrega(path):
            # Stub sin commit: se retira bajo el candado para que `abort` lo vea
            # como pedido sin recibo (abort rechaza cualquier `.delivery` presente).
            borrar_estado(path)
        if not path.exists():
            # Sin recibo: LINEA-REVERT y abort fuera del candado (abort toma launch_lock propio).
            revertir_integra(root, entry, "cerrado sin merge")
            delegar = True
        else:
            delegar = False
    if detener:
        _detener(root, entry)
    if delegar:
        from worktree import delivery as _entrega
        _entrega.abort(root, request_id, motivo, db_path)
        entry = _entry(root, request_id)
        path = receipt(root, request_id)
        if path.exists():
            data = json.loads(path.read_text())
            if data.get("status") == "descartado":
                return data
            raise ValueError(f"el pedido {request_id} entregó durante el retiro: "
                             "repite descartar o cierra la entrega")
        campos = {key: entry[key] for key in ("id", "project", "branch", "base",
                                              "gestion", "directory", "session")}
        if entry.get("linea"):
            campos["linea"] = entry["linea"]
        campos.update(motivo=motivo.strip(),
                      fecha=datetime.now().astimezone().isoformat(timespec="seconds"))
        campos.pop("id")  # el único escritor lo toma del argumento `id`
        return _sin_vivos(root, entry, _transicionar(root, request_id, "descartado", **campos))
    entry = _entry(root, request_id)
    path = receipt(root, request_id)
    if not path.exists():
        raise ValueError("falta una entrega con commit")
    data = json.loads(path.read_text())
    if any(data.get(key) != entry.get(key) for key in ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") == "descartado":
        return data
    if data.get("status") == "closed":
        raise ValueError("la entrega ya está cerrada; no se descarta")
    # Entrega superada: su worktree solo sale aquí, aunque el reintento llegara a main.
    if data.get("status") == "verified":
        raise ValueError(f"entrega verificada en {data['verified']}: termina el cierre con "
                         f"cerrar --pedido {request_id} --integrado {data['verified']} ({close_command(root, request_id, str(data['verified']))})")
    if data.get("status") not in ("delivered", "superseded"):
        raise ValueError("solo una entrega pendiente o superada se descarta")
    project = entry["project"]
    tip = _commit(project, data["commit"])
    if data["status"] == "delivered" and _en_main(project, tip):
        raise ValueError("el commit entregado ya está integrado en main: usa cerrar")
    _idle(root, entry)
    revertir_integra(root, entry, "cerrado sin merge")
    directory = entry["directory"]
    if Path(directory).exists():
        if not marker_coincide(metadata(directory), entry):
            raise ValueError("metadata no coincide")
    extra = _preview_extra(entry, data)
    if data.get("preview"):
        import worktree.preview_process as preview_process
        preview_process.stop(data["preview"])
    retirar_restos(project, entry, tip, extra=extra, retirar=_retirar_worktree)
    return _sin_vivos(root, entry, _transicionar(root, request_id, "descartado", _esperado=data,
                      motivo=motivo.strip(),
                      fecha=datetime.now().astimezone().isoformat(timespec="seconds")))

def descartar_linea(root: str, name: str, motivo: str, db_path: str) -> dict:
    """Descarta una línea y devuelve a reported las entregas que se reintegrarán."""
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    deliveries = line_requests(root, name)
    for entry in deliveries:
        if entry.get("linea_integrada"):
            _idle(root, _entry(root, entry["id"]))
    return discard_line(root, name, motivo)
