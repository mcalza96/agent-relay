"""Cierre, merge, retoque, rebase y descarte de pedidos."""
from __future__ import annotations

from pathlib import Path
from datetime import datetime
import contextlib
import fcntl
import gate_cola
import gestion
import glob
import json
import os
import re
import pr_watch
import roles
import shlex
import shutil
import subprocess
import sys
import time
from .gate import _candados_borrados, _carga_1m, _clasificar_total, _comando_incremental, _correr_en_temporal, _forma_descubrimiento, _gate_base_de, _modulos_afectados, _previa_fusion, _registrar_gate, _registrar_total, _resumen_junit, _tres, _rojo_sin_fix, _stems_globales, _suite_vacia, _traer_revision, _via_sin_regate, GATES, SOLO_TESTS, gate
from .aprobaciones import exigir as _exigir_aprobacion, _registrar_candados_ok, _sesion_firma, MSJ_SIN_ROJO_CON_PEDIDO
from .lineas import _borrar_rama_remota, _line_requests, _line_path, _revertir_integra, close_line, discard_line
from .nucleo import LANZAR_DIR, SOLO_LECTURA, CheckoutConCambios, _ancestor, _binding, _clean, _commit, _detener, _entry, _gitdir, _id, _idle, _integrated, _location, _manual, _retirar_worktree, _traer_main, close_command, git, lane, metadata, receipt, sync_main
from . import contrato as _contrato
from . import pr_mergeada
from .registro import _exigir_frontera, _pedido_de_pr, _pedidos_de_pr, _preview_pr
from .transicion import escribir_estado, transicionar


def _transicionar(root, pedido, a=None, **datos):
    return transicionar(root, pedido, a, _path=receipt(root, pedido), **datos)


def _en_main(project: str, commit: str, *, con_local: bool = False) -> bool:
    """M-277: origin/main prueba; `con_local` solo admite además el local en `--integrado`."""
    refs = ("refs/remotes/origin/main", "refs/heads/main") if con_local else ("refs/remotes/origin/main",)
    for ref in refs:
        try:
            if _ancestor(project, commit, git(project, "rev-parse", ref)):
                return True
        except ValueError: continue
    return False


def _traer_main_con_aviso(project: str) -> str | None:
    try:
        _traer_main(project)
    except CheckoutConCambios as exc:
        return f"checkout {exc.checkout} sin sincronizar: tiene cambios rastreados; sincronízalo allí sin descartarlos"
    return None


def _exigir_capacidades_harness(project: str, base: str, head: str) -> None:
    import harness
    try:
        base_source = git(project, "show", f"{base}:scripts/{_contrato.HARNESS}")
        head_source = git(project, "show", f"{head}:scripts/{_contrato.HARNESS}")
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
    revertido = _revertir_integra(root, entry, "cerrado sin merge")
    if Path(directory).exists():
        if metadata(directory) != {key: entry[key] for key in keys if key != "session"}:
            raise ValueError("metadata no coincide")
        _clean(directory)
    present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref],
                             capture_output=True, text=True)
    tip = present.stdout.strip() if present.returncode == 0 else None
    if tip and not revertido and subprocess.run(["git", "-C", project, "diff", "--quiet", entry["base"], tip]).returncode:
        raise ValueError("la rama trae cambios; un ticket de solo lectura no deja commits (usa el cierre con merge)")
    _retirar_worktree(project, directory, forzado=True)
    if tip:
        git(project, "update-ref", "-d", branch_ref, tip)
    campos = {k: v for k, v in data.items() if k not in ("id", "status")}
    return _transicionar(root, request_id, "closed", _esperado=data if tenia_recibo else None,
                        sin_merge=True, reporte=str(report), **campos)


def _rebasing(directory: str) -> bool:
    return any((Path(directory) / git(directory, "rev-parse", "--git-path", name)).exists()
               for name in ("rebase-merge", "rebase-apply"))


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
    if metadata(directory) != {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory")}:
        raise ValueError("metadata no coincide")
    pending = data.get("reubicando")
    if mode is None:
        if pending:
            raise ValueError("reubicación en curso; usa --continuar o --abortar")
        if git(directory, "rev-parse", "HEAD") != data["commit"]:
            raise ValueError("el worktree avanzó después de entregar")
        _clean(directory)
        target = "refs/heads/main"
        onto = git(project, "rev-parse", target)
        if subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor", onto, data["commit"]]).returncode == 0:
            return data
        pending = {"desde": data["commit"], "sobre": onto}
        _transicionar(root, request_id, _esperado=data, reubicando=pending)
        data = dict(data, reubicando=pending)
        if subprocess.run(["git", "-C", directory, "rebase", onto], capture_output=True).returncode:
            raise ValueError(f"conflicto al reubicar sobre {target[11:]} {onto[:12]}: resuélvelo en {directory}, "
                             "haz git add y repite con --continuar (o --abortar)")
    elif not pending:
        raise ValueError("no hay reubicación en curso")
    elif mode == "abortar":
        if _rebasing(directory):
            git(directory, "rebase", "--abort")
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
        if _rebasing(directory):
            done = subprocess.run(["git", "-C", directory, "-c", "core.editor=true", "rebase", "--continue"],
                                  capture_output=True, text=True)
            if done.returncode:
                raise ValueError(f"git rebase --continue: {(done.stderr or done.stdout).strip()}")
    head = git(directory, "rev-parse", "HEAD")
    if git(directory, "symbolic-ref", "HEAD") != f"refs/heads/{entry['branch']}":
        raise ValueError("el worktree no quedó en la rama del pedido")
    git(project, "merge-base", "--is-ancestor", pending["sobre"], head)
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
    import inbox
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
    if not _en_main(project, sha, con_local=True):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga la entrega (el tip actual o un ancestro posterior a su integración) y repite el cierre")
    with inbox.launch_lock(root):
        if not _en_main(project, sha, con_local=True):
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
        git(project, "update-ref", "-d", branch_ref, tip)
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
    if data.get("status") == "closed":
        if data.get("preview"):
            import preview_process
            preview_process.stop(data["preview"])
        return data
    _idle(root, entry)
    project, directory = entry["project"], entry["directory"]
    sha = _commit(project, integrated_sha)
    reanudado = data["status"] == "verified"
    if not _en_main(project, sha, con_local=not reanudado) or (reanudado and not _en_main(project, data.get("verified", sha))):
        raise ValueError(f"--integrado {sha[:12]} no está en {'origin/main' if reanudado else 'main'}: usa un SHA que contenga la entrega; el recibo sigue verified")
    tip = _commit(project, data["commit"])
    esperados = pr_mergeada._esperados_cierre(project, data, tip)
    aviso = _traer_main_con_aviso(project) if synchronize else None
    tip_en_main = _en_main(project, tip)
    if "preview" not in data and not tip_en_main:
        raise ValueError("falta registrar preview o --sin-preview; no se retira la entrega")
    exists = Path(directory).exists()
    md = metadata(directory) if exists else None
    cabeza = None
    if reanudado and exists and md is None and not (Path(directory) / ".git").exists():
        if directory != _location(project, entry["id"])[0]:
            raise ValueError("metadata no coincide")
        subprocess.run(["git", "-C", project, "worktree", "unlock", directory], capture_output=True)
        shutil.rmtree(directory)
        git(project, "worktree", "prune")
    elif exists:
        if md != {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory")}:
            raise ValueError("metadata no coincide")
        if not reanudado:
            cabeza = git(directory, "rev-parse", "HEAD")
            if cabeza not in esperados and not (tip_en_main and _en_main(project, cabeza)):
                raise ValueError("el worktree avanzó después de entregar")
            _clean(directory)
    elif not tip_en_main and data.get("verified") != sha:
        raise ValueError("el worktree desapareció antes del cierre; requiere revisión")
    _integrated(entry, sha, tip)
    import despliegue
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
        import preview_process
        preview_process.stop(data["preview"])
    cambios = {"verified": sha, **({"sin-sincronizar": aviso} if aviso else {})}
    if tip_en_main and (not exists or cabeza != tip or "preview" not in data or "pr" not in data):
        cambios["cerrado-por"] = f"integracion-en-main {sha}"
    data = _transicionar(root, request_id, "verified", _esperado=data, **cambios)
    if extra is not None and Path(extra).exists():
        git(project, "worktree", "remove", extra)
    _retirar_worktree(project, directory)
    if actual is not None:
        git(project, "update-ref", "-d", f"refs/heads/{entry['branch']}", actual)
    cierre = {"despliegue": despliegue.estado(project, sha)}
    if motivo := _borrar_rama_remota(project, entry["branch"]):
        cierre["rama-remota"] = motivo
    data = _transicionar(root, request_id, "closed", **cierre)
    texto = despliegue.aviso(data["despliegue"])
    if texto:
        print(texto, file=sys.stderr)
    return data


def _al_dia(project: str, number: int, head: str, candados_ok: str | None = None, *,
            ticket: str | None = None, sin_rojo: str | None = None) -> None:
    """El head debe contener origin/main y pasar gate y rojo-sin-fix antes del merge.

    Solo para el retoque del PO: su gate vive aquí (el camino registrado ya no corre suites).
    """
    git(project, "fetch", "origin", "main")
    _traer_revision(project, number, head)
    main = git(project, "rev-parse", "refs/remotes/origin/main")
    if not _ancestor(project, main, head):
        raise ValueError(f"PR #{number} no está al día con main: su head {head[:12]} no contiene origin/main. "
                         f"Reubícalo ({_contrato.HERRAMIENTA} reubicar, linea sincronizar o rebase del retoque), "
                         "vuelve a registrar el PR y repite")
    _candados_borrados(project, head, candados_ok)
    gate(project, head, ticket=ticket, pr=number, gate_base=main)
    _rojo_sin_fix(project, main, head, ticket=ticket, pr=number, sin_rojo=sin_rojo)


def _actualizar_skill_instalada(root: str, pm: str | None, ticket: str | None = None,
                               pr: int | None = None) -> str | None:
    """Trae la skill instalada al día tras el merge por el punto único (SKILL-SIGUE-MAIN).

    Delega en `skill_al_dia.sincronizar()` (fetch + `verificar()`): el mismo
    fast-forward limpio, avisos a sesiones y aviso al PO (una vez por sha) que
    usa el barrido. Best-effort: si no se puede sincronizar devuelve None y el
    merge queda intacto; el aviso ya lo mandó `verificar()`, sin duplicarlo.
    """
    import install
    import skill_al_dia
    if skill_al_dia.sincronizar(raiz_buzon=root) is not None:
        return None
    try:
        return git(str(install.skill_dir()), "rev-parse", "HEAD")
    except Exception:
        return None


_ESPERA_REINTENTO_S = 10  # reintento corto del merge (solo ante Base branch was modified)


def _fusion_temporal(project: str, main: str, head: str, motivo: str) -> tuple:
    """(tree, commit) de la fusión head↔main, sin tocar índice ni worktree."""
    tree = git(project, "merge-tree", "--write-tree", "--no-messages", main, head).splitlines()[0].strip()
    fusion = git(project, "-c", "user.name=gate", "-c", "user.email=gate@local", "commit-tree",
                 tree, "-p", main, "-p", head, "-m", f"fusion temporal: {motivo}")
    return tree, fusion


def _candados_globales_fusion(project: str, main: str, head: str, number: int | None = None,
                              etapas: dict | None = None) -> str | None:
    """CANDADO_GLOBAL sobre la fusión head↔main, o reúso del verde (MERGE-RAPIDO).
    Con fila verde del mismo merge-tree no corre tests; si no, corre la suite
    bajo `etapas["globales"]`. Sin discovery reescribible ni globales no hace nada.
    """
    forma = _forma_descubrimiento(gestion.gate(project))
    if forma is None:
        return None
    dirdesc = forma[2]
    # Sonda head+main (commits, no checkout): sin globales no se toca merge-tree.
    if not _stems_globales(project, [head, main], solo_tests_bajo=dirdesc):
        return None
    tree, fusion = _fusion_temporal(project, main, head, "candados globales")
    if number is not None:
        try:
            with open(os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES), encoding="utf-8") as f:
                filas = f.read().splitlines()
        except OSError:
            filas = ()
        for linea in filas:
            try:
                fila = json.loads(linea)
            except ValueError:
                continue
            if (fila.get("pr") == number and fila.get("tree") == tree
                    and fila.get("resultado") in ("ok", "ok-incremental", "cache")):
                print(f"[globales] reuso del verde {tree[:12]}: la fusión ya pasó el gate; sin suite")
                if etapas is not None:
                    etapas.setdefault("globales", 0.0)
                return tree
    # Exactos sobre la fusión: la sonda puede traer un módulo que la fusión ya no trae.
    modulos = sorted(_stems_globales(project, tree, solo_tests_bajo=dirdesc))
    if not modulos:
        return None
    with _etapa(etapas, "globales"):
        argv, dirdesc = _comando_incremental(gestion.gate(project), modulos)
        anterior = os.environ.get(_contrato.CLAVE_RUTA)
        extra = {_contrato.CLAVE_RUTA: dirdesc + (os.pathsep + anterior if anterior else "")}
        codigo, salida, politica = _tres(_correr_en_temporal(
            project, fusion, shlex.join(argv), extra_env=extra,
            despues=lambda t: _resumen_junit(project, t)))
        if salida:
            sys.stdout.write(salida)
        resumen = politica[0] if politica else None
        if codigo == 0 and not _suite_vacia(project, resumen): return
        culpables = ", ".join((resumen or {}).get("nombres") or modulos)
        raise ValueError(
            f"candado global roto por la fusión con origin/main: {culpables}. "
            "Las ramas pasaron su gate por separado pero la fusión rompe este candado; "
            "no se mergeó")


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


def _gate_regate(project: str, number: int, head: str, main: str, g: str,
                 causa: str, detalle: str, ticket: str | None = None,
                 espera: float = 0.0) -> str:
    """Gate incremental del regate con solape (MERGE-AUTO punto 3).
    Una sola lista desde el merge-base, sobre la fusión que se ejecuta; sin
    selección reescribible cae a la suite completa. `espera` es lo esperado.
    """
    base = git(project, "merge-base", main, head)
    tree, fusion = _fusion_temporal(project, main, head, "regate")
    comando = gestion.gate(project)
    forma = _forma_descubrimiento(comando)
    if forma is None:
        return gate(project, fusion, ticket=ticket, pr=number, gate_base=main, espera=espera)
    modulos, motivo = _modulos_afectados(project, base, fusion, forma[2])
    if modulos is None or not modulos:
        return gate(project, fusion, ticket=ticket, pr=number, gate_base=main, espera=espera)
    modulos = sorted(modulos)
    argv, dirdesc = _comando_incremental(comando, modulos)
    anterior = os.environ.get(_contrato.CLAVE_RUTA)
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    carga, resultado, salida, politica, fallos = _carga_1m(), "rojo", "", None, []
    t0 = time.monotonic()
    try:
        codigo, salida, politica = _tres(_correr_en_temporal(
            project, fusion, shlex.join(argv), despues=lambda t: _resumen_junit(project, t),
            extra_env={_contrato.CLAVE_RUTA: dirdesc + (os.pathsep + anterior if anterior else "")}))
        if salida: sys.stdout.write(salida)
        resumen = politica[0] if politica else None; fallos = (resumen or {}).get("nombres") or []
        if codigo or _suite_vacia(project, resumen):
            raise ValueError(f"regate incremental rechazado ({causa}: {detalle}): "
                             f"{', '.join(fallos or modulos)}; no se mergeó")
        resultado = "ok"
    finally:
        total = time.monotonic() - t0
        fila = {"inicio": inicio, "proyecto": os.path.basename(os.path.abspath(project)),
                "ticket": ticket, "pr": number, "sha": head, "tree": tree,
                "etapa": "regate", "modo": "incremental", "modulos": modulos,
                "gate_base": main, "base": g, "causa": causa, "detalle": detalle,
                "resultado": resultado, "fallos": fallos or [],
                "espera_s": round(espera, 2), "duracion_s": max(1, round(total)), "salida_por_hilo": True,
                "carga_1m": carga}
        _registrar_gate(project, fila)
    return head


def _ejecutar_merge(project: str, number: int, revisado: str, main: str,
                    candados_ok: str | None = None, *, ticket: str | None = None,
                    post_merge: dict | None = None,
                    etapas: dict | None = None) -> tuple:
    """Fusion ya decidida: borrados, globales, merge y post (sin total).

    GATE-COLA: la corre el PM (camino al dia o sin regate) o el worker tras el
    regate verde; el total lo escribe el llamador. Devuelve (sha, reuso).
    GATE-DOS-NIVELES: el post ya no gatea main (sin post-merge); solo trae la skill instalada al día.
    """
    _candados_borrados(project, revisado, candados_ok)
    # FRONTERA-UNICA: respaldo del chequeo de registrar-pr, sobre el mismo head.
    _exigir_frontera(project, main, revisado, candados_ok)
    reuso = _candados_globales_fusion(project, main, revisado, number, etapas)
    with _etapa(etapas, "merge"):
        try:
            pr_watch._gh(project, "pr", "merge", str(number), "--merge", "--match-head-commit", revisado)
        except ValueError as exc:
            if "base branch was modified" not in str(exc).lower():
                raise
            time.sleep(_ESPERA_REINTENTO_S)
            pr_watch._gh(project, "pr", "merge", str(number), "--merge", "--match-head-commit", revisado)
    estado = json.loads(pr_watch._gh(project, "pr", "view", str(number), "--json", "state,mergeCommit"))
    if post_merge is not None:
        with _etapa(etapas, "post"):
            git(project, "fetch", "origin", "main")
            _actualizar_skill_instalada(post_merge["root"], post_merge.get("pm"),
                                       ticket=ticket, pr=number)
    sha = (estado.get("mergeCommit") or {}).get("oid")
    if estado.get("state") != "MERGED" or not sha:
        raise ValueError(f"PR #{number} no quedó mergeado: {estado}")
    git(project, "fetch", "origin", "main")  # el merge commit nace en el remoto: el cierre lo busca aquí
    return sha, reuso


def _merge_pr(project: str, number: int, head, candados_ok: str | None = None, *,
              ticket: str | None = None, post_merge: dict | None = None,
              harness_matrix_gate: bool = False, merge_auto: bool = False,
              etapas: dict | None = None, _pedido: dict | None = None) -> str:
    """Mergea solo el head dado (función: se evalúa si falta el merge) y cierra el total.
    Corre la completa una vez sobre el head revisado (reuso por árbol); en rojo no mergea.
    MERGE-SIN-REGATE: sin solape mergea sin regate; con solape el regate corre
    en la cola visible (GATE-COLA) o en línea con `_pedido`; si no, re-registra.
    Cada merge lanza el gate de main. Sin fila total en el camino encolado
    (el worker escribe su total al completar)."""
    estado = pr_mergeada._vista_pr(project, number)
    if estado.get("state") != "MERGED":
        revisado = head()  # head cambiado: sin fila (mecanismo 24: lo dice el error)
        if post_merge is not None:
            _exigir_aprobacion(project, post_merge["root"], number, revisado)
        inicio = datetime.now().astimezone().isoformat(timespec="seconds")
        carga = _carga_1m()
        resultado, motivo, regate, clasificado = "error", "error", "requerido", False
        solape_auto, reuso, totalizar = False, None, True
        a_gatear = revisado  # sin G: la completa corre sobre la fusión, no el head
        try:
            with _etapa(etapas, "fetch"):
                git(project, "fetch", "origin", "main")
            with _etapa(etapas, "revision"):
                _traer_revision(project, number, revisado)
            main = git(project, "rev-parse", "refs/remotes/origin/main")
            if harness_matrix_gate:
                _exigir_capacidades_harness(project, main, revisado)
            if not _ancestor(project, main, revisado):
                with _etapa(etapas, "solape"):
                    limpia, _, _ = _previa_fusion(project, main, revisado)
                    if not limpia:
                        resultado, motivo, clasificado = "error", "conflicto", True
                        raise ValueError(f"el PR #{number} atrasa origin/main con conflictos de texto: "
                                         "no se tocó main ni la rama. Si el pedido no está en línea, reubícalo "
                                         f"con `{_contrato.HERRAMIENTA} reubicar`; si está en línea, ponla al día con "
                                         f"`{_contrato.HERRAMIENTA} linea sincronizar`; después vuelve a registrar el PR "
                                         "y repite; no se mergeó")
                    pasa, g, detalle = _via_sin_regate(project, number, revisado, main)
                if not pasa:
                    if g in ("solapamiento", "compartidos"):
                        # Un solo camino con solape: `merge_auto` ya no decide
                        # (solo preview). En el worker (con `_pedido`, que ya
                        # trae el turno de la cola) el incremental corre aqui;
                        # en el PM se encola y el worker completa el merge.
                        base_g = _gate_base_de(project, number, revisado) or main
                        if _pedido is not None:
                            with _etapa(etapas, "regate"):
                                _gate_regate(project, number, revisado, main,
                                             base_g, g, detalle, ticket=ticket,
                                             espera=_pedido.get("espera_s", 0.0))
                            solape_auto = True
                        else:
                            raise gate_cola._RegatePendiente(base_g, g, detalle, main, revisado)
                    else:
                        # MERGE-FUSION: sin G y fusión limpia, no rebota al PM:
                        # la completa corre sobre la fusión, en línea.
                        _, a_gatear = _fusion_temporal(project, main, revisado, "mergear")
                if solape_auto:
                    resultado, motivo = "ok", g
                else:
                    resultado, motivo, regate = "ok", "sin-solapamiento", "omitido"
            else:
                resultado, motivo = "ok", "al-dia"
            # SUITE-AL-MERGEAR: completa una vez por arbol; en rojo no mergea.
            gate(project, a_gatear, ticket=ticket, pr=number, gate_base=main, etapa="mergear")
            sha, reuso = _ejecutar_merge(project, number, revisado, main, candados_ok,
                                         ticket=ticket, post_merge=post_merge,
                                         etapas=etapas)
        except gate_cola._RegatePendiente:
            totalizar = False
            raise
        except Exception as exc:
            if not clasificado:
                resultado, motivo, regate = (*_clasificar_total(exc), "requerido")
            raise
        finally:
            if totalizar:
                _registrar_total(project, ticket, number, inicio, carga, etapas or {},
                                 resultado=resultado, motivo=motivo, regate=regate,
                                 globales_reuso=reuso)
    if estado.get("state") == "MERGED":
        # Ya estaba mergeado al entrar: el oid sale de la vista inicial.
        sha = (estado.get("mergeCommit") or {}).get("oid")
        if not sha:
            raise ValueError(f"PR #{number} no quedó mergeado: {estado}")
    # Si no, `sha` es el que devolvió `_ejecutar_merge` (verificado fresco adentro).
    git(project, "fetch", "origin", "main")  # el merge commit nace en el remoto: el cierre lo busca aquí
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


def _cerrar_merge_linea(root: str, name: str, entradas: list, result: dict,
                        pedidos: list, pr: int, sha: str,
                        candados_ok: str | None = None) -> dict:
    """Cierre de la linea tras el merge + aviso al PM (la llama el PM o el worker)."""
    import ruteo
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
               f"{aviso}El tablero deriva el estado de los recibos."), pm=pm)
    return result


def _mergear_linea(root: str, name: str, pedidos: list, pr: int, db_path: str,
                    candados_ok: str | None = None, *, head: str | None = None,
                    merge_auto: bool = False, _pedido: dict | None = None) -> dict:
    """El PR de una línea: merge del head que el PM registró (ya gateado), cierre de la línea y aviso al PM.

    Punto 4: sin suites ni cola en el camino al dia; con solape el regate se
    encola (GATE-COLA) y el worker completa aqui mismo. El head registrado
    debe seguir al día."""
    entradas = [(_entry(root, i), json.loads(receipt(root, i).read_text())) for i in pedidos]
    if any("preview" not in data for _, data in entradas) and not merge_auto:
        raise ValueError(f"registra el preview de la línea (registrar-preview --linea {name}) antes del merge")
    for _, data in entradas:
        _exigir_rojo_registrado(data, pr)
    entry, data = entradas[0]
    if _pedido is None:  # M-742: ya firmado; el motivo viaja en el pedido
        for i in pedidos:
            _registrar_candados_ok(root, i, candados_ok)
    head_fn = (lambda: head) if head is not None else (
        lambda: _preview_pr(entry, data, pr, None, require_open=True)["pr_head"])
    try:
        sha = _merge_pr(entry["project"], pr, head_fn, candados_ok, ticket=entry.get("ticket"),
                        harness_matrix_gate=any(data.get("harness_matrix_gate") for _, data in entradas),
                        post_merge={"root": root, "pm": entry["pm"]},
                        merge_auto=merge_auto, etapas={} if merge_auto else None,
                        _pedido=_pedido)
    except gate_cola._RegatePendiente as pendiente:
        return gate_cola._encolar_regate(entry, pendiente, root=root, db_path=db_path, candados_ok=candados_ok,
                                         merge_auto=merge_auto, head=head, pr=pr, linea=name)
    # `close_line` deriva el head de los recibos; aquí solo el head firmado.
    try:
        result = close_line(root, name, sha, db_path, synchronize=True, pr_head=head)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre de la línea quedó pendiente: {exc}. "
                         f"Cuando se resuelva: {_contrato.HERRAMIENTA} cerrar {root} --linea {name} --integrado {sha} "
                         "--sincronizar") from exc
    return _cerrar_merge_linea(root, name, entradas, result, pedidos, pr, sha, candados_ok)


def _cerrar_merge_pedido(root: str, request_id: str, entry: dict, data: dict,
                         number: int, sha: str, db_path: str,
                         candados_ok: str | None = None) -> dict:
    """Cierre del pedido tras el merge + aviso al PM (lo llama el PM o el worker)."""
    import ruteo
    try:
        result = close(root, request_id, sha, db_path, synchronize=True)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre quedó pendiente: {exc}. "
                         f"Cuando se resuelva: {close_command(root, request_id, sha)}") from exc
    if data.get("status") == "closed":  # reintento de algo ya cerrado: el PM ya fue avisado
        return result
    despliegue = (result.get("despliegue") or {}).get("estado", "desconocido")
    aviso = f"Aviso: {result['sin-sincronizar']}. " if result.get("sin-sincronizar") else ""
    pm = entry.get("pm") or (roles.po() if aviso else None)
    ruteo.enviar(root, "resultado", "mergear", texto=(
               f"[encargo] {entry['id'].split('--')[0]} integrado: PR #{number} mergeado en main {sha[:12]} "
               f"(pedido {request_id}); preview apagado, worktree y rama retirados, despliegue {despliegue}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               f"{aviso}El tablero deriva el estado de los recibos."), pm=pm)
    return result


# MERGE-RECHAZO-FILA: el `error:` de `mergear` deja una fila en el escritor del gate.
_RECHAZOS_MERGE = (("sin-gate", "sin-gate"), ("candados", "candados"),
                   ("preview", "preview"), ("solape", "solapamiento|conflicto|compartidos|solape"),
                   ("head-atrasado", "head|ahead|reubica"), ("cola", "cola"), ("tope", "tope"))


def _rechazo_merge(exc: BaseException, entry, data, pr, head, root) -> None:
    """Fila `mergear`/`rechazo`; resuelve el proyecto sin `entry` (línea y sin pedido)."""
    detalle = str(exc); motivo = next((c for c, p in _RECHAZOS_MERGE if re.search(p, detalle, re.I)), "error")
    proyecto = (entry or {}).get("project") or (data or {}).get("project")
    if not proyecto:  # recibo del pedido de la PR: el mismo dato que usa `_mergear_linea`
        proyecto = next((p for i in _pedidos_de_pr(root, pr) if (p := json.loads(receipt(root, i).read_text()).get("project"))), None)
    if not proyecto: import proyectos; proyecto = next((r for r, d in proyectos.leer().items() if d.get("gestion") and os.path.realpath(d["gestion"]) == os.path.realpath(os.path.dirname(os.path.abspath(root)))), None)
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

    La completa corre en `_merge_pr` sobre el head revisado; con solape el regate
    se encola (GATE-COLA) y el worker completa aqui mismo; si ya está mergeado, retoma el cierre."""
    os.makedirs(os.path.join(root, LANZAR_DIR), exist_ok=True)
    with open(os.path.join(root, LANZAR_DIR, ".merge.lock"), "a+") as _candado_merge:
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
            try:
                sha = ya_mergeada if ya_mergeada is not None else _merge_pr(entry["project"], number, head_fn, candados_ok, ticket=entry.get("ticket"),
                                harness_matrix_gate=data.get("harness_matrix_gate", False),
                                post_merge={"root": root, "pm": entry["pm"]},
                                merge_auto=merge_auto, etapas={} if merge_auto else None,
                                _pedido=_pedido)
            except gate_cola._RegatePendiente as pendiente:
                return gate_cola._encolar_regate(entry, pendiente, root=root, db_path=db_path,
                                                 candados_ok=candados_ok, merge_auto=merge_auto,
                                                 head=head, pr=number, request_id=request_id)
        except (ValueError, OSError, KeyError) as exc:
            _rechazo_merge(exc, locals().get("entry"), locals().get("data"), pr, head, root)
            raise
        return _cerrar_merge_pedido(root, request_id, entry, data, number, sha,
                                    db_path, candados_ok)


# PO-TECNICO (dueño 2026-11-24): sin retoque propio; `mergear` rechaza el PR sin pedido
# con un mensaje que manda a crear el pedido con un PM. `retoque()` queda sin llamadores
# en el flujo (solo sus tests directos, fuera de Files).
TOPE_RETOQUE = 150


def retoque(root: str, pr: int, candados_ok: str | None = None, *,
            sin_rojo: str | None = None) -> dict:
    """Retoque del PO: tope, gate aquí (_al_dia, sin registrar-pr) y merge del mismo head;
    `--sin-rojo "<motivo>"` perdona el rojo-sin-fix y el motivo queda en la salida.
    """
    import inbox
    import despliegue
    firma = _sesion_firma(root) if (candados_ok or "").strip() or (sin_rojo or "").strip() else None
    proyectos = {e["project"] for e in inbox.launch_records(root) if e.get("project")}
    if len(proyectos) != 1:
        raise ValueError(f"retoque: el buzón no apunta a un único proyecto ({len(proyectos)})")
    project = _binding(root, proyectos.pop())
    datos = json.loads(pr_watch._gh(project, "pr", "view", str(pr), "--json", "state,baseRefName,headRefOid,additions"))
    if datos.get("state") == "MERGED":
        raise ValueError(f"PR #{pr} ya está mergeado y no tiene entrega pendiente: nada que cerrar")
    if datos.get("state") != "OPEN" or datos.get("baseRefName") != "main":
        raise ValueError(f"PR #{pr} sin pedido: solo se integra abierto y contra main ({datos.get('state')}, "
                         f"{datos.get('baseRefName')})")
    if datos.get("additions", 0) > TOPE_RETOQUE:
        raise ValueError(f"PR #{pr} agrega {datos['additions']} líneas: un retoque llega hasta {TOPE_RETOQUE}. "
                         "Encárgalo a un PM como pedido")
    head = datos["headRefOid"]
    _exigir_aprobacion(project, root, pr, head)
    _al_dia(project, pr, head, candados_ok, sin_rojo=sin_rojo)
    sha = _merge_pr(project, pr, lambda: head, candados_ok,
                    post_merge={"root": root, "pm": None})
    try:
        sync_main(project, sha)
    except ValueError as exc:
        raise ValueError(f"retoque mergeado ({sha[:12]}) pero main local no se sincronizó: {exc}") from exc
    return {"pr": pr, "retoque": True, "head": head, "integrado": sha,
            "candados_ok": (candados_ok or "").strip() or None,
            "sin_rojo": (sin_rojo or "").strip() or None,
            "firma": ({"buzon": firma[0], "harness": firma[1], "sesion": firma[2]}
                      if firma is not None else None),
            "despliegue": despliegue.estado(project, sha)}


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
    os.remove(actual)
    return data


def descartar(root: str, request_id: str, motivo: str, db_path: str, detener: bool = False) -> dict:
    """Retira pedido no integrado: apaga preview, retira worktree y rama forzados, marca
    descartado (idempotente). Sin recibo delega en `entrega.abort`; sin lanzamiento pasa a
    `.discarded` con su motivo.
    """
    import inbox
    from datetime import datetime
    from .entrega import _sin_vivos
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
        if not receipt(root, request_id).exists():
            # Sin recibo: LINEA-REVERT y abort fuera del candado (abort toma launch_lock propio).
            _revertir_integra(root, entry, "cerrado sin merge")
            delegar = True
        else:
            delegar = False
    if detener:
        _detener(root, entry)
    if delegar:
        from . import entrega as _entrega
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
    if data["status"] == "delivered" and _ancestor(project, tip, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError("el commit entregado ya está integrado en main: usa cerrar")
    _idle(root, entry)
    _revertir_integra(root, entry, "cerrado sin merge")
    directory = entry["directory"]
    if Path(directory).exists():
        if metadata(directory) != {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory")}:
            raise ValueError("metadata no coincide")
    extra = _preview_extra(entry, data)
    if data.get("preview"):
        import preview_process
        preview_process.stop(data["preview"])
    _retirar_worktree(project, directory, forzado=True)
    if extra is not None:
        _retirar_worktree(project, extra, forzado=True)
    branch_ref = f"refs/heads/{entry['branch']}"
    present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref],
                             capture_output=True, text=True)
    if present.returncode == 0:
        git(project, "update-ref", "-d", branch_ref, tip)
    return _sin_vivos(root, entry, _transicionar(root, request_id, "descartado", _esperado=data,
                      motivo=motivo.strip(),
                      fecha=datetime.now().astimezone().isoformat(timespec="seconds")))

def descartar_linea(root: str, name: str, motivo: str, db_path: str) -> dict:
    """Descarta una línea y devuelve a reported las entregas que se reintegrarán."""
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    deliveries = _line_requests(root, name)
    for entry in deliveries:
        if entry.get("linea_integrada"):
            _idle(root, _entry(root, entry["id"]))
    return discard_line(root, name, motivo)
