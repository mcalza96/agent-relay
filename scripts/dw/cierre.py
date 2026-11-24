#!/usr/bin/env python3
"""Cierre, merge, retoque, rebase y descarte de pedidos."""
from __future__ import annotations

from pathlib import Path
from datetime import datetime
import contextlib
import fcntl
import gate_cola
import gestion
import glob
import io
import json
import os
import pr_watch
import shlex
import subprocess
import sys
import time
from .gate import _candados_borrados, _carga_1m, _clasificar_total, _comando_incremental, _correr_en_temporal, _fallos_unittest, _forma_descubrimiento, _gate_base_de, _modulos_afectados, _previa_fusion, _registrar_gate, _registrar_total, _rojo_sin_fix, _stems_globales, _suite_vacia, _traer_revision, _via_sin_regate, GATES, gate
from .aprobaciones import exigir as _exigir_aprobacion
from .aprobaciones import _registrar_candados_ok, _sesion_firma
from .lineas import _borrar_rama_remota, _line_requests, _line_path, _revertir_integra, close_line, discard_line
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
    """Lleva la entrega al main actual; solo pedidos sin línea (los de línea, `integrar`)."""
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

    Sin suites (el gate corrió en registrar-pr). --integrado acepta cualquier
    SHA de main que contenga la entrega; validaciones baratas van primero.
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
        motivo = _borrar_rama_remota(project, entry["branch"])
        if motivo:
            data["rama-remota"] = motivo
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
    """El head debe contener origin/main y pasar gate y rojo-sin-fix antes del merge.

    Solo para el retoque del PO: su gate vive aquí (el camino registrado ya no corre suites).
    """
    git(project, "fetch", "origin", "main")
    _traer_revision(project, number, head)
    main = git(project, "rev-parse", "refs/remotes/origin/main")
    if not _ancestor(project, main, head):
        raise ValueError(f"PR #{number} no está al día con main: su head {head[:12]} no contiene origin/main. "
                         "Reubícalo (dev_worktree.py reubicar, linea sincronizar o rebase del retoque), "
                         "vuelve a registrar el PR y repite")
    _candados_borrados(project, head, candados_ok)
    gate(project, head, ticket=ticket, pr=number, gate_base=main)
    _rojo_sin_fix(project, main, head, ticket=ticket, pr=number, sin_rojo=sin_rojo)


def _lanzar_main_post_merge(project: str, sha: str, ticket: str | None,
                            pr: int | None, root: str, pm: str | None) -> dict:
    """Encola el gate de main tras el merge, sin bloquear (GATE-COLA punto 4)."""
    return gate_cola.encolar(project, sha=sha, tipo="post-merge", ticket=ticket, pr=pr,
                             clase="mejora", quien=pm, etapa="main-post-merge", gate_base=sha, root=root)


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
    tree = git(project, "merge-tree", "--write-tree", "--no-messages",
               main, head).splitlines()[0].strip()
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
    Solo módulos afectados por main desde G y por el PR, sobre la fusión
    temporal; sin selección reescribible cae a la suite completa. `espera`
    es lo esperado en la cola y queda en la fila.
    """
    comando = gestion.gate(project)
    forma = _forma_descubrimiento(comando)
    if forma is None:
        return gate(project, head, ticket=ticket, pr=number, gate_base=main, espera=espera)
    base = git(project, "merge-base", main, head)
    modulos = set()
    for desde, hasta in ((g, main), (base, head)):
        elegidos, _ = _modulos_afectados(project, desde, hasta, forma[2])
        if elegidos is None:
            return gate(project, head, ticket=ticket, pr=number, gate_base=main, espera=espera)
        modulos.update(elegidos)
    if not modulos:
        return gate(project, head, ticket=ticket, pr=number, gate_base=main, espera=espera)
    modulos = sorted(modulos)
    tree = git(project, "merge-tree", "--write-tree", "--no-messages",
               main, head).splitlines()[0].strip()
    fusion = git(project, "-c", "user.name=gate", "-c", "user.email=gate@local",
                 "commit-tree", tree, "-p", main, "-p", head,
                 "-m", "fusion temporal: regate")
    argv, dirdesc = _comando_incremental(comando, modulos)
    anterior = os.environ.get("PYTHONPATH")
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    carga, resultado, salida = _carga_1m(), "rojo", ""
    t0 = time.monotonic()
    try:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            codigo = _correr_en_temporal(
                project, fusion, shlex.join(argv),
                extra_env={"PYTHONPATH": dirdesc + (os.pathsep + anterior if anterior else "")})
        salida = buf.getvalue()
        if salida:
            sys.stdout.write(salida)
        if codigo or _suite_vacia(codigo, salida):
            fallos = _fallos_unittest(salida)
            raise ValueError(f"regate incremental rechazado ({causa}: {detalle}): "
                             f"{', '.join(fallos or modulos)}; no se mergeó")
        resultado = "ok"
    finally:
        total = time.monotonic() - t0
        fila = {"inicio": inicio, "proyecto": os.path.basename(os.path.abspath(project)),
                "ticket": ticket, "pr": number, "sha": head, "tree": tree,
                "etapa": "regate", "modo": "incremental", "modulos": modulos,
                "gate_base": main, "base": g, "causa": causa, "detalle": detalle,
                "resultado": resultado, "fallos": _fallos_unittest(salida) if resultado == "rojo" else [],
                "espera_s": round(espera, 2), "duracion_s": round(max(total - espera, 0.0)),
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
    """
    _candados_borrados(project, revisado, candados_ok)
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
            nuevo = git(project, "rev-parse", "refs/remotes/origin/main")
            _lanzar_main_post_merge(project, nuevo, ticket, number,
                                    post_merge["root"], post_merge.get("pm"))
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
    Sin suites; verifica head y borrados, mergea con --match-head-commit.
    MERGE-SIN-REGATE: sin solape mergea sin regate; con solape el regate corre
    en la cola visible (GATE-COLA) o en línea con `_pedido`; si no, re-registra.
    Cada merge lanza el gate de main. Sin fila total en el camino encolado
    (el worker escribe su total al completar)."""
    estado = json.loads(pr_watch._gh(project, "pr", "view", str(number), "--json", "state,mergeCommit"))
    if estado.get("state") != "MERGED":
        revisado = head()  # head cambiado: sin fila (mecanismo 24: lo dice el error)
        if post_merge is not None:
            _exigir_aprobacion(project, post_merge["root"], number, revisado)
        inicio = datetime.now().astimezone().isoformat(timespec="seconds")
        carga = _carga_1m()
        resultado, motivo, regate, clasificado = "error", "error", "requerido", False
        solape_auto = False
        reuso = None
        totalizar = True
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
                                         "con `dev_worktree.py reubicar`; si está en línea, ponla al día con "
                                         "`dev_worktree.py linea sincronizar`; después vuelve a registrar el PR "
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
                        resultado, motivo, clasificado = "error", g, True
                        raise ValueError(f"re-registra: main avanzó; el head registrado {revisado[:12]} del PR "
                                         f"#{number} ya no contiene origin/main ({g}: {detalle}). Pon la línea "
                                         "al día o reubica el pedido, vuelve a registrar el PR y repite; "
                                         "no se mergeó")
                if solape_auto:
                    resultado, motivo = "ok", g
                else:
                    resultado, motivo, regate = "ok", "sin-solapamiento", "omitido"
            else:
                resultado, motivo = "ok", "al-dia"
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


def _cerrar_merge_linea(root: str, name: str, entradas: list, result: dict,
                        pedidos: list, pr: int, sha: str,
                        candados_ok: str | None = None) -> dict:
    """Cierre de la linea tras el merge + aviso al PM (la llama el PM o el worker)."""
    import inbox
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
    try:
        result = close_line(root, name, sha, db_path, synchronize=True)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre de la línea quedó pendiente: {exc}. "
                         f"Cuando se resuelva: dev_worktree.py cerrar {root} --linea {name} --integrado {sha} "
                         "--sincronizar") from exc
    return _cerrar_merge_linea(root, name, entradas, result, pedidos, pr, sha, candados_ok)


def _cerrar_merge_pedido(root: str, request_id: str, entry: dict, data: dict,
                         number: int, sha: str, db_path: str,
                         candados_ok: str | None = None) -> dict:
    """Cierre del pedido tras el merge + aviso al PM (lo llama el PM o el worker)."""
    import inbox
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


def mergear(root: str, request_id: str | None, pr: int | None, db_path: str,
            candados_ok: str | None = None, *, sin_rojo: str | None = None,
            head: str | None = None, merge_auto: bool = False,
            _pedido: dict | None = None) -> dict:
    """Merge del head revisado + cierre + aviso al PM (--match-head-commit, bajo `.lanzar/.merge.lock`).

    Sin suites en el camino al dia; con solape el regate se encola (GATE-COLA)
    y el worker completa aqui mismo; si ya está mergeado, retoma el cierre."""
    os.makedirs(os.path.join(root, ".lanzar"), exist_ok=True)
    with open(os.path.join(root, ".lanzar", ".merge.lock"), "a+") as _candado_merge:
        fcntl.flock(_candado_merge, fcntl.LOCK_EX)
        if request_id is None:
            if pr is None:
                raise ValueError("indica --pedido o --pr")
            found = _pedidos_de_pr(root, pr)
            if not found:
                return retoque(root, pr, candados_ok, sin_rojo=sin_rojo)
            lineas = {_entry(root, i).get("linea") for i in found}
            if len(lineas) == 1 and None not in lineas:
                return _mergear_linea(root, lineas.pop(), found, pr, db_path, candados_ok, head=head, merge_auto=merge_auto, _pedido=_pedido)
            request_id = _pedido_de_pr(root, pr)
        if (sin_rojo or "").strip():
            raise ValueError("--sin-rojo solo vale en el retoque del PO (mergear --pr sin pedido registrado); "
                             "en el camino registrado el gate ya corrió en registrar-pr")
        entry = _entry(root, request_id)
        data = json.loads(receipt(root, request_id).read_text())
        if "pr" not in data:
            raise ValueError("el PM debe registrar-pr antes del merge")
        if "preview" not in data and not merge_auto:
            raise ValueError("registra el preview (dev_worktree.py preview) o --sin-preview antes del merge")
        number = data["pr"]
        _exigir_rojo_registrado(data, number)
        _registrar_candados_ok(root, request_id, candados_ok)
        head_fn = (lambda: head) if head is not None else (
            lambda: _preview_pr(entry, data, pr, None, require_open=True)["pr_head"])
        try:
            sha = _merge_pr(entry["project"], number, head_fn, candados_ok, ticket=entry.get("ticket"),
                            harness_matrix_gate=data.get("harness_matrix_gate", False),
                            post_merge={"root": root, "pm": entry["pm"]},
                            merge_auto=merge_auto, etapas={} if merge_auto else None,
                            _pedido=_pedido)
        except gate_cola._RegatePendiente as pendiente:
            return gate_cola._encolar_regate(entry, pendiente, root=root, db_path=db_path,
                                             candados_ok=candados_ok, merge_auto=merge_auto,
                                             head=head, pr=number, request_id=request_id)
        return _cerrar_merge_pedido(root, request_id, entry, data, number, sha,
                                    db_path, candados_ok)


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
    """DESCARTAR-PENDIENTE: retira de la cola un pedido nunca lanzado.

    Sin registro de lanzamiento no hay worktree ni sesión que retirar: basta
    con sacar el pedido de la cola. Se renombra a `<id>.json.discarded`
    (paralelo a `.blocked`); `_load_queue` solo mira `*.json`, así que la cola
    ya no lo lanza. Solo bajo `launch_lock`. Idempotente.
    """
    import inbox
    from datetime import datetime
    request_id = _id(request_id)
    base = os.path.join(root, ".lanzar", f"{request_id}.json")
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
    inbox.write_request(base + ".discarded", data)
    os.remove(actual)
    return data


def descartar(root: str, request_id: str, motivo: str, db_path: str) -> dict:
    """Retira un pedido que no se va a integrar: apaga su preview, retira el
    worktree y la rama local (forzado, porque no está integrada) y marca el
    recibo como descartado. Idempotente: sobre un recibo descartado no hace nada.

    Sin recibo (dev muerto/idle sin entregar) delega en `entrega.abort`: valida
    `_idle` y que no haya recibo, retira worktree y rama, y deja el recibo
    descartado. Con recibo, igual que siempre. Sin registro de lanzamiento
    (pending/blocked en cola) lo pasa a `.discarded` con su motivo.
    """
    import inbox
    from datetime import datetime
    if not motivo or not motivo.strip():
        raise ValueError("descartar exige --motivo no vacío")
    with inbox.launch_lock(root):
        try:
            entry = _entry(root, request_id)
        except ValueError as exc:
            if str(exc) != "pedido sin lanzamiento único registrado":
                raise
            return _descartar_pendiente(root, request_id, motivo)
        if not receipt(root, request_id).exists():
            # Sin recibo no hay entrega que retirar: LINEA-REVERT primero
            # (igual que con recibo) y delegación en abort fuera del candado
            # (abort toma su propio launch_lock).
            _revertir_integra(root, entry, "cerrado sin merge")
            delegar = True
        else:
            delegar = False
    if delegar:
        from . import entrega as _entrega
        _entrega.abort(root, request_id, motivo, db_path)
        with inbox.launch_lock(root):
            entry = _entry(root, request_id)
            path = receipt(root, request_id)
            if path.exists():
                data = json.loads(path.read_text())
                if data.get("status") == "descartado":
                    return data
                raise ValueError(f"el pedido {request_id} entregó durante el retiro: "
                                 "repite descartar o cierra la entrega")
            data = {key: entry[key] for key in ("id", "project", "branch", "base",
                                                "gestion", "directory", "session")}
            if entry.get("linea"):
                data["linea"] = entry["linea"]
            data.update(status="descartado", motivo=motivo.strip(),
                        fecha=datetime.now().astimezone().isoformat(timespec="seconds"))
            inbox.write_request(str(path), data)
            return data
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
