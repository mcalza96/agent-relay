#!/usr/bin/env python3
"""Cierre, merge, retoque, rebase y descarte de pedidos."""
from __future__ import annotations

from pathlib import Path
from datetime import datetime
import glob
import json
import os
import subprocess
import sys
import time
from .gate import _CANDADO_GLOBAL_RE, _candados_borrados, _carga_1m, _clasificar_total, _correr_en_temporal, _fallos_unittest, _forma_descubrimiento, _previa_fusion, _registrar_total, _rojo_sin_fix, _suite_vacia, _traer_revision, _via_sin_regate, gate
from .aprobaciones import exigir as _exigir_aprobacion
from .lineas import _line_requests, _line_path, _revertir_integra, close_line, discard_line
from .nucleo import SOLO_LECTURA, _ancestor, _binding, _clean, _commit, _entry, _gitdir, _id, _idle, _integrated, _manual, _retirar_worktree, _traer_main, close_command, git, lane, metadata, receipt, sync_main
from .registro import _pedido_de_pr, _pedidos_de_pr, _preview_pr


def _exigir_capacidades_harness(project: str, base: str, head: str) -> None:
    import harness
    try:
        base_source = git(project, "show", f"{base}:scripts/harness.py")
        head_source = git(project, "show", f"{head}:scripts/harness.py")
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
        out = {}
        rutas = git(project, "ls-tree", "-r", "--name-only", ref, "adapters").splitlines()
        for ruta in rutas:
            if ruta.endswith("/harness.py"):
                out[ruta.split("/")[1]] = git(project, "show", f"{ref}:{ruta}")
        return out
    harness.exigir_capacidades_nuevas(base_source, head_source,
                                      fuentes(head), fuentes(base))



def close_sin_merge(root: str, request_id: str, reporte: str, db_path: str) -> dict:
    """Cierra un pedido de solo lectura: retira worktree y rama ancla sin merge. La fila la mueve status.py."""
    import inbox
    entry = _entry(root, request_id)
    path = receipt(root, request_id)
    keys = ("id", "project", "branch", "base", "gestion", "directory", "session")
    data = json.loads(path.read_text()) if path.exists() else {key: entry.get(key) for key in keys}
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
    with inbox.launch_lock(root):
        _idle(root, entry, db_path)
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
        data.update(status="closed", sin_merge=True, reporte=str(report))
        inbox.write_request(str(path), data)
        return data



def _rebasing(directory: str) -> bool:
    return any((Path(directory) / git(directory, "rev-parse", "--git-path", name)).exists()
               for name in ("rebase-merge", "rebase-apply"))



def rebase(root: str, request_id: str, db_path: str, mode: str | None = None) -> dict:
    """Lleva la entrega al main actual dentro de su worktree; el PM resuelve los conflictos allí.

    Solo pedidos sin línea: los de línea se integran (`integrar`) y la línea se pone al día
    con `linea sincronizar`; rebasar un pedido de línea dejaría su entrega fuera de la línea.
    """
    import inbox
    with inbox.launch_lock(root):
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
                f"el PM lo integra con `dev_worktree.py integrar {root} --pedido {request_id}` y pone "
                f"la línea al día con `dev_worktree.py linea sincronizar {root} --linea {entry['linea']}`")
        _idle(root, entry, db_path)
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
            pending = data["reubicando"] = {"desde": data["commit"], "sobre": onto}
            inbox.write_request(str(path), data)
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
            del data["reubicando"]
            inbox.write_request(str(path), data)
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
        del data["reubicando"]
        data.update(commit=head, reubicada=data.get("reubicada", []) + [pending])
        if "preview_current" in data:
            data["preview_current"] = False
        inbox.write_request(str(path), data)
        return data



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
    """Retiro post-merge sin recibo de lanzador (DREAM-R1, sesiones manuales D-12).

    Mismo criterio que `close` (SHA de main que contiene la entrega, rama
    contenida en ese SHA, worktree limpio) y mismo estado final (worktree y
    rama retirados). M-154: sin suites, porque el código ya está en main.
    Sin sesión que observar ni preview que apagar: no hay recibo donde
    registrarlos, así que no se exige ninguno de los dos. No escribe recibo.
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
    if synchronize:
        _traer_main(project)
    if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "la entrega (el tip actual o un ancestro posterior a su integración) "
                         "y repite el cierre")
    with inbox.launch_lock(root):
        if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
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
                "status": "closed", "manual": True, "verified": sha}



def close(root: str, request_id: str, integrated_sha: str, db_path: str, synchronize: bool = False) -> dict:
    """Cierra una entrega integrada: verifica, apaga el preview y retira worktree y rama.

    M-154: sin suites (el gate único corrió en registrar-pr; el código ya está
    en main). Todas las validaciones baratas (SHA, estado) van antes de
    cualquier trabajo (sincronizar, retirar). --integrado acepta cualquier SHA
    de main que contenga la entrega, no solo el tip exacto.
    """
    import inbox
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
    _idle(root, entry, db_path)
    project = entry["project"]
    sha = _commit(project, integrated_sha)
    tip = _commit(project, data["commit"])
    if synchronize:
        _traer_main(project)  # M-277: fetch antes de decidir; origin/main es la única prueba

    def _en_main(commit: str) -> bool:
        """M-277: solo origin/main prueba integración; el main local nunca autoriza
        relajar el cierre ni borrar la rama remota (sus commits pueden no estar en origin)."""
        try:
            return _ancestor(project, commit, git(project, "rev-parse", "refs/remotes/origin/main"))
        except ValueError:
            return False

    tip_en_main = _en_main(tip)
    if "preview" not in data and not tip_en_main:
        raise ValueError("falta registrar preview o --sin-preview; no se retira la entrega")
    directory = entry["directory"]
    exists = Path(directory).exists()
    cabeza = None
    if exists:
        if metadata(directory) != {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory")}:
            raise ValueError("metadata no coincide")
        cabeza = git(directory, "rev-parse", "HEAD")
        if cabeza != tip and not (tip_en_main and _en_main(cabeza)):
            raise ValueError("el worktree avanzó después de entregar")
        _clean(directory)
    elif not tip_en_main and data.get("verified") != sha:
        raise ValueError("el worktree desapareció antes del cierre; requiere revisión")
    relajado = bool(tip_en_main and (not exists or cabeza != tip or "preview" not in data
                                     or "pr" not in data))
    _integrated(entry, sha, tip)
    import despliegue
    # Estado barato antes de cualquier trabajo (M-154): lo que no se puede
    # desplegar igual se cierra, pero queda visible en el recibo.
    estado_despliegue = despliegue.estado(project, sha)
    if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "la entrega (el tip actual o un ancestro posterior al merge) y repite el cierre")
    with inbox.launch_lock(root):
        _idle(root, entry, db_path)
        if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
            raise ValueError("main cambió y --integrado ya no está en main; repite con el SHA actual")
        branch_ref = f"refs/heads/{entry['branch']}"
        present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref], capture_output=True, text=True)
        actual = present.stdout.strip() if present.returncode == 0 else None
        if actual is not None and actual != tip and not (tip_en_main and _en_main(actual)):
            raise ValueError("la rama avanzó durante el cierre")
        if Path(directory).exists():
            cabeza_cierre = git(directory, "rev-parse", "HEAD")
            if cabeza_cierre != tip and not (tip_en_main and _en_main(cabeza_cierre)):
                raise ValueError("el worktree avanzó durante el cierre")
            _clean(directory)
        preview = data.get("preview")
        extra = _preview_extra(entry, data)
        if extra is not None:
            _integrated(entry, sha, preview["sha"])
            _clean(extra)
        if preview:
            import preview_process
            preview_process.stop(preview)
        data.update(verified=sha, status="verified")
        if relajado:
            data["cerrado-por"] = f"integracion-en-main {sha}"
        inbox.write_request(str(path), data)
        if extra is not None and Path(extra).exists():
            git(project, "worktree", "remove", extra)
        _retirar_worktree(project, directory)
        if actual is not None:
            git(project, "update-ref", "-d", branch_ref, actual)
        if subprocess.run(["git", "-C", project, "rev-parse", "--verify",
                           f"refs/remotes/origin/{entry['branch']}"],
                          capture_output=True).returncode == 0:
            remota_sha = git(project, "rev-parse", f"refs/remotes/origin/{entry['branch']}")
            if _en_main(remota_sha):
                try:
                    git(project, "push", "origin", "--delete", entry["branch"])
                except ValueError as exc:
                    if "does not exist" not in str(exc) and "not found" not in str(exc).lower():
                        raise
                subprocess.run(["git", "-C", project, "fetch", "origin", "--prune", "--quiet"],
                               capture_output=True)
            else:
                data["rama-remota"] = "rama remota con commits fuera de origin/main: no se borra"
        # El cierre libera recursos igual; lo que no puede pasar es que un
        # «integrado sin desplegar» (p. ej. cupo del hosting) quede invisible.
        data.update(status="closed", despliegue=estado_despliegue)
        inbox.write_request(str(path), data)
        texto = despliegue.aviso(data["despliegue"])
        if texto:
            print(texto, file=sys.stderr)
        return data



def _al_dia(project: str, number: int, head: str, candados_ok: str | None = None, *,
            ticket: str | None = None, sin_rojo: str | None = None) -> None:
    """El head debe contener origin/main y pasar el gate y el rojo-sin-fix antes del merge.

    Solo la usa el retoque del PO: no tiene registrar-pr, así que su gate vive
    aquí (punto 4: el camino registrado —pedido o línea— ya no corre suites en
    mergear; el gate único está en registrar-pr).
    """
    git(project, "fetch", "origin", "main")
    _traer_revision(project, number, head)
    main = git(project, "rev-parse", "refs/remotes/origin/main")
    if not _ancestor(project, main, head):
        raise ValueError(f"PR #{number} no está al día con main: su head {head[:12]} no contiene origin/main. "
                         "Reubícalo (dev_worktree.py reubicar, linea sincronizar o rebase del retoque), "
                         "vuelve a registrar el PR y repite")
    _candados_borrados(project, main, head, candados_ok)
    gate(project, head, ticket=ticket, pr=number, gate_base=main)
    _rojo_sin_fix(project, main, head, ticket=ticket, pr=number, sin_rojo=sin_rojo)



def _ruta_log_post_merge(project: str) -> str:
    """Log del hijo post-merge (POST-MERGE-FILA punto 2): junto a gates.jsonl.

    Vive en `<gestion>/.sesiones/`, el mismo sitio que el registro de gates,
    así que el PO lo encuentra al revisar la fila `main-post-merge` del SHA.
    """
    import gestion
    return os.path.join(gestion.raiz_gestion(project), ".sesiones", "post-merge.log")


def _lanzar_main_post_merge(project: str, sha: str, ticket: str | None,
                            pr: int | None, root: str, pm: str | None) -> None:
    """Dispara `gate_main_post_merge` en segundo plano, sin bloquear el merge.

    Hijo detached (`start_new_session`): sigue vivo aunque el mergear termine.
    Llama directo a `gate_main_post_merge` (la fila `cache` la escribe el gate
    al cortar por caché, R2) y su stdout/stderr —incluido el error si revienta—
    se capturan en `<gestion>/.sesiones/post-merge.log`, no en DEVNULL.
    """
    # __file__ aquí es scripts/dw/cierre.py: el hijo necesita scripts/ para
    # `import dev_worktree` (antes era dirname simple porque vivía en scripts/).
    scripts = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    codigo = ("import sys; sys.path.insert(0, %r); import dev_worktree as _dw; "
              "_dw.gate_main_post_merge(%r, %r, ticket=%r, pr=%r, root=%r, pm=%r)"
              % (scripts, project, sha, ticket, pr, root, pm))
    log = _ruta_log_post_merge(project)
    with open(log, "a", encoding="utf-8") as salida:
        subprocess.Popen([sys.executable, "-c", codigo], stdin=subprocess.DEVNULL,
                         stdout=salida, stderr=subprocess.STDOUT,
                         start_new_session=True)



def _actualizar_skill_instalada(root: str, pm: str | None, ticket: str | None = None,
                               pr: int | None = None) -> str | None:
    """Trae la skill instalada a origin/main tras el merge (SKILL-AL-DIA).

    La skill instalada es un clon de este repo; si nadie la actualiza queda
    desfasada de main y bloquea todo lanzar (PO M-91: estaba 59 commits atrás).
    Tras mergear se le hace `git pull --ff-only`, de modo que su head queda en
    origin/main. Best-effort junto a `_lanzar_main_post_merge`: si el pull falla
    (no es clon, diverge) avisa con [bloqueo] al PO y al PM y no rompe el merge
    (el merge ya quedó hecho). Devuelve el head de la skill tras el pull, o
    None si avisó con [bloqueo].
    """
    import inbox
    import install
    skill = str(install.skill_dir())
    pr_txt = f"del PR #{pr}" if pr is not None else "sin PR"
    try:
        git(skill, "pull", "--ff-only")
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        texto = (f"[bloqueo] skill instalada desfasada tras el merge {pr_txt} "
                 f"({ticket or 'sin ticket'}): `git pull --ff-only` en {skill} "
                 f"falló ({detalle}). El merge quedó intacto; actualízala a mano "
                 f"con `git -C {skill} pull --ff-only`.")
        for buzon in dict.fromkeys(["PO", *([pm] if pm else [])]):
            try:
                inbox.send(root, buzon, "mergear", texto)
            except Exception:
                pass
        return None
    try:
        return git(skill, "rev-parse", "HEAD")
    except Exception:
        return None



_ESPERA_REINTENTO_S = 10  # reintento corto del merge (solo ante Base branch was modified)


def _modulos_globales(project: str) -> tuple:
    """(stems de los módulos CANDADO_GLOBAL, raíz de descubrimiento) o ([], None).

    Los mismos módulos que el gate incluye siempre (marca `CANDADO_GLOBAL =
    True`, gate.py:432), tanto en la vía completa como en la incremental. Se
    leen del checkout; sin gate de discovery reescribible no hay forma de
    correrlos por nombre: ([], None).
    """
    import gestion
    forma = _forma_descubrimiento(gestion.gate(project))
    if forma is None:
        return [], None
    dirdesc = forma[2]
    raiz = Path(project, dirdesc)
    if not raiz.is_dir():
        return [], dirdesc
    modulos = sorted(
        p.stem for p in raiz.glob("test*.py")
        if p.is_file() and _CANDADO_GLOBAL_RE.search(
            p.read_text(encoding="utf-8", errors="replace")))
    return modulos, dirdesc


def _candados_globales_fusion(project: str, main: str, head: str) -> None:
    """Corre los CANDADO_GLOBAL sobre la fusión de `head` con `main` antes de mergear.

    Cada rama puede estar verde por separado y su fusión romper un candado
    global (choque semántico). mergear no corre suites (punto 4), pero este
    chokepoint corre SOLO los módulos marcados CANDADO_GLOBAL — los mismos que
    el gate incluye en la vía completa y en la incremental — sobre un worktree
    temporal de la fusión head↔main. Lo llama `_merge_pr` antes de bifurcar,
    así cubre el camino al-día y también el sin-regate. Rojo, tope o suite
    vacía => ValueError con el módulo que falló; no se mergeó. Sin módulos
    globales (o gate no reescribible) no hace nada.
    """
    modulos, dirdesc = _modulos_globales(project)
    if not modulos:
        return
    import contextlib
    import io
    tree = git(project, "merge-tree", "--write-tree", "--no-messages",
               main, head).splitlines()[0].strip()
    fusion = git(project, "-c", "user.name=gate", "-c", "user.email=gate@local",
                 "commit-tree", tree, "-p", main, "-p", head,
                 "-m", "fusion temporal: candados globales")
    comando = "python3 -m unittest " + " ".join(modulos)
    anterior = os.environ.get("PYTHONPATH")
    extra = {"PYTHONPATH": dirdesc + (os.pathsep + anterior if anterior else "")}
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        codigo = _correr_en_temporal(project, fusion, comando, extra_env=extra)
    salida = buf.getvalue()
    if salida:
        sys.stdout.write(salida)
    if codigo == 0 and not _suite_vacia(codigo, salida):
        return
    fallos = _fallos_unittest(salida)
    culpables = ", ".join(fallos) if fallos else ", ".join(modulos)
    raise ValueError(
        f"candado global roto por la fusión con origin/main: {culpables}. "
        "Las ramas pasaron su gate por separado pero la fusión rompe este candado; "
        "no se mergeó")



def _merge_pr(project: str, number: int, head, candados_ok: str | None = None, *,
              ticket: str | None = None, post_merge: dict | None = None,
              harness_matrix_gate: bool = False) -> str:
    """Mergea (con merge commit) solo el head dado y devuelve el SHA en main; si ya está mergeado,
    no vuelve a mergear. `head` es una función: solo se evalúa si falta el merge.

    Punto 4 (merge sin ceremonia): mergear no corre ninguna suite (ni gate, ni
    rojo-sin-fix, ni árbol fusionado). Verifica: que el head siga siendo
    el registrado y revisado (lo afirma `head`, que rechaza si cambió), que
    siga al día (origin/main ancestro del head; si no, re-registra en segundos,
    sin suites) y que no se borren tests sin --candados-ok. Luego mergea con
    --match-head-commit. Si `gh merge` falla con `Base branch was modified`,
    espera _ESPERA_REINTENTO_S y reintenta una vez con el mismo head (solo ante
    ese error transitorio).
    MERGE-SIN-REGATE (dueño 2026-11-20, opción B): si el head no contiene
    origin/main pero su gate ok sigue válido (G registrado en la fila del
    gate, `git merge-tree` limpio, M ∩ P = ∅ y nadie toca COMPARTIDOS), se
    mergea igual con --match-head-commit, sin actualizar ni regatear; si no,
    lo de hoy (punto 7). La fila mergear-total registra `regate` con su
    motivo, y cada merge lanza el gate de main en segundo plano (punto 2).

    M-132: el total envuelve TODO mergear desde el inicio en un solo
    try/finally (única llamada a `_registrar_total`, con resultado ok|error +
    motivo cuando no completa). El head cambiado se rechaza antes de verificar,
    sin dejar fila: no gastó nada."""
    import pr_watch
    estado = json.loads(pr_watch._gh(project, "pr", "view", str(number), "--json", "state,mergeCommit"))
    if estado.get("state") != "MERGED":
        revisado = head()  # head cambiado: sin fila (mecanismo 24: lo dice el error)
        if post_merge is not None:
            _exigir_aprobacion(project, post_merge["root"], number, revisado)
        inicio = datetime.now().astimezone().isoformat(timespec="seconds")
        carga = _carga_1m()
        etapas: dict = {}
        resultado, motivo, regate, clasificado = "error", "error", "requerido", False
        try:
            git(project, "fetch", "origin", "main")
            _traer_revision(project, number, revisado)
            main = git(project, "rev-parse", "refs/remotes/origin/main")
            _candados_globales_fusion(project, main, revisado)
            if harness_matrix_gate:
                _exigir_capacidades_harness(project, main, revisado)
            if not _ancestor(project, main, revisado):
                limpia, _, _ = _previa_fusion(project, main, revisado)
                if not limpia:
                    resultado, motivo, clasificado = "error", "conflicto", True
                    raise ValueError(f"el PR #{number} atrasa origin/main con conflictos de texto: "
                                     "no se tocó main ni la rama. Si el pedido no está en línea, reubícalo "
                                     "con `dev_worktree.py reubicar`; si está en línea, ponla al día con "
                                     "`dev_worktree.py linea sincronizar`; después vuelve a registrar el PR "
                                     "y repite; no se mergeó")
                pasa, g, detalle = _via_sin_regate(project, number, revisado, main)
                if not pasa:
                    resultado, motivo, clasificado = "error", g, True
                    raise ValueError(f"re-registra: main avanzó; el head registrado {revisado[:12]} del PR "
                                     f"#{number} ya no contiene origin/main ({g}: {detalle}). Pon la línea "
                                     "al día o reubica el pedido, vuelve a registrar el PR y repite; "
                                     "no se mergeó")
                _candados_borrados(project, g, revisado, candados_ok)
                try:
                    pr_watch._gh(project, "pr", "merge", str(number), "--merge", "--match-head-commit", revisado)
                except ValueError as exc:
                    if "base branch was modified" not in str(exc).lower():
                        raise
                    time.sleep(_ESPERA_REINTENTO_S)
                    pr_watch._gh(project, "pr", "merge", str(number), "--merge", "--match-head-commit", revisado)
                resultado, motivo, regate = "ok", "sin-solapamiento", "omitido"
            else:
                if harness_matrix_gate:
                    _exigir_capacidades_harness(project, main, revisado)
                _candados_borrados(project, main, revisado, candados_ok)
                try:
                    pr_watch._gh(project, "pr", "merge", str(number), "--merge", "--match-head-commit", revisado)
                except ValueError as exc:
                    if "base branch was modified" not in str(exc).lower():
                        raise
                    time.sleep(_ESPERA_REINTENTO_S)
                    pr_watch._gh(project, "pr", "merge", str(number), "--merge", "--match-head-commit", revisado)
                resultado, motivo = "ok", "al-dia"
            estado = json.loads(pr_watch._gh(project, "pr", "view", str(number), "--json", "state,mergeCommit"))
            if post_merge is not None:
                git(project, "fetch", "origin", "main")
                nuevo = git(project, "rev-parse", "refs/remotes/origin/main")
                _lanzar_main_post_merge(project, nuevo, ticket, number,
                                        post_merge["root"], post_merge.get("pm"))
                _actualizar_skill_instalada(post_merge["root"], post_merge.get("pm"),
                                           ticket=ticket, pr=number)
        except Exception as exc:
            if not clasificado:
                resultado, motivo = _clasificar_total(exc)
            raise
        finally:
            _registrar_total(project, ticket, number, inicio, carga, etapas,
                             resultado=resultado, motivo=motivo, regate=regate)
    sha = (estado.get("mergeCommit") or {}).get("oid")
    if estado.get("state") != "MERGED" or not sha:
        raise ValueError(f"PR #{number} no quedó mergeado: {estado}")
    git(project, "fetch", "origin", "main")  # el merge commit nace en el remoto: el cierre lo busca aquí
    return sha



def _registrar_candados_ok(root: str, request_id: str, motivo: str | None) -> None:
    """Deja el motivo de --candados-ok en el recibo antes del merge (CANDADOS-GATE)."""
    import inbox
    motivo = (motivo or "").strip()
    if not motivo:
        return
    with inbox.launch_lock(root):
        path = receipt(root, request_id)
        data = json.loads(path.read_text())
        data["candados_ok"] = motivo
        inbox.write_request(str(path), data)



def _exigir_rojo_registrado(data: dict, number: int) -> None:
    """El PR debe traer el rojo de registrar-pr o la excepción declarada.

    Cierre de la salvedad --sin-rojo (ROJO-EN-REGISTRO): sin rojo verde sobre
    el head registrado (recibo `rojo`) y sin excepción (`sin_rojo` con motivo
    y OK del dueño, igual que --candados-ok), no se mergea: re-registra.
    """
    if (data.get("rojo") or {}).get("head") == data.get("pr_head"):
        return
    if (data.get("sin_rojo") or "").strip():
        return
    raise ValueError(
        f"el PR #{number} se registró sin rojo ni excepción --sin-rojo: vuelve a registrar-pr "
        "(o declara la excepción de refactor con OK del dueño); no se mergeó")



def _cerrar_fila_tablero(gestion: str | None, ticket: str | None) -> str | None:
    """Mueve la fila del ticket a closed tras el merge (TABLERO-EN-CODIGO).

    El tablero lo mueve el código: mergear ya no pide al PM que marque closed
    en prosa. Sin ticket o sin epic-*/STATUS.md no hay fila que mover
    (fixtures). Si la fila ya está en closed no hace nada; si falta, está
    duplicada o fuera del flujo, levanta para que el PM la corrija a mano (el
    merge ya quedó hecho).
    """
    import cierre_auto
    import status
    if not gestion or not ticket:
        return None
    if not glob.glob(os.path.join(gestion, "epic-*", "STATUS.md")):
        return None
    filas = cierre_auto._filas(gestion, ticket)
    if not filas:
        raise ValueError(f"{ticket}: sin fila en los epic-*/STATUS.md")
    if len(filas) > 1:
        raise ValueError(f"{ticket}: fila duplicada en {', '.join(r for r, _, _ in filas)}")
    actual = status.estado_de(filas[0][2][3])
    if actual is None:
        raise ValueError(f"{ticket}: la fila dice «{filas[0][2][3].strip()}», fuera del flujo")
    if actual == "closed":
        return None
    return status.marcar(gestion, ticket, "closed")


def _mergear_linea(root: str, name: str, pedidos: list, pr: int, db_path: str,
                    candados_ok: str | None = None) -> dict:
    """El PR de una línea: merge del head que el PM registró (ya gateado), cierre de la línea y aviso al PM.

    Punto 4: sin suites ni cola; el head registrado debe seguir al día."""
    import inbox
    entradas = [(_entry(root, i), json.loads(receipt(root, i).read_text())) for i in pedidos]
    if any("preview" not in data for _, data in entradas):
        raise ValueError(f"registra el preview de la línea (registrar-preview --linea {name}) antes del merge")
    for _, data in entradas:
        _exigir_rojo_registrado(data, pr)
    entry, data = entradas[0]
    for i in pedidos:
        _registrar_candados_ok(root, i, candados_ok)
    sha = _merge_pr(entry["project"], pr, lambda: _preview_pr(entry, data, pr, None, require_open=True)["pr_head"],
                    candados_ok, ticket=entry.get("ticket"),
                    harness_matrix_gate=any(data.get("harness_matrix_gate") for _, data in entradas),
                    post_merge={"root": root, "pm": entry["pm"]})
    try:
        result = close_line(root, name, sha, db_path, synchronize=True)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre de la línea quedó pendiente: {exc}. "
                         f"Cuando se resuelva: dev_worktree.py cerrar {root} --linea {name} --integrado {sha} "
                         "--sincronizar") from exc
    for entry, _data in entradas:
        try:
            _cerrar_fila_tablero(entry.get("gestion"), entry.get("ticket"))
        except ValueError as exc:
            remedio = (f"merge hecho ({sha[:12]}) pero la fila de {entry.get('ticket')} quedó"
                       f" pendiente: {exc}. Ciérrala con: python3 scripts/status.py marcar"
                       f" {entry.get('gestion')} {entry.get('ticket')} closed")
            inbox.send(root, entry["pm"], "mergear",
                       f"[encargo] línea {name} integrada: PR #{pr} mergeado en main {sha[:12]}; "
                       f"cerrados {', '.join(i.split('--')[0] for i in result['cerrados'])}. {remedio}")
            raise ValueError(remedio) from exc
    inbox.send(root, entry["pm"], "mergear",
               f"[encargo] línea {name} integrada: PR #{pr} mergeado en main {sha[:12]}; cerrados "
               f"{', '.join(i.split('--')[0] for i in result['cerrados'])}"
               f"{'; sin integrar: ' + ', '.join(result['sin_integrar']) if result['sin_integrar'] else ''}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               "Filas en closed.")
    return result



def mergear(root: str, request_id: str | None, pr: int | None, db_path: str,
            candados_ok: str | None = None, *, sin_rojo: str | None = None) -> dict:
    """Merge del head revisado + cierre + aviso al PM, en un comando (dueño, 2026-11-13).

    Reemplaza gh pr merge, fetch, cerrar y el aviso «mergeado» a mano. Solo mergea el head que
    el PM registró (--match-head-commit). Punto 4: sin suites; si el PR quedó atrás,
    rechaza con «re-registra: main avanzó». Si el PR ya está mergeado (un cierre anterior
    falló), no vuelve a mergear: retoma el cierre. Un cierre fallido deja el merge hecho y lo dice.
    """
    import inbox
    import pr_watch
    if request_id is None:
        if pr is None:
            raise ValueError("indica --pedido o --pr")
        found = _pedidos_de_pr(root, pr)
        if not found:
            return retoque(root, pr, candados_ok, sin_rojo=sin_rojo)
        lineas = {_entry(root, i).get("linea") for i in found}
        if len(lineas) == 1 and None not in lineas:
            return _mergear_linea(root, lineas.pop(), found, pr, db_path, candados_ok)
        request_id = _pedido_de_pr(root, pr)
    if (sin_rojo or "").strip():
        raise ValueError("--sin-rojo solo vale en el retoque del PO (mergear --pr sin pedido registrado); "
                         "en el camino registrado el gate ya corrió en registrar-pr")
    entry = _entry(root, request_id)
    data = json.loads(receipt(root, request_id).read_text())
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del merge")
    if "preview" not in data:
        raise ValueError("registra el preview (dev_worktree.py preview) o --sin-preview antes del merge")
    number = data["pr"]
    _exigir_rojo_registrado(data, number)
    _registrar_candados_ok(root, request_id, candados_ok)
    sha = _merge_pr(entry["project"], number, lambda: _preview_pr(entry, data, pr, None, require_open=True)["pr_head"],
                    candados_ok, ticket=entry.get("ticket"),
                    harness_matrix_gate=data.get("harness_matrix_gate", False),
                    post_merge={"root": root, "pm": entry["pm"]})
    try:
        result = close(root, request_id, sha, db_path, synchronize=True)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre quedó pendiente: {exc}. "
                         f"Cuando se resuelva: {close_command(root, request_id, sha)}") from exc
    try:
        fila = _cerrar_fila_tablero(entry.get("gestion"), entry.get("ticket"))
    except ValueError as exc:
        remedio = (f"merge hecho ({sha[:12]}) pero la fila de {entry.get('ticket')} quedó"
                   f" pendiente: {exc}. Ciérrala con: python3 scripts/status.py marcar"
                   f" {entry.get('gestion')} {entry.get('ticket')} closed")
        inbox.send(root, entry["pm"], "mergear",
                   f"[encargo] {entry['id'].split('--')[0]} integrado: PR #{number} mergeado en main {sha[:12]} "
                   f"(pedido {request_id}); preview apagado, worktree y rama retirados. {remedio}")
        raise ValueError(remedio) from exc
    if data.get("status") == "closed":  # reintento de algo ya cerrado: el PM ya fue avisado
        return result
    despliegue = (result.get("despliegue") or {}).get("estado", "desconocido")
    inbox.send(root, entry["pm"], "mergear",
               f"[encargo] {entry['id'].split('--')[0]} integrado: PR #{number} mergeado en main {sha[:12]} "
               f"(pedido {request_id}); preview apagado, worktree y rama retirados, despliegue {despliegue}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               f"{fila + '.' if fila else 'Fila ya estaba en closed.'}")
    return result


# Dueño 2026-11-16 (P2, opción B): del 13 al 16/11 el PO hizo 13 de 28 PR con retoques propios y los
# mergeó con gh pr merge, sin gate. Se legaliza el carril con candado: un PR sin pedido entra por
# mergear si agrega hasta TOPE_RETOQUE líneas (las borradas no cuentan) y su head pasa el gate.
TOPE_RETOQUE = 150



def retoque(root: str, pr: int, candados_ok: str | None = None, *,
            sin_rojo: str | None = None) -> dict:
    """Retoque del PO: tope de líneas, gate sobre el head y merge de ese mismo head.

    Punto 4: el retoque no tiene registrar-pr, así que su gate vive aquí (_al_dia);
    el camino registrado (pedido o línea) ya no corre suites en mergear.
    `--sin-rojo "<motivo>"` perdona el rojo-sin-fix (base sin tests o gate que
    pasa en la base) y el motivo queda en la salida.
    """
    import inbox
    import pr_watch
    import despliegue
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
            "despliegue": despliegue.estado(project, sha)}



def descartar(root: str, request_id: str, motivo: str, db_path: str) -> dict:
    """Retira una entrega que no se va a integrar o que un relanzamiento superó: apaga su preview, retira el
    worktree y la rama local (forzado, porque no está integrada) y marca el
    recibo como descartado. Idempotente: sobre un recibo descartado no hace nada."""
    import inbox
    from datetime import datetime
    if not motivo or not motivo.strip():
        raise ValueError("descartar exige --motivo no vacío")
    with inbox.launch_lock(root):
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
        # Una entrega superada por un relanzamiento (inbox.py) no se cierra nunca: su worktree solo
        # sale por aquí, aunque el reintento haya llevado su commit a main.
        if data.get("status") not in ("delivered", "superseded"):
            raise ValueError("solo una entrega pendiente o superada se descarta")
        project = entry["project"]
        tip = _commit(project, data["commit"])
        if data["status"] == "delivered" and _ancestor(project, tip, git(project, "rev-parse", "refs/heads/main")):
            raise ValueError("el commit entregado ya está integrado en main: usa cerrar")
        _idle(root, entry, db_path)
        # LINEA-REVERT: si el pedido está integrado en su línea, se saca revirtiendo
        # antes de retirar nada; conflicto ⇒ aborta, línea intacta y [bloqueo] al PM.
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
        data.update(status="descartado", motivo=motivo.strip(),
                    fecha=datetime.now().astimezone().isoformat(timespec="seconds"))
        inbox.write_request(str(path), data)
        return data


def descartar_linea(root: str, name: str, motivo: str, db_path: str) -> dict:
    """Descarta una línea y devuelve a reported las entregas que se reintegrarán."""
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    deliveries = _line_requests(root, name)
    for entry in deliveries:
        if entry.get("linea_integrada"):
            _idle(root, _entry(root, entry["id"]), db_path)
    result = discard_line(root, name, motivo)
    import cierre_auto, gestion, status
    for delivery in deliveries:
        if not delivery.get("linea_integrada"):
            continue
        ticket = delivery.get("ticket") or cierre_auto.ticket_de_pedido(delivery["id"])
        if not ticket or not delivery.get("gestion"):
            continue
        filas = cierre_auto._filas(gestion.raiz_gestion(delivery["gestion"]), ticket)
        if len(filas) == 1 and status.estado_de(filas[0][2][3]) == "in progress":
            status.marcar(delivery["gestion"], ticket, "reported")
    return result
