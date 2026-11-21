#!/usr/bin/env python3
"""Un worktree por pedido; una entrega por commit; retiro solo tras gate del integrado."""
from __future__ import annotations

import argparse
from datetime import datetime
from contextlib import closing
import json
import os
from pathlib import Path
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import shlex

NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
MARKER = "scrum-dev.json"


SHA = re.compile(r"^[0-9a-f]{40}(\^\{commit\})?$")
_FIJAS = {("rev-parse", "--show-toplevel"), ("rev-parse", "--git-common-dir"),
          ("rev-parse", "--path-format=absolute", "--git-common-dir")}
_memo: dict = {}


def _fija(args: tuple) -> bool:
    """La respuesta no cambia mientras el repo exista: la raíz, el dir común o un sha completo."""
    if args in _FIJAS:
        return True
    if len(args) != 2:
        return False
    if args[0] == "rev-parse":
        return bool(SHA.match(args[1]))
    # `show <sha>:<ruta>`: el contenido de un archivo en un commit fijo no cambia.
    return args[0] == "show" and bool(SHA.match(args[1].partition(":")[0])) and ":" in args[1]


def git(repo: str, *args: str) -> str:
    # Un comando preguntaba lo mismo hasta 9 veces (QTEST-6 paso 8): las consultas fijas se
    # recuerdan por proceso. HEAD y las ramas cambian, así que nunca se recuerdan.
    clave = (repo, args) if _fija(args) else None
    if clave in _memo:
        return _memo[clave]
    result = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if result.returncode:
        raise ValueError(f"git {' '.join(args)}: {result.stderr.strip()}")
    if clave:
        _memo[clave] = result.stdout.strip()
    return result.stdout.strip()


def _id(value: str) -> str:
    if not NAME.fullmatch(value):
        raise ValueError("id de pedido inválido")
    return value


def _gitdir(path: str) -> Path | None:
    dot = Path(path) / ".git"
    if not dot.is_file():
        return None
    text = dot.read_text().strip()
    if not text.startswith("gitdir: "):
        return None
    return (Path(path) / text[8:]).resolve()


def metadata(path: str) -> dict | None:
    """Solo worktrees creados por este ciclo; no consulta Git ni infiere la app del buzón."""
    gd = _gitdir(path)
    marker = gd / MARKER if gd else None
    if marker is None or not marker.is_file():
        return None
    data = json.loads(marker.read_text())
    if not isinstance(data, dict) or data.get("directory") != str(Path(path).resolve()):
        raise ValueError("metadata de worktree inconsistente")
    return data


def _location(project: str, request_id: str) -> tuple[str, str]:
    parent = Path(project).parent / ".scrum-worktrees" / Path(project).name
    return str(parent / _id(request_id)), f"dev/{request_id}"


TOPE_LINEA = 5  # dueño, 2026-11-10: el PR de la línea se abre al cerrarla o con 5 pedidos


def _line_path(root: str, name: str) -> Path:
    return Path(root) / ".lineas" / f"{_id(name)}.json"


def line(root: str, name: str) -> dict:
    """Rama de integración de un PM (pm/<línea>): sus devs parten de ella y sale en un solo PR."""
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe; ábrela con dev_worktree.py linea abrir")
    data = json.loads(path.read_text())
    if data.get("status") != "open":
        raise ValueError(f"la línea {name} está cerrada; ábrela de nuevo con linea abrir")
    return data


def _line_requests(root: str, name: str) -> list[dict]:
    found = []
    for path in sorted((Path(root) / ".lanzar").glob("*.delivery")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if data.get("linea") == name and data.get("status") not in ("closed", "superseded", "descartado"):
            found.append(data)
    return found


def _pr_de_linea(root: str, name: str) -> int | None:
    """PR que congela la línea: el registrado en algún pedido pendiente de ella (T-CONGELA).

    Barato: solo lee los recibos (.delivery), sin red. La línea se descongela
    sola con el merge o el cierre (el pedido sale de `_line_requests`).
    """
    prs = sorted(d["pr"] for d in _line_requests(root, name)
                 if isinstance(d.get("pr"), int) and not isinstance(d.get("pr"), bool))
    return prs[0] if prs else None


def _link_modules(project: str, directory: str) -> None:
    """Da al worktree un node_modules propio: clon copy-on-write del checkout principal.

    Un symlink fuera de la raíz no sirve: Turbopack no compila fuera del worktree y `next dev`
    responde 500 («Could not find the Next.js package»; medido 2026-11-13: symlink 500, clon 200).
    El clon APFS (`cp -c`) tarda ~3 s y no ocupa disco hasta que algo cambia. Si el sistema de
    archivos no clona, queda el symlink, que basta para tsc y tests. Un symlink previo al
    node_modules del proyecto se reemplaza por el clon.
    """
    modules, target = Path(project) / "node_modules", Path(directory) / "node_modules"
    if not modules.is_dir():
        return
    if target.is_symlink() and target.resolve() == modules.resolve():
        target.unlink()
    if target.exists() or target.is_symlink():
        return
    if subprocess.run(["git", "-C", directory, "check-ignore", "-q", "node_modules/"],
                      capture_output=True).returncode != 0:
        return
    if subprocess.run(["cp", "-cR", str(modules), str(target)], capture_output=True).returncode != 0:
        shutil.rmtree(target, ignore_errors=True)
        target.symlink_to(modules, target_is_directory=True)


def _ancestor(project: str, older: str, newer: str) -> bool:
    clave = (project, "ancestro", older, newer)
    if clave in _memo:
        return _memo[clave]
    result = subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor", older, newer], capture_output=True)
    if result.returncode > 1:
        raise ValueError("no se pudo comprobar la ascendencia")
    if SHA.match(older) and SHA.match(newer):  # entre dos commits fijos la respuesta no cambia
        _memo[clave] = result.returncode == 0
    return result.returncode == 0


def _on_line(ln: dict) -> str:
    directory = ln["directory"]
    if metadata(directory) != {key: ln[key] for key in ("id", "linea", "pm", "project", "branch", "base", "gestion", "directory")}:
        raise ValueError("metadata de la línea no coincide")
    if git(directory, "symbolic-ref", "HEAD") != f"refs/heads/{ln['branch']}":
        raise ValueError(f"el worktree de la línea no está en {ln['branch']}")
    if subprocess.run(["git", "-C", directory, "rev-parse", "-q", "--verify", "MERGE_HEAD"],
                      capture_output=True).returncode == 0:
        raise ValueError(f"merge en curso en {directory}: resuelve, haz git add y git commit, y repite")
    _clean(directory)
    return git(directory, "rev-parse", "HEAD")


def pm_line(root: str, pm: str, project: str) -> str:
    """Una línea por PM (dueño, 2026-11-12): sin --linea, el pedido va a la línea abierta del PM en
    ese proyecto, y si no tiene, se abre `pm/<pm sin PM->`. Por qué: cada entrega suelta pedía su
    propio localhost (8 encendidos de un solo PM, 73 de 92 entregas sueltas en 3 días); con la
    línea, el PM muestra todo en un solo preview, el de su worktree de línea."""
    project = os.path.realpath(project)
    mine = []
    for path in sorted((Path(root) / ".lineas").glob("*.json")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if data.get("status") == "open" and data.get("pm") == pm and os.path.realpath(data.get("project", "")) == project:
            mine.append(data["linea"])
    if len(mine) > 1:
        raise ValueError(f"{pm} tiene varias líneas abiertas ({', '.join(mine)}); indica --linea")
    if mine:
        return mine[0]
    return open_line(root, re.sub(r"^pm-", "", pm.lower()), pm, project)["linea"]


def _main_fresco(project: str) -> str:
    """SHA de origin/main recién traído: todo worktree nace de ahí, nunca de un main local atrasado."""
    git(project, "fetch", "origin", "main")
    return git(project, "rev-parse", "refs/remotes/origin/main^{commit}")


def open_line(root: str, name: str, pm: str, project: str) -> dict:
    import inbox
    project = _binding(root, project)
    # GATE-FUERA-CANDADO: la red (fetch de origin/main) corre fuera del candado;
    # retenerlo aquí frenaba lanzamientos y cierres.
    base = _main_fresco(project)
    with inbox.launch_lock(root):
        path = _line_path(root, name)
        if path.is_file() and json.loads(path.read_text()).get("status") == "open":
            current = json.loads(path.read_text())
            if current["pm"] != pm or current["project"] != project:
                raise ValueError(f"la línea {name} ya es de {current['pm']}")
            return current
        # 2026-11-18: el PO creyó que «solo puede adoptar sesiones» y le pidió al dueño abrir un PM.
        # Toda línea nueva pasa por aquí (también la que abre lanzar sin --linea): un PM sin sesión
        # registrada se frena con el comando que la crea, en el momento en que hace falta.
        import pm_sessions
        if pm not in pm_sessions.registry(root):
            raise ValueError(
                f"{pm} no tiene sesión registrada en {Path(root, pm_sessions.REGISTRY)}. Créala tú, "
                f"no se le pide al dueño: python3 adapters/opencode/wake.py --pm {root} {pm} --repo {project}")
        directory = str(Path(project).parent / ".scrum-worktrees" / Path(project).name / f"linea-{name}")
        branch = f"pm/{name}"
        if Path(directory).exists():
            raise ValueError(f"ya existe {directory}")
        if subprocess.run(["git", "-C", project, "rev-parse", "-q", "--verify", f"refs/heads/{branch}"],
                          capture_output=True).returncode == 0:
            raise ValueError(f"la rama {branch} ya existe; ciérrala con cerrar --linea o elige otro nombre")
        Path(directory).parent.mkdir(parents=True, exist_ok=True)
        git(project, "worktree", "add", "-b", branch, directory, base)
        git(project, "worktree", "lock", "--reason", "línea abierta pendiente de su PR", directory)
        data = {"id": f"linea-{name}", "linea": name, "pm": pm, "project": project, "branch": branch,
                "base": base, "gestion": str(Path(root).resolve().parent), "directory": directory}
        gd = _gitdir(directory)
        assert gd is not None
        (gd / MARKER).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
        _link_modules(project, directory)
        path.parent.mkdir(exist_ok=True)
        inbox.write_request(str(path), dict(data, status="open"))
        return dict(data, status="open")


def integrate(root: str, request_id: str, db_path: str) -> dict:
    """El PM integra una entrega verificada a su línea con merge --no-ff, en el worktree de la línea."""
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
            raise ValueError("solo una entrega pendiente se integra a la línea")
        if not entry.get("linea"):
            raise ValueError("el pedido no se lanzó en una línea; sigue el flujo de un PR por pedido")
        _idle(root, entry, db_path)
        ln = line(root, entry["linea"])
        congelado = _pr_de_linea(root, entry["linea"])
        if congelado is not None:
            raise ValueError(
                f"la línea {ln['linea']} está congelada por el PR #{congelado} registrado: "
                f"no se integra hasta el merge o la cancelación del PR (ver `dev_worktree.py "
                f"cerrar {root} --linea {ln['linea']} --integrado <SHA>` tras el merge)")
        tip = _commit(entry["project"], data["commit"])
        directory = ln["directory"]
        head = git(directory, "rev-parse", "HEAD")
        if not _ancestor(entry["project"], tip, head):
            head = _on_line(ln)
            busy = [d["id"] for d in _line_requests(root, ln["linea"]) if d.get("linea_integrada")]
            if len(busy) >= TOPE_LINEA:
                raise ValueError(f"la línea {ln['linea']} llegó al tope de {TOPE_LINEA} pedidos: abre su PR, "
                                 "mergéalo y ciérrala con cerrar --linea antes de integrar más")
            done = subprocess.run(["git", "-C", directory, "merge", "--no-ff", "-m",
                                   f"Integra {entry.get('ticket', request_id)} ({request_id}) en {ln['branch']}", tip],
                                  capture_output=True, text=True)
            if done.returncode:
                raise ValueError(f"conflicto al integrar en {ln['branch']}: resuélvelo en {directory}, "
                                 "haz git add y git commit, y repite integrar")
            head = git(directory, "rev-parse", "HEAD")
        else:
            # Retomar tras una pausa: la integra se revirtió pero el tip sigue siendo
            # ancestro, así que el merge sería un no-op y el contenido quedaría fuera.
            # Se restaura revirtiendo el revierte, por este mismo flujo (LINEA-REVERT).
            objetivo, accion = _aplicado_en_linea(directory, entry["id"])
            if objetivo is not None and accion == "restaurar":
                head = _on_line(ln)
                ticket = entry.get("ticket") or request_id
                try:
                    head = _revertir_commit(directory, objetivo,
                                            f"Reintegra {ticket} ({request_id}) en {ln['branch']}")
                except _ConflictoRevert as exc:
                    _bloqueo_revert(root, entry, ln, exc.archivos, f"reintegra de {request_id}")
                    raise ValueError(f"conflicto al reintegrar {request_id} en {ln['branch']} "
                                     f"({', '.join(exc.archivos) if exc.archivos else 'sin archivos listados'}): "
                                     "revert abortado, línea intacta, PM avisado con [bloqueo]") from exc
        data["linea_integrada"] = head
        inbox.write_request(str(path), data)
        return data


class _ConflictoRevert(ValueError):
    """El `git revert` en la línea chocó: lleva los archivos en conflicto. El que lo
    captura aborta primero, verifica la línea intacta, avisa al PM y relanza."""

    def __init__(self, archivos: list[str]):
        super().__init__("conflicto al revertir en la línea: "
                         + (", ".join(archivos) if archivos else "sin archivos listados"))
        self.archivos = archivos


def _aplicado_en_linea(line_dir: str, request_id: str) -> tuple[str | None, str]:
    """Estado del pedido en la historia de la línea, desde la cabeza hacia atrás.

    El primer commit propio manda: `Integra`/`Reintegra` ⇒ "sacar" (devuelve ese SHA
    para revertirlo); `Revierte integra` ⇒ "restaurar" (devuelve ese SHA para revertir
    el revierte al retomar); nada propio ⇒ (None, "fuera"). El `(pedido)` entre
    paréntesis desambigua (T-1 no es T-10).
    """
    for row in git(line_dir, "log", "--format=%H %s", "HEAD").splitlines():
        sha, _, subject = row.partition(" ")
        if f"({request_id})" not in subject:
            continue
        if subject.startswith("Revierte integra "):
            return sha, "restaurar"
        if subject.startswith("Integra ") or subject.startswith("Reintegra "):
            return sha, "sacar"
    return None, "fuera"


def _revertir_commit(line_dir: str, objetivo: str, subject: str) -> str:
    """`git revert` del commit con el mensaje dado; devuelve el SHA nuevo.

    Sin reset ni --force: el revert crea un commit nuevo (`--no-edit` + amend solo
    renombra ese commit recién creado). Conflicto ⇒ aborta, verifica la cabeza
    intacta y lanza `_ConflictoRevert`; nunca resuelve a mano.
    """
    head = git(line_dir, "rev-parse", "HEAD")
    partes = git(line_dir, "rev-list", "--parents", "-n", "1", objetivo).split()
    args = ["revert", "--no-edit", objetivo] if len(partes) == 2 else ["revert", "-m", "1", "--no-edit", objetivo]
    done = subprocess.run(["git", "-C", line_dir, *args], capture_output=True, text=True)
    if done.returncode:
        culpables = git(line_dir, "diff", "--name-only", "--diff-filter=U").splitlines()
        subprocess.run(["git", "-C", line_dir, "revert", "--abort"], capture_output=True)
        if git(line_dir, "rev-parse", "HEAD") != head:
            raise ValueError("el abort del revert dejó la línea en un estado distinto; requiere revisión")
        raise _ConflictoRevert(culpables)
    git(line_dir, "commit", "--amend", "-m", subject, "-m", f"Revierte {objetivo}.")
    return git(line_dir, "rev-parse", "HEAD")


def _bloqueo_revert(root: str, entry: dict, ln: dict, archivos: list[str], operacion: str) -> None:
    """Avisa al PM con [bloqueo] qué archivo frenó el revert en su línea."""
    import inbox
    culpables = ", ".join(archivos) if archivos else "sin archivos listados"
    inbox.send(root, entry["pm"], "dev_worktree",
               f"[bloqueo] {operacion} de {entry['id']} en {ln['branch']} en conflicto "
               f"({culpables}): revert abortado, línea intacta. Resuélvelo a mano en "
               f"{ln['directory']} y repite.")


def _revertir_integra(root: str, entry: dict, motivo: str) -> str | None:
    """Chokepoint LINEA-REVERT: saca al pedido de su línea revirtiendo su integra.

    Solo si el pedido tiene línea abierta y su `Integra` está aplicada: `git revert -m 1`
    en el worktree de la línea con mensaje `Revierte integra <ticket> (<pedido>): <motivo>`.
    Si ya estaba revertido (pausa anterior) no toca nada y devuelve ese revierte:
    idempotente. Sin línea, sin línea abierta o sin integra propia ⇒ None, sin tocar nada.
    También es el camino de pausar un pedido en línea (no hay otro); retomar es `integrate`.
    """
    if not entry.get("linea"):
        return None
    path = _line_path(root, entry["linea"])
    if not path.is_file() or json.loads(path.read_text()).get("status") != "open":
        return None
    ln = line(root, entry["linea"])
    directory = ln["directory"]
    _on_line(ln)
    objetivo, accion = _aplicado_en_linea(directory, entry["id"])
    if objetivo is None:
        return None
    if accion == "restaurar":
        return objetivo
    ticket = entry.get("ticket") or entry["id"]
    try:
        return _revertir_commit(directory, objetivo,
                                f"Revierte integra {ticket} ({entry['id']}): {motivo}")
    except _ConflictoRevert as exc:
        _bloqueo_revert(root, entry, ln, exc.archivos, f"revert de Integra {entry['id']}")
        raise ValueError(f"conflicto al revertir Integra {entry['id']} en {ln['branch']} "
                         f"({', '.join(exc.archivos) if exc.archivos else 'sin archivos listados'}): "
                         "revert abortado, línea intacta, PM avisado con [bloqueo]") from exc


def sync_line(root: str, name: str) -> dict:
    """Trae origin/main a la línea con merge: nunca reescribe los SHA ya integrados."""
    import inbox
    proyecto = line(root, name)["project"]
    # GATE-FUERA-CANDADO: la red (fetch) corre fuera del candado; dentro se
    # relee la línea por si cambió entre el fetch y el candado.
    git(proyecto, "fetch", "origin", "main")
    with inbox.launch_lock(root):
        ln = line(root, name)
        _on_line(ln)
        main = git(ln["project"], "rev-parse", "refs/remotes/origin/main")
        directory = ln["directory"]
        if not _ancestor(ln["project"], main, git(directory, "rev-parse", "HEAD")):
            done = subprocess.run(["git", "-C", directory, "merge", "--no-ff", "-m",
                                   f"Sincroniza {ln['branch']} con main {main[:12]}", main],
                                  capture_output=True, text=True)
            if done.returncode:
                raise ValueError(f"conflicto al sincronizar {ln['branch']} con main: resuélvelo en {directory}, "
                                 "haz git add y git commit, y repite linea sincronizar")
        return {"linea": name, "head": git(directory, "rev-parse", "HEAD"), "main": main}


def close_line(root: str, name: str, integrated_sha: str, db_path: str, synchronize: bool = False) -> dict:
    """Tras el merge del PR de la línea: cierra cada pedido integrado y retira la línea.

    M-154: sin suites (el gate único corrió en registrar-pr). Todas las
    validaciones baratas (SHA, estado) van antes de cualquier trabajo
    (sincronizar, retirar). --integrado acepta cualquier SHA de main que
    contenga el merge, no solo el tip exacto.
    """
    import inbox
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    ln = json.loads(path.read_text())
    if ln.get("status") == "closed":
        return ln
    project = ln["project"]
    sha = _commit(project, integrated_sha)
    head = git(project, "rev-parse", f"refs/heads/{ln['branch']}")
    if not _ancestor(project, head, sha):
        raise ValueError(f"{ln['branch']} no está contenida en {sha[:12]} por ascendencia: mergea su PR con "
                         "merge commit (no squash ni rebase) y repite")
    if synchronize:
        _traer_main(project)
    if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "el merge (el tip actual o un ancestro posterior al merge) y repite el cierre")
    pending = _line_requests(root, name)
    closed = [close(root, d["id"], sha, db_path)["id"] for d in pending if d.get("linea_integrada")]
    left = [d["id"] for d in pending if not d.get("linea_integrada")]
    with inbox.launch_lock(root):
        directory = ln["directory"]
        if Path(directory).exists():
            if _on_line(ln) != head:
                raise ValueError("la línea avanzó durante el cierre")
            git(project, "worktree", "unlock", directory)
            git(project, "worktree", "remove", directory)
        git(project, "update-ref", "-d", f"refs/heads/{ln['branch']}", head)
        ln.update(status="closed", closed=sha, cerrados=closed, sin_integrar=left)
        inbox.write_request(str(path), ln)
        return ln


def _binding(root: str, project: str) -> str:
    import gestion
    project = str(Path(project).resolve())
    top = git(project, "rev-parse", "--show-toplevel")
    # La primera entrada de `worktree list` es el checkout principal: no cambia aunque se
    # agreguen o retiren worktrees, así que se pregunta una vez por proceso.
    clave = (project, "principal")
    if clave not in _memo:
        _memo[clave] = next((line[9:] for line in git(project, "worktree", "list", "--porcelain").splitlines()
                             if line.startswith("worktree ")), "")
    first = _memo[clave]
    if str(Path(top).resolve()) != project or str(Path(first).resolve()) != project:
        raise ValueError("project debe ser el checkout principal de la aplicación")
    if Path(gestion.inbox_root(project)).resolve() != Path(root).resolve():
        raise ValueError("el buzón no corresponde al proyecto explícito")
    return project


def _blob(project: str, base: str, relative: str) -> str:
    """Contenido de una entrada en el commit base; falta equivale a no commiteada."""
    try:
        return git(project, "show", f"{base}:{relative}").strip()
    except ValueError:
        raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}") from None


def _validar_base_consumidor(project: str, main: str) -> None:
    """Consumidores (D-12): los stubs siguen pasando la validación sin cambios."""
    import install
    for relative, expected in install.entries(install.modo(project)).items():
        if _blob(project, main, relative) != expected.strip():
            raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")


def _validar_base_auto_hospedada(project: str, base: str, main: str) -> None:
    """En modo auto-hospedado (D-12) la base trae fuentes, no stubs.

    Los cuatro módulos fuente se comparan contra origin/main recién traído
    (D12-BASE), no contra la skill instalada: lo que debe rechazarse es una
    skill desfasada de main, no que la línea cambie inbox.py en su ticket.
    Los plugins de OpenCode se comprueban como entradas canónicas en el
    commit base. Solo se mira la base, origin/main y la configuración local;
    nunca el ticket.
    """
    import install
    for relative, expected in install.entradas_plugins().items():
        if _blob(project, base, relative) != expected.strip():
            raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")
    for name in install.MODULOS_FUENTE:
        fuente = install.contenido_fuente(name)
        if fuente is None:
            raise ValueError("sin skill instalada no se valida el modo auto-hospedado")
        if _blob(project, main, f"scripts/{name}.py") != fuente.strip():
            raise ValueError(f"la skill está desfasada de origin/main: scripts/{name}.py")


# EJEC-LF (dueño M-396, PO M-154): ningún dev sin fila en STATUS. Todo lanzamiento
# pasa por prepare (lanzar.py, cualquier harness): antes de crear el worktree se exige UNA
# fila del ticket en epic-*/STATUS.md en pending/open/in progress. La búsqueda es la de
# lane() (cierre_auto._filas, sin parseo nuevo); el estado se lee con el prefijo ya usado
# en inbox (_estado/_empieza). Un reintento explícito (--retry de inbox.lanzar) salta el
# estado pero no la fila única: los ~10 reintentos legítimos medidos en PASO 0 iban sobre
# returned/reported/closed.
LANZABLE = ("pending", "open", "in progress")


def _exigir_fila_lanzable(gestion: str, entry: dict) -> None:
    """Rechaza el lanzamiento sin UNA fila lanzable en epic-*/STATUS.md."""
    import cierre_auto
    ticket = entry.get("ticket") or cierre_auto.ticket_de_pedido(entry.get("id", ""))
    if not ticket:
        return
    if not list(Path(gestion).glob("epic-*/STATUS.md")):
        return  # sin STATUS no hay fuente que exigir (fixtures sin gestión real)
    filas = cierre_auto._filas(gestion, ticket)
    if not filas:
        raise ValueError(f"agrega la fila de {ticket} en epic-*/STATUS.md antes de lanzar")
    if len(filas) != 1:
        raise ValueError(f"{ticket} tiene {len(filas)} filas en epic-*/STATUS.md; lanzar exige una sola")
    if entry.get("retry"):
        return
    import inbox
    estado = inbox._estado(filas[0][2])
    if not inbox._empieza(estado, *LANZABLE):
        raise ValueError(f"la fila de {ticket} está en «{estado}»; lanzar exige pending/open/in progress")


def prepare(root: str, entry: dict) -> dict:
    """Crea o recupera únicamente el worktree de este pedido, sin tocar el principal."""
    import install
    project = _binding(root, entry.get("project", "")) if entry.get("project") else None
    if project is None:
        raise ValueError("pedido sin project; encola con --repo del proyecto de aplicación")
    errors = install.install(Path(project), check=True)
    if errors:
        raise ValueError("instala las entradas canónicas antes de lanzar: " + ", ".join(errors))
    main = _main_fresco(project)
    auto = install.modo_auto_hospedado(project)
    if not auto:
        _validar_base_consumidor(project, main)
    directory, branch = _location(project, entry["id"])
    current = metadata(directory) if Path(directory).exists() else None
    if current:
        expected = {"id": entry["id"], "project": project, "branch": branch,
                    "gestion": str(Path(root).resolve().parent), "directory": directory}
        if any(current.get(key) != value for key, value in expected.items()):
            raise ValueError("el directorio existente pertenece a otro pedido")
        return current
    _exigir_fila_lanzable(str(Path(root).resolve().parent), entry)
    if Path(directory).exists():
        raise ValueError("el directorio del pedido ya existe sin metadata válida")
    if entry.get("linea"):
        ln = line(root, entry["linea"])
        if ln["project"] != project or ln["pm"] != entry.get("pm"):
            raise ValueError(f"la línea {entry['linea']} es de otro PM o proyecto")
        base = git(project, "rev-parse", f"refs/heads/{ln['branch']}^{{commit}}")
    else:
        base = main
    if auto:
        _validar_base_auto_hospedada(project, base, main)
    Path(directory).parent.mkdir(parents=True, exist_ok=True)
    git(project, "worktree", "add", "-b", branch, directory, base)
    # El lock de Git añade protección aun frente a limpiadores que no conocen la metadata.
    git(project, "worktree", "lock", "--reason", "pedido pendiente de integración y gate", directory)
    data = {"id": entry["id"], "project": project, "branch": branch, "base": base,
            "gestion": str(Path(root).resolve().parent), "directory": directory}
    gd = _gitdir(directory)
    assert gd is not None
    (gd / MARKER).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    _link_modules(project, directory)
    return data


def receipt(root: str, request_id: str) -> Path:
    return Path(root) / ".lanzar" / f"{_id(request_id)}.delivery"


def _entry(root: str, request_id: str) -> dict:
    import inbox
    request_id = _id(request_id)
    found = [entry for entry in inbox.launch_records(root) if entry.get("id") == request_id]
    if len(found) != 1:
        raise ValueError("pedido sin lanzamiento único registrado")
    entry = found[0]
    expected, _ = _location(entry.get("project", ""), request_id)
    if entry.get("directory") != expected or not entry.get("base"):
        raise ValueError("pedido sin worktree administrado verificable")
    # codex/dev/ solo identifica entregas anteriores al 2026-11-11 (dueño: Codex
    # fuera de la skill); las nuevas usan dev/. Se valida contra la rama
    # registrada en el lanzamiento, no contra el prefijo.
    if entry.get("branch") not in (f"dev/{request_id}", f"codex/dev/{request_id}"):
        raise ValueError("pedido sin worktree administrado verificable")
    _binding(root, entry["project"])
    return entry


def _proyectos_del_buzon(root: str) -> list[str]:
    """Proyectos que este buzón ya conoce (lanzamientos, recibos, cola y líneas).

    Un worktree manual no trae project en el pedido, pero vive en uno de estos
    proyectos: el buzón solo atiende a uno normalmente. Sin tocar prepare ni gate.
    """
    import inbox
    proyectos: list[str] = []

    def _agrega(project: object) -> None:
        if isinstance(project, str) and project and project not in proyectos:
            proyectos.append(project)

    for record in inbox.launch_records(root):
        _agrega(record.get("project"))
    lanzar = Path(root) / ".lanzar"
    for path in sorted(lanzar.glob("*.delivery")) + sorted(lanzar.glob("*.json")):
        try:
            _agrega(json.loads(path.read_text()).get("project"))
        except (OSError, ValueError):
            continue
    for path in sorted(Path(root, ".lineas").glob("*.json")):
        try:
            _agrega(json.loads(path.read_text()).get("project"))
        except (OSError, ValueError):
            continue
    return proyectos


def _manual(root: str, request_id: str) -> dict | None:
    """Entrada reconstruida de un worktree administrado sin lanzamiento ni recibo
    (DREAM-R1, sesiones manuales D-12): solo la metadata trae project/base/directory."""
    for project in _proyectos_del_buzon(root):
        directory, branch = _location(project, request_id)
        if not Path(directory).exists():
            continue
        meta = metadata(directory)
        if meta and all(meta.get(key) == value for key, value in
                        (("id", request_id), ("project", project),
                         ("branch", branch), ("directory", directory))) and meta.get("base"):
            return {"id": request_id, "project": project, "branch": branch,
                    "base": meta["base"], "gestion": meta.get("gestion"), "directory": directory}
    return None


def _clean(directory: str) -> None:
    if git(directory, "status", "--porcelain", "--untracked-files=all"):
        raise ValueError("el worktree tiene cambios sin commit o archivos sin seguimiento")


def _commit(project: str, value: str) -> str:
    if not re.fullmatch(r"[0-9a-fA-F]{7,40}", value):
        raise ValueError("se requiere un SHA de commit")
    return git(project, "rev-parse", f"{value}^{{commit}}")


# 2026-11-13: de 31 devoluciones de una semana, varias fueron de forma y se revisaban a mano: el
# reporte copiado dentro de la rama, el reporte sin el SHA entregado, la base vieja. entregar lo
# comprueba una vez para todos.
def _cambiados(entry: dict, sha: str) -> list:
    return git(entry["project"], "diff", "--name-only", entry["base"], sha).splitlines()


def _sin_copias_de_gestion(entry: dict, sha: str) -> None:
    gestion = Path(entry["gestion"]).resolve()
    if gestion == Path(entry["project"]).resolve():
        return
    copias = [p for p in _cambiados(entry, sha) if (gestion / p).is_file()]
    if copias:
        raise ValueError("la rama trae copias de archivos de gestión: " + ", ".join(copias[:5]) +
                         ". Los reportes y capturas viven solo en gestión; sácalos de la rama con git rm.")


def _reporte(entry: dict) -> Path | None:
    """Ruta del reporte del ticket si el ticket existe en gestión; None si no hay ticket."""
    ticket = entry["id"].split("--")[0]
    for tk in sorted(Path(entry["gestion"]).glob(f"*/tickets/{ticket}.md")):
        return tk.parent.parent / "reports" / f"{ticket}.md"
    return None


def _reporte_cita(entry: dict, sha: str) -> None:
    reporte = _reporte(entry)
    if reporte is None:
        return
    if not reporte.is_file():
        raise ValueError(f"falta el reporte {reporte}: escríbelo con el SHA {sha[:8]} antes de entregar")
    texto = reporte.read_text(encoding="utf-8", errors="replace")
    if sha[:8] not in texto:
        raise ValueError(f"el reporte {reporte} no cita el SHA entregado {sha[:8]}")
    if _seccion(reporte, DECISIONES) is None:
        raise ValueError(f"el reporte {reporte} no trae `## {DECISIONES}`: lista lo que decidiste sin que "
                         "el ticket lo pidiera (dependencias, compatibilidad, alcance) o escribe «Ninguna».")


# Las devoluciones de C2-E1 (jszip) y C2-D3b (compatibilidad 2-arg) salieron de decisiones del dev
# que el ticket no pedía; con esta sección el PM las ve antes de registrar-pr (dueño, 2026-11-13).
DECISIONES = "Decisiones fuera del ticket"


def _seccion(reporte: Path | None, titulo: str) -> str | None:
    """La sección `## <titulo>` del reporte en una línea; None si no está."""
    if reporte is None or not reporte.is_file():
        return None
    m = re.search(rf"^##\s*{re.escape(titulo)}\s*\n(.*?)(?=^##\s|\Z)",
                  reporte.read_text(encoding="utf-8", errors="replace"), re.M | re.S)
    return " ".join(m.group(1).split())[:600] if m else None


def _avisar_pr_al_po(root: str, entry: dict, data: dict) -> str | None:
    """El aviso «PR listo» al PO lo emite registrar-pr, no el PM a mano (dueño, 2026-11-13).

    Usa el mismo token que pr_watch, que así lo reconoce como entregado y no lo duplica.
    Idempotente: un segundo registrar-pr del mismo head no vuelve a avisar.
    """
    import inbox
    import pr_watch
    token = f"[pr:{data['pr_repo']}#{data['pr']}@{data['pr_head']}]"
    if pr_watch._already_delivered(Path(root), token):
        return None
    reporte = _reporte(entry)
    mirar = _seccion(reporte, "Qué mirar con sesión")
    decisiones = _seccion(reporte, DECISIONES)
    if decisiones and re.fullmatch(r"(?i)ningun[ao]\.?", decisiones):
        decisiones = None
    if entry.get("linea"):
        # T-CONGELA (E4: anuncio parcial con 4 tickets en la línea): el aviso
        # lista TODOS los pedidos de la línea, no solo el que registra.
        pedidos = sorted(d["id"] for d in _line_requests(root, entry["linea"]) if d.get("id"))
        alcance = f"(pedidos {', '.join(pedidos)}, " if pedidos else f"(pedido {entry['id']}, "
    else:
        alcance = f"(pedido {entry['id']}, "
    texto = (f"[encargo] PR listo para revisión: https://github.com/{data['pr_repo']}/pull/{data['pr']} "
             f"{alcance}head {data['pr_head'][:12]}, revisado por {entry.get('pm') or 'el PM'}). "
             f"Reporte: {reporte or 'sin ticket en gestión'}. "
             + (f"Decisiones fuera del ticket: {decisiones} " if decisiones else "")
             + (f"Qué mirar con sesión: {mirar} " if mirar else "")
             + f"Preview: python3 {Path(__file__).resolve()} preview {root} --pr {data['pr']}. "
             f"Este aviso no autoriza el merge. {token}")
    return inbox.send(root, "PO", "registrar-pr", texto)


def _avisar_base_vieja(root: str, entry: dict, sha: str) -> None:
    if entry.get("linea"):
        target, via = f"refs/heads/{line(root, entry['linea'])['branch']}", "integrar y `dev_worktree.py linea sincronizar`"
    else:
        target, via = "refs/heads/main", "`dev_worktree.py reubicar`"
    try:
        tip = git(entry["project"], "rev-parse", target)
    except Exception:
        return
    if tip == entry["base"]:
        return
    otros = set(git(entry["project"], "diff", "--name-only", entry["base"], tip).splitlines())
    choques = sorted(otros & set(_cambiados(entry, sha)))
    if choques:
        print(f"aviso: {target[11:]} cambió {', '.join(choques[:5])} desde tu base {entry['base'][:8]}. "
              f"Revisa si tu cambio sigue vigente; el PM lo lleva con {via}.", file=sys.stderr)


def deliver(root: str, request_id: str, commit: str, cwd: str) -> dict:
    import inbox
    with inbox.launch_lock(root):
        entry = _entry(root, request_id)
        meta = metadata(entry["directory"])
        if not meta or any(meta.get(key) != entry.get(key) for key in meta):
            raise ValueError("metadata no coincide con el lanzamiento")
        if Path(cwd).resolve() != Path(entry["directory"]).resolve():
            raise ValueError("la entrega debe ejecutarse desde el worktree del pedido")
        sha = _commit(entry["project"], commit)
        if git(entry["directory"], "rev-parse", "HEAD") != sha or sha == entry["base"]:
            raise ValueError("el commit entregado debe ser el HEAD nuevo del worktree")
        git(entry["project"], "merge-base", "--is-ancestor", entry["base"], sha)
        _clean(entry["directory"])
        _sin_copias_de_gestion(entry, sha)
        _reporte_cita(entry, sha)
        _avisar_base_vieja(root, entry, sha)
        path = receipt(root, request_id)
        if path.exists():
            old = json.loads(path.read_text())
            if old.get("commit") != sha:
                raise ValueError("el pedido ya tiene otro commit entregado")
            return old
        data = {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=sha, status="delivered")
        if entry.get("linea"):
            data["linea"] = entry["linea"]
        inbox.write_request(str(path), data)
        return data


def _idle(root: str, entry: dict, db_path: str) -> None:
    """La sesión del dev terminó: idle en el runtime, o ya procesada por el reap, que es el único que
    la borra; una sesión que falta sin ese registro no prueba nada y sigue bloqueando."""
    import inbox
    try:
        with closing(sqlite3.connect(f"file:{Path(db_path).resolve()}?mode=ro", uri=True)) as db:
            row = db.execute("select time_busy,time_idle from session_v2 where id=?", (entry["session"],)).fetchone()
    except sqlite3.Error as exc:
        raise ValueError(f"runtime no observable: {exc}") from exc
    if row is None and entry.get("session") in inbox.devs_procesados(root):
        return
    if not row or not row[1] or (row[0] or 0) >= row[1]:
        raise ValueError("la sesión no está observada como terminada/idle")


def _integrated(entry: dict, sha: str, tip: str) -> None:
    result = subprocess.run(["git", "-C", entry["project"], "merge-base", "--is-ancestor", tip, sha],
                            capture_output=True)
    if result.returncode == 0:
        return
    if result.returncode != 1:
        raise ValueError("no se pudo comprobar la integración")
    lines = git(entry["project"], "cherry", sha, tip, entry["base"]).splitlines()
    if not lines or any(not line.startswith("- ") for line in lines):
        raise ValueError("el commit entregado todavía no está integrado en main")


def close_command(root: str, request_id: str, sha: str = "<SHA-main>") -> str:
    return shlex.join(["python3", str(Path(__file__).resolve()), "cerrar", str(Path(root).resolve()),
                       "--pedido", request_id, "--integrado", sha, "--sincronizar"])


# Dueño 2026-11-17 (TEMPORIZADORES en costos): una auditoría de solo lectura no deja commit ni PR,
# y su cierre quedaba a mano (worktree y rama ancla vivos, fila editada sin flujo). La Lane se lee
# de STATUS.md, nunca de un flag: sin fila única o con otra Lane, el cierre sin merge falla.
SOLO_LECTURA = "solo lectura"


def lane(gestion: str, ticket: str) -> str | None:
    """Lane normalizada de la única fila del ticket en los epic-*/STATUS.md; None si no hay una sola."""
    import cierre_auto
    filas = cierre_auto._filas(gestion, ticket)
    if len(filas) != 1 or len(filas[0][2]) < 2:
        return None
    return " ".join(filas[0][2][1].strip("* ").lower().replace("-", " ").split())


def close_sin_merge_command(root: str, request_id: str, reporte: str = "<ruta-del-reporte>") -> str:
    return shlex.join(["python3", str(Path(__file__).resolve()), "cerrar", str(Path(root).resolve()),
                       "--pedido", request_id, "--sin-merge", "--reporte", reporte])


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


def _pr_viejo_cerrado_sin_mergear(entry: dict, viejo: int, repo: str) -> bool:
    """El PR viejo está CLOSED y sin mergear en GitHub (vía pr_watch).

    pull_identity descarta el estado y _merged_pull solo ve merges: no hay
    detector que devuelva el estado sin filtrar, así que se lee el mismo
    endpoint `pulls/{n}` con el transporte de pr_watch (`_gh`); la pertenencia
    al repositorio de origin ya la validó pull_identity antes de llamar aquí.
    """
    import pr_watch
    raw = json.loads(pr_watch._gh(entry["project"], "api", f"repos/{repo}/pulls/{viejo}"))
    if not isinstance(raw, dict):
        raise ValueError("respuesta de PR inválida")
    return (raw.get("state") == "closed" and raw.get("merged") is not True
            and not raw.get("merged_at"))


def _pr_registration(entry: dict, data: dict, pr: int, sha: str | None = None,
                     branch: str | None = None, *, require_open: bool = False) -> dict:
    import pr_watch
    if any(data.get(key) != entry.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite registrar PR o preview")
    reemplazo = None
    if "pr" in data and data["pr"] != pr:
        viejo = data["pr"]
        repo_viejo = pr_watch.pull_identity(entry["project"], viejo)["pr_repo"]
        if not _pr_viejo_cerrado_sin_mergear(entry, viejo, repo_viejo):
            raise ValueError(f"cierra el PR #{viejo} primero; "
                             "ya existe un PR distinto registrado y no se sobrescribe")
        reemplazo = viejo
    observed = (pr_watch.pull_identity(entry["project"], pr, require_open=True)
                if require_open else pr_watch.pull_identity(entry["project"], pr))
    if reemplazo is not None:
        observed["pr_reemplazado"] = reemplazo
    if data.get("pr_repo", observed["pr_repo"]).lower() != observed["pr_repo"].lower():
        raise ValueError("ya existe otro repositorio registrado; no se sobrescribe")
    git(entry["project"], "check-ref-format", "--branch", observed["pr_branch"])
    if branch is not None and branch != observed["pr_branch"]:
        raise ValueError("la rama indicada no corresponde al PR real")
    if sha is not None and _commit(entry["project"], sha) != observed["pr_head"]:
        raise ValueError("el SHA revisado no corresponde al head real del PR")
    if data.get("reubicando"):
        raise ValueError("reubicación en curso; termina con reubicar --continuar o --abortar")
    if require_open:
        # El PM verificó la entrega al registrar este HEAD. Aquí se comprueba su vigencia.
        if data.get("pr_head") != observed["pr_head"]:
            raise ValueError("el head del PR cambió o falta; el PM debe registrar-pr tras revisarlo")
        return observed
    pr_head = _commit(entry["project"], observed["pr_head"])
    try:
        _integrated(entry, pr_head, data["commit"])
    except ValueError as exc:
        if entry.get("linea"):
            raise ValueError(
                f"el head del PR no contiene la entrega {entry['id']}; intégrala a la línea "
                f"{entry['linea']} con `dev_worktree.py integrar` y registra el PR por línea con "
                f"`dev_worktree.py registrar-pr --linea {entry['linea']}`") from exc
        raise ValueError("el head del PR no contiene la entrega; reubícala con dev_worktree.py reubicar "
                         "y abre el PR desde la rama del pedido") from exc
    return observed


def _exigir_linea_solo_codigo(root: str, name: str) -> None:
    """Candado LINEA-SOLO-CODIGO (dueño vía claude M-697 punto 3, PO M-73): la línea
    solo trae integrar, sincronizar o revertir. Todo otro commit directo en la rama
    se rechaza en `registrar-pr --linea`, no en el guard.

    Solo mira la primera ascendencia (`--first-parent`): los commits de main que
    trae `linea sincronizar` entran por el segundo padre y no se revisan. `Reintegra`
    la genera el mismo `integrate` al retomar tras una pausa, así que cuenta como
    integrar.
    """
    ln = line(root, name)
    project = ln["project"]
    head = git(project, "rev-parse", f"refs/heads/{ln['branch']}")
    base = ln["base"]
    if head == base:
        return
    if not _ancestor(project, base, head):
        raise ValueError(
            f"la línea {name} no desciende de su base {base[:12]}: ábrela de nuevo e integra "
            f"solo con `dev_worktree.py integrar` y `dev_worktree.py linea sincronizar`, y repite "
            f"`dev_worktree.py registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")
    for row in git(project, "log", "--first-parent", "--format=%H %s", f"{base}..{head}").splitlines():
        sha, _, subject = row.partition(" ")
        if subject.startswith(("Integra ", "Reintegra ", "Sincroniza ", "Revierte integra ")):
            continue
        raise ValueError(
            f"la línea {name} trae un commit directo {sha[:12]} («{subject}»): solo se admite "
            f"`Integra ... en {ln['branch']}`, `Sincroniza {ln['branch']} con main ...` o "
            f"`Revierte integra ...`. Saca el commit de {ln['branch']} (revierte el commit directo "
            f"o rehace la línea) e integra solo con `dev_worktree.py integrar` y "
            f"`dev_worktree.py linea sincronizar`, y repite "
            f"`dev_worktree.py registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")


def _autosincronizar(root: str, entry: dict, pr: int, observado: dict) -> dict:
    """Punto 7.1: head atrás sin conflicto → trae origin/main a la línea y devuelve la identidad re-observada.

    El merge es `--no-ff` en el worktree de la línea (nunca reescribe SHA
    integrados) + push, igual que `linea sincronizar` a mano. Solo líneas: el
    pedido suelto no tiene worktree propio del PM para fusionar.
    """
    import pr_watch
    res = sync_line(root, entry["linea"])
    git(entry["project"], "push", "origin", line(root, entry["linea"])["branch"])
    nuevo = pr_watch.pull_identity(entry["project"], pr)
    if nuevo["pr_head"] != res["head"]:
        raise ValueError(f"el head del PR #{pr} cambió tras sincronizar (local {res['head'][:12]}, "
                         f"remoto {nuevo['pr_head'][:12]}); revisa y repite registrar-pr; no se registra")
    return nuevo


def _solapado_con_otro_pr(root: str, entry: dict, project: str, pr: int, head: str, main: str) -> tuple | None:
    """(otro_pr, [archivos]) si otro PR registrado y abierto toca los mismos archivos, o None.

    Punto 7.2: evita gates perdidos en paralelo (PR 137/138: dos gates sobre
    los mismos archivos, uno perdido de antemano). Barato: un `gh` por
    candidato + diffs locales por merge-base; sin suites. Solo deliveries
    pendientes con otro PR; la propia línea se mueve junta y no se bloquea a
    sí misma; lo cerrado o no verificable no bloquea.
    """
    import pr_watch
    try:
        base_propia = git(project, "merge-base", main, head)
    except ValueError:
        return None
    propios = {l for l in git(project, "diff", "--name-only", "--no-renames",
                               base_propia, head).splitlines() if l.strip()}
    if not propios:
        return None
    for path in sorted((Path(root) / ".lanzar").glob("*.delivery")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        otro = data.get("pr")
        if not isinstance(otro, int) or isinstance(otro, bool) or otro == pr:
            continue
        if data.get("status") != "delivered":
            continue
        if data.get("linea") is not None and data.get("linea") == entry.get("linea"):
            continue
        try:
            identidad = pr_watch.pull_identity(project, otro, require_open=True)
            _traer_revision(project, otro, identidad["pr_head"])
            base_otra = git(project, "merge-base", main, identidad["pr_head"])
        except ValueError:
            continue
        solape = sorted(propios & {l for l in git(
            project, "diff", "--name-only", "--no-renames",
            base_otra, identidad["pr_head"]).splitlines() if l.strip()})
        if solape:
            return otro, solape
    return None


def register_pr(root: str, request_id: str, pr: int, sha: str, *, via_linea: bool = False,
                 sin_rojo: str | None = None) -> dict:
    import inbox
    import despliegue
    import pr_watch
    # GATE-FUERA-CANDADO: el gate (suite de minutos), la observación del PR y el
    # cupo (red: gh) corren FUERA del candado; retenerlo aquí frenaba todo el
    # sistema (194 lanzar.py en espera). Dentro solo se revalida y se escribe.
    entry = _entry(root, request_id)
    if entry.get("linea") and not via_linea:
        raise ValueError(
            f"el pedido {request_id} está en la línea {entry['linea']}: no se registra PR por pedido; "
            f"el PM integra y abre un solo PR por línea: python3 {Path(__file__).resolve()} "
            f"registrar-pr {root} --linea {entry['linea']} --pr {pr} --sha {sha}")
    if via_linea and entry.get("linea"):
        _exigir_linea_solo_codigo(root, entry["linea"])
    path = receipt(root, request_id)
    data = json.loads(path.read_text())
    ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
              and (entry.get("linea") is None or _entry(root, i).get("linea") != entry.get("linea"))]
    if ajenos:
        # 2026-11-17 (M-49): MULTI-01 y MULTI-02 registraron el PR 121 y mergear quedó trabado.
        raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                         "o junta los pedidos en una línea")
    observado = _pr_registration(entry, data, pr, sha)
    # Punto 7.1 (auto-sync): el head tiene que contener origin/main. Si atrasa
    # y la fusión no tiene conflicto, se sincroniza la línea con main (merge +
    # push) y se registra el head resultante. Con conflicto se rechaza en
    # segundos con la lista de archivos, sin gate. El pedido suelto no tiene
    # worktree propio del PM para fusionar: mantiene el rechazo con remedio.
    git(entry["project"], "fetch", "origin", "main")
    _traer_revision(entry["project"], pr, observado["pr_head"])
    main = git(entry["project"], "rev-parse", "refs/remotes/origin/main")
    via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
    if not _ancestor(entry["project"], main, observado["pr_head"]):
        limpia, _, archivos = _previa_fusion(entry["project"], main, observado["pr_head"])
        if not limpia:
            lista = ", ".join(archivos) if archivos else "sin archivos listados"
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: atrasa origin/main con conflicto "
                f"en ({lista}). Resuélvelo en la línea y repite con `dev_worktree.py "
                f"registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`; no se corre el gate")
        if not entry.get("linea"):
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: su head {observado['pr_head'][:12]} no contiene "
                "origin/main. Reubica el pedido con `dev_worktree.py reubicar` y abre el PR desde la rama "
                f"del pedido, después vuelve a registrar con `dev_worktree.py registrar-pr {root} {via} "
                f"--pr {pr} --sha <nuevo-head>`; no se registra")
        observado = _autosincronizar(root, entry, pr, observado)
    # Punto 7.2 (espera por solapamiento): otro PR registrado y abierto sobre
    # los mismos archivos → rechazo rápido sin gate (sin encolar: no se agrega
    # un proceso vivo esperando).
    solapado = _solapado_con_otro_pr(root, entry, entry["project"], pr,
                                     observado["pr_head"], main)
    if solapado is not None:
        otro, solape = solapado
        lista = ", ".join(solape)
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: solapa archivos con el PR #{otro} registrado "
            f"y abierto (archivos: {lista}): espera el merge de PR {otro} (archivos: {lista}), "
            "sincroniza y re-registra; no se corre el gate")
    try:
        excepcion = _rojo_sin_fix(entry["project"], main, observado["pr_head"],
                                  ticket=entry.get("ticket"), pr=pr, sin_rojo=sin_rojo)
    except ValueError as exc:
        via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: {exc} Repite con "
            f"`dev_worktree.py registrar-pr {root} {via} --pr {pr} "
            "--sha <nuevo-head>`") from exc
    try:
        # Punto 6 (gate incremental) + MERGE-SIN-REGATE (gate_base/G): suite
        # completa o solo los módulos afectados, con G registrado en la fila.
        _gate_registro(entry["project"], observado["pr_head"], data.get("pr_head"),
                       ticket=entry.get("ticket"), pr=pr, gate_base=main)
    except ValueError as exc:
        # GATE-CACHE (dueño, vía claude M-266): registrar-pr corre el gate sobre el head
        # exacto; en rojo no registra. El verde queda en la caché por árbol
        # (scrum-gate-verde) y el cierre lo reutiliza sin re-correr.
        via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: gate en rojo sobre "
            f"{observado['pr_head'][:12]} ({exc}). Corrige y vuelve a registrar con "
            f"`dev_worktree.py registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`") from exc
    cupo = despliegue.cupo(entry["project"])
    # ROJO-EN-REGISTRO: la revalidación del head (red: gh) corre fuera del
    # candado, después del gate y antes de tomarlo; el candado no protege el
    # estado de GitHub. Dentro solo se compara y se escribe.
    revalidado = pr_watch.pull_identity(entry["project"], pr)
    with inbox.launch_lock(root):
        actual = _entry(root, request_id)
        vigente = json.loads(path.read_text())
        if any(vigente.get(key) != actual.get(key) for key in
               ("id", "project", "branch", "base", "gestion", "directory", "session")):
            raise ValueError("la entrega ya no corresponde al lanzamiento; revisa y repite "
                             "registrar-pr; no se registra")
        if vigente.get("status") != "delivered":
            raise ValueError(f"el pedido cambió de estado durante el gate (ahora {vigente.get('status')}); "
                             "revisa y repite registrar-pr; no se registra")
        if vigente != data:
            raise ValueError("el pedido cambió durante el gate; revisa y repite "
                             "registrar-pr; no se registra")
        ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
                  and (actual.get("linea") is None or _entry(root, i).get("linea") != actual.get("linea"))]
        if ajenos:
            raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                             "o junta los pedidos en una línea; no se registra")
        reciente = revalidado
        if reciente["pr_head"] != observado["pr_head"]:
            raise ValueError(
                f"el head del PR #{pr} cambió durante el gate (gateado {observado['pr_head'][:12]}, "
                f"ahora {reciente['pr_head'][:12]}); revisa el nuevo head y repite "
                "registrar-pr; no se registra")
        vigente.update(observado)
        if excepcion is not None:
            vigente["sin_rojo"] = excepcion
        else:
            vigente["rojo"] = {"base": main, "head": observado["pr_head"]}
        vigente["preview_current"] = bool(vigente.get("preview") and vigente["preview"].get("sha") == vigente["pr_head"])
        vigente["cupo_despliegues"] = cupo
        inbox.write_request(str(path), vigente)
        texto = despliegue.aviso(vigente["cupo_despliegues"])
        if texto:
            print(texto, file=sys.stderr)
        mid = _avisar_pr_al_po(root, actual, vigente)
        if mid:
            print(f"aviso «PR listo» al PO: {mid}", file=sys.stderr)
        return vigente


def _preview_pr(entry, data, pr, pr_branch, *, require_open=False):
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del preview")
    number = data["pr"] if pr is None else pr
    observed = _pr_registration(entry, data, number, branch=pr_branch, require_open=require_open)
    if data.get("pr_head", observed["pr_head"]) != observed["pr_head"]:
        raise ValueError("el head del PR cambió; el PM debe registrar-pr tras revisarlo")
    return observed


def _preview_directory(entry, directory, commit):
    cwd = str(Path(directory).resolve())
    if not Path(cwd).is_dir():
        raise ValueError("no existe el worktree para el preview")
    def common(repo):
        return (Path(repo) / git(repo, "rev-parse", "--git-common-dir")).resolve()
    if common(cwd) != common(entry["project"]) or git(cwd, "rev-parse", "HEAD") != commit:
        raise ValueError("preview no corresponde al repositorio y SHA revisado")
    if cwd != entry["directory"]:
        if not _gitdir(cwd) or metadata(cwd) or git(cwd, "rev-parse", "--abbrev-ref", "HEAD") != "HEAD":
            raise ValueError("preview adicional debe ser un worktree detached dedicado")
    _clean(cwd)
    return cwd


def prepare_preview(root, request_id, pr, port, directory, sha, pr_branch=None):
    """Decide si se reutiliza un preview o si el PO puede arrancarlo, sin mutar el recibo."""
    import preview_process
    entry = _entry(root, request_id)
    data = json.loads(receipt(root, request_id).read_text())
    observed = _preview_pr(entry, data, pr, pr_branch, require_open=True)
    commit = observed["pr_head"]
    if sha is not None and _commit(entry["project"], sha) != commit:
        raise ValueError("preview obsoleto: SHA distinto del head real del PR")
    preview = data.get("preview")
    if preview:
        if (preview.get("sha") != commit or not preview_process.alive(preview)
                or preview_process.listeners(preview["port"]) != {preview["pid"]}
                or not preview_process.loopback_listener(preview["pid"], preview["port"])):
            raise ValueError("preview registrado obsoleto o no disponible; coordina su cierre con el PO")
        _preview_directory(entry, preview["cwd"], commit)
        return {"accion": "reutilizar", **observed, **preview,
                "url": f"http://localhost:{preview['port']}"}
    if "preview" in data:
        raise ValueError("el PO ya registró --sin-preview para este pedido")
    cwd = _preview_directory(entry, directory or entry["directory"], commit)
    if port is None:
        raise ValueError("indica --puerto para comprobar que está libre antes de arrancar")
    if preview_process.listeners(port):
        raise ValueError("el puerto solicitado ya tiene un listener")
    return {"accion": "arrancar", **observed, "cwd": cwd, "sha": commit,
            "port": port, "host": "127.0.0.1", "url": f"http://127.0.0.1:{port}"}


def _preview_vigente(previo: dict | None, pr_head: str) -> bool:
    """Vigente = sirve el head actual del PR y su proceso sigue vivo. Solo ese no se pisa;
    uno obsoleto bloqueaba el preview nuevo sin forma de limpiarlo (2026-11-17, M-538)."""
    import preview_process
    if not previo or previo.get("sha") != pr_head:
        return False
    try:
        return preview_process.same_identity(preview_process.identity(previo.get("pid")), previo)
    except ValueError:
        return True  # proceso no observable: ante la duda, vigente


def register_preview(root: str, request_id: str, pr: int | None, pid: int | None, port: int | None,
                     directory: str | None, sha: str | None, pr_branch: str | None = None) -> dict:
    import inbox
    import preview_process
    path = receipt(root, request_id)
    previo = json.loads(path.read_text())
    entrada = _entry(root, request_id)
    # GATE-FUERA-CANDADO: la observación del PR (red: gh) corre fuera del candado;
    # dentro se revalida que el recibo no cambió y se escribe.
    observed_pr = _preview_pr(entrada, previo, pr, pr_branch,
                              require_open=pid is not None and "preview" not in previo)
    with inbox.launch_lock(root):
        entry = _entry(root, request_id)
        data = json.loads(path.read_text())
        if data != previo:
            raise ValueError("el pedido cambió durante la observación del PR; "
                             "repite registrar-preview; no se registra")
        preview = None
        if pid is not None:
            if directory is None or port is None or sha is None:
                raise ValueError("preview requiere PID, puerto, directorio y SHA revisado")
            observed = preview_process.identity(pid)
            cwd = str(Path(directory).resolve())
            commit = _commit(entry["project"], sha)
            if commit != observed_pr["pr_head"]:
                raise ValueError("preview obsoleto: SHA distinto del head real del PR")
            if not observed or observed["cwd"] != cwd or preview_process.listeners(port) != {pid}:
                raise ValueError("PID, cwd y listener no corresponden al preview")
            _preview_directory(entry, cwd, commit)
            preview = dict(observed, port=port, sha=commit)
            if preview_process.same_identity(data.get("preview"), preview):
                preview["started"] = data["preview"]["started"]
        if "preview" in data and data["preview"] != preview and _preview_vigente(data["preview"], observed_pr["pr_head"]):
            raise ValueError("ya existe un registro de preview vigente distinto; no se sobrescribe")
        if preview and data.get("preview") != preview and not preview_process.loopback_listener(pid, port):
            raise ValueError("el preview debe escuchar solo en loopback")
        data.update(observed_pr, preview=preview, preview_current=bool(preview))
        inbox.write_request(str(path), data)
        return data


def _pedidos_de_pr(root: str, pr: int) -> list:
    return [d.get("id") for d in (json.loads(p.read_text()) for p in Path(root, ".lanzar").glob("*.delivery"))
            if d.get("pr") == pr and d.get("status") == "delivered"]


def _pedido_de_pr(root: str, pr: int) -> str:
    found = _pedidos_de_pr(root, pr)
    if len(found) != 1:
        raise ValueError(f"PR #{pr}: {len(found)} entregas pendientes lo registran; usa --pedido")
    return found[0]


def _puerto_libre(desde: int = 3100, hasta: int = 3199) -> int:
    import socket
    import preview_process
    for port in range(desde, hasta + 1):
        if preview_process.listeners(port):
            continue
        with socket.socket() as s:
            try:
                s.bind(("127.0.0.1", port))
            except OSError:
                continue
        return port
    raise ValueError(f"sin puerto libre entre {desde} y {hasta}")


TOPE_SERVIDORES = 5  # el mismo tope que TOPE_SERVIDORES de adapters/opencode/guard.js


def _servidores_next() -> list[str]:
    """Listeners TCP cuyo proceso es next; el guard no ve este arranque porque no es `next dev`."""
    pids, pid = set(), None
    for line in subprocess.run(["lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fp"],
                               capture_output=True, text=True).stdout.splitlines():
        if line.startswith("p"):
            pids.add(line[1:])
    vivos = []
    for pid in sorted(pids):
        command = subprocess.run(["ps", "-o", "command=", "-p", pid], capture_output=True, text=True).stdout
        if re.search(r"\bnext\b", command):
            vivos.append(pid)
    return vivos


def _directorio_preview(entry: dict, commit: str) -> str:
    """El worktree del pedido si está en el head del PR; si no, uno detached dedicado."""
    import gestion
    directory = entry["directory"]
    if git(directory, "rev-parse", "HEAD") != commit:
        directory = entry["directory"] + "--preview"
        if not Path(directory).exists():
            git(entry["project"], "worktree", "add", "--detach", directory, commit)
    _link_modules(entry["project"], directory)
    for name in gestion.preview_env(entry["project"]):
        source, target = Path(entry["project"], name), Path(directory, name)
        if source.is_file() and not target.exists() and not target.is_symlink():
            target.symlink_to(source)
    return directory


def _responde(url: str) -> tuple[int, str] | None:
    import urllib.error
    import urllib.request
    class SinRedireccion(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args, **kwargs):
            return None
    try:
        r = urllib.request.build_opener(SinRedireccion).open(url, timeout=10)
        return r.status, ""
    except urllib.error.HTTPError as exc:
        return exc.code, exc.headers.get("Location") or ""
    except (urllib.error.URLError, OSError):
        return None


def preview(root: str, request_id: str | None, pr: int | None, espera: float = 120) -> dict:
    """Levanta y registra el preview de una entrega en un comando (dueño, 2026-11-13).

    Reemplaza la secuencia a mano del PO (worktree, .env, next dev, sleep, curl, lsof,
    registrar-preview): reutiliza el registrado si sigue vivo; si no, arranca en el head del
    PR en un puerto libre de loopback, espera hasta `espera` s a que la portada responda sin
    5xx ni redirección a login, y lo registra. Si no queda listo, baja lo que arrancó.
    """
    import signal
    import preview_process
    if request_id is None:
        if pr is None:
            raise ValueError("indica --pedido o --pr")
        request_id = _pedido_de_pr(root, pr)
    entry = _entry(root, request_id)
    data = json.loads(receipt(root, request_id).read_text())
    if data.get("preview"):
        return prepare_preview(root, request_id, pr, None, None, None)
    commit = _preview_pr(entry, data, pr, None, require_open=True)["pr_head"]
    vivos = _servidores_next()
    if len(vivos) >= TOPE_SERVIDORES:
        raise ValueError(f"tope-servidores: ya hay {len(vivos)} servidores next (pids {', '.join(vivos)}); "
                         "baja uno que sobre con detener-preview")
    directory = _directorio_preview(entry, commit)
    port = _puerto_libre()
    plan = prepare_preview(root, request_id, pr, port, directory, commit)
    log = receipt(root, request_id).with_suffix(".preview.log")
    with open(log, "ab") as out:
        proc = subprocess.Popen(["npx", "next", "dev", "--hostname", "127.0.0.1", "--port", str(port)],
                                cwd=directory, stdout=out, stderr=subprocess.STDOUT,
                                stdin=subprocess.DEVNULL, start_new_session=True)
    url = f"http://127.0.0.1:{port}/"
    deadline, motivo = time.monotonic() + espera, f"no respondió en {espera:.0f} s"
    try:
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                motivo = f"next terminó con código {proc.returncode}"
                break
            owners = preview_process.listeners(port)
            answer = _responde(url) if len(owners) == 1 else None
            if answer and answer[0] >= 500:
                motivo = f"la portada respondió {answer[0]}"
                break
            if answer and re.search(r"login|sign-?in|ingresar", answer[1], re.I):
                motivo = f"la portada redirige a login ({answer[1]})"
                break
            if answer:
                result = register_preview(root, request_id, pr, owners.pop(), port, directory, commit)
                return {**result, "accion": "arrancado", "url": f"http://localhost:{port}",
                        "estado_portada": answer[0], "log": str(log)}
            time.sleep(1)
    except ValueError as exc:
        motivo = str(exc)
    try:
        os.killpg(proc.pid, signal.SIGTERM)
        proc.wait(timeout=10)
    except (ProcessLookupError, subprocess.TimeoutExpired):
        pass
    tail = log.read_text(errors="replace").splitlines()[-8:]
    raise ValueError(f"preview no quedó listo: {motivo}; proceso bajado. Log {log}:\n" + "\n".join(tail))


def stop_preview(root: str, pid: int, port: int, motivo: str, por: str) -> dict:
    """Baja un servidor next de cualquier sesión (dueño, 2026-11-12: «permite que entre devs puedan
    botarlos, pero debe haber un registro de porqué»; también PM y PO). El guard pone un tope de
    servidores en la máquina y bloquea kill sobre next dev: esta es la vía para liberar un cupo.
    Nunca baja el del checkout principal (el localhost del dueño) ni el preview de una entrega
    abierta (ese lo apaga cerrar). Cada detención queda en <inbox>/.servidores.log."""
    import inbox
    import preview_process
    if not (motivo or "").strip() or not (por or "").strip():
        raise ValueError("detener-preview exige --motivo y --por no vacíos")
    observed = preview_process.identity(pid)
    if not observed:
        raise ValueError("el PID ya no existe; no hay nada que apagar")
    if preview_process.listeners(port) != {pid}:
        raise ValueError("el PID no es el único listener del puerto")
    command = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    if "next" not in command:
        raise ValueError("solo se baja un servidor next")
    cwd = observed["cwd"]
    principal = subprocess.run(["git", "-C", cwd, "rev-parse", "--path-format=absolute", "--git-dir",
                                "--git-common-dir"], capture_output=True, text=True).stdout.split()
    if len(principal) == 2 and principal[0] == principal[1]:
        raise ValueError("es el checkout principal: ese localhost es del dueño")
    for path in Path(root, ".lanzar").glob("*.delivery"):
        data = json.loads(path.read_text())
        if (data.get("preview") or {}).get("pid") == pid and data.get("status") in ("delivered", "verified"):
            raise ValueError(f"preview registrado en la entrega abierta {data.get('id')}; se apaga con cerrar")
    preview_process.stop(dict(observed, port=port))
    row = {"fecha": datetime.now().astimezone().isoformat(timespec="seconds"), "por": por.strip(),
           "pid": pid, "puerto": port, "cwd": cwd, "comando": command.strip()[:200], "motivo": motivo.strip()}
    with open(Path(root, ".servidores.log"), "a", encoding="utf-8") as log:
        log.write(json.dumps(row, ensure_ascii=False) + "\n")
    return {"detenido": pid, "puerto": port, "cwd": cwd}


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


def _avanzar_main(project: str, remote: str) -> None:
    """Avanza main local hasta el remoto (solo avance directo, sin reescribir historia).

    Si el remoto no avanza al local, no hay nada que traer: se sigue con el
    main local (M-154: cerrar acepta cualquier SHA de main, así que un local
    que ya contiene al remoto sirve igual).
    """
    old = git(project, "rev-parse", "refs/heads/main")
    if old == remote:
        return
    if _ancestor(project, remote, old):
        return
    ancestry = subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor", old, remote], capture_output=True)
    if ancestry.returncode == 1:
        raise ValueError("main local diverge de origin/main; se conserva la historia y se requiere revisión antes de sincronizar")
    if ancestry.returncode:
        raise ValueError("no se pudo comprobar el avance directo de main")
    for bloque in git(project, "worktree", "list", "--porcelain").split("\n\n"):
        if "branch refs/heads/main" in bloque.splitlines():
            checkout = bloque.splitlines()[0].removeprefix("worktree ")
            if git(checkout, "status", "--porcelain"):
                raise ValueError(f"main está en uso por un checkout con cambios ({checkout}); sincronízalo allí sin descartarlos")
            git(checkout, "merge", "--ff-only", remote)  # limpio: avanzar es lo mismo que haría el dueño a mano
            return
    git(project, "update-ref", "refs/heads/main", remote, old)


def _traer_main(project: str) -> str:
    """fetch + avance directo de main local; retorna el tip remoto.

    M-154: cerrar ya no exige un SHA esperado (acepta cualquier SHA de main
    que contenga la entrega), así que no se compara contra un SHA previo.
    """
    git(project, "fetch", "origin", "main")
    remote = git(project, "rev-parse", "refs/remotes/origin/main")
    _avanzar_main(project, remote)
    return remote


def sync_main(project: str, expected: str) -> None:
    """Actualiza solo main, nunca el checkout/index compartidos de otra rama."""
    git(project, "fetch", "origin", "main")
    remote = git(project, "rev-parse", "refs/remotes/origin/main")
    if remote != expected:
        raise ValueError("origin/main cambió; usa el SHA remoto actual y repite el cierre")
    _avanzar_main(project, remote)


GATE_LOCK = "/private/tmp/verificar-commit.lock"


# DREAM-UMBRALES §0 (dueño, M-189): el gate deja una fila por corrida en
# `<gestion>/.sesiones/gates.jsonl` (NUNCA en metricas.jsonl: dream la lee por
# posición y cada fila es una sesión; mezclar tipos rompe `_agregar` y el cursor).
GATES = "gates.jsonl"


def _registrar_gate(project: str, fila: dict) -> None:
    """Agrega 1 fila a `<gestion>/.sesiones/gates.jsonl` (append atómico).

    Best-effort: si falla, avisa por stderr y el gate NO falla.
    """
    import gestion
    try:
        base = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
        os.makedirs(os.path.dirname(base), exist_ok=True)
        with open(base, "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
            f.flush()
            os.fsync(f.fileno())
    except Exception as exc:
        print(f"aviso: no se pudo registrar el gate en {GATES}: {exc}",
              file=sys.stderr)


def _candado_ruta() -> str:
    return os.environ.get("VERIFICAR_COMMIT_LOCK_DIR", GATE_LOCK)


def _tomar_candado() -> None:
    """Candado global de máquina (mkdir atómico), el mismo de verificar-commit.sh."""
    lock = _candado_ruta()
    pid_path = os.path.join(lock, "pid")
    while True:
        try:
            os.mkdir(lock)
            try:
                with open(pid_path, "w", encoding="utf-8") as f:
                    f.write(str(os.getpid()))
            except OSError:
                pass
            return
        except FileExistsError:
            pass
        try:
            with open(pid_path, encoding="utf-8") as f:
                dueno = int(f.read().strip())
        except (OSError, ValueError):
            dueno = 0
        if dueno == os.getpid():
            return
        if not dueno:
            # Candado ajeno recién nacido (aún sin PID): se espera sin borrarlo.
            time.sleep(2)
            continue
        try:
            os.kill(dueno, 0)
            vivo = True
        except ProcessLookupError:
            vivo = False
        except PermissionError:
            vivo = True
        if not vivo:
            # Huérfano: se recupera solo, como verificar-commit.sh.
            try:
                os.remove(pid_path)
            except OSError:
                pass
            try:
                os.rmdir(lock)
            except OSError:
                pass
            continue
        time.sleep(5)


def _soltar_candado() -> None:
    lock = _candado_ruta()
    pid_path = os.path.join(lock, "pid")
    try:
        with open(pid_path, encoding="utf-8") as f:
            propio = f.read().strip() == str(os.getpid())
    except (OSError, ValueError):
        propio = False
    if propio:
        try:
            os.remove(pid_path)
        except OSError:
            pass
    try:
        os.rmdir(lock)
    except OSError:
        pass


class TopeExcedido(ValueError):
    """El gate no terminó antes del tope: ya está muerto y el gate queda rojo."""


def _tope_gate(project: str) -> int:
    """Tope del gate en segundos: `gate_tope_s` de umbrales (900 por defecto).

    Única lectura: `_verificar_gate` y `_correr_en_temporal` pasan por aquí;
    el parcial del proyecto (`<gestion>/umbrales.json`) lo ajusta."""
    import umbrales
    return umbrales.leer(project)["gate_tope_s"]


def _correr_con_tope(args: list, cwd: str, env: dict | None, tope: int) -> tuple:
    """Corre `args` con tope en segundos; devuelve (código, salida combinada).

    Pasado el tope mata el process group completo (start_new_session + killpg, sin
    huérfanos) y lanza TopeExcedido con la cola del log, para que el gate quede rojo."""
    proc = subprocess.Popen(args, cwd=cwd, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, errors="replace",
                            start_new_session=True)
    try:
        salida, _ = proc.communicate(timeout=tope)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            salida, _ = proc.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            # Un hijo en sesión propia (setsid) hereda el stdout y killpg no lo
            # alcanza: esperar el EOF colgaría el gate. Se descarta la parcial,
            # se cosecha el sh ya muerto (poll no bloquea) y se cierra el pipe.
            salida = ""
            proc.poll()
            try:
                proc.stdout.close()
            except OSError:
                pass
        cola = "\n".join((salida or "").splitlines()[-20:])
        raise TopeExcedido(f"gate excedio el tope de {tope} s; probable test colgado"
                           + (f"\n{cola}" if cola else ""))
    return proc.returncode, salida or ""


def gate(project: str, sha: str, ticket: str | None = None,
         pr: int | None = None, *, etapa: str | None = None,
         gate_base: str | None = None) -> str:
    """Veredicto del gate sobre el SHA exacto; verde retorna el SHA, rojo es ValueError.

    Con `gate = "<comando>"` en .scrum.toml corre el comando con `sh -c` en un
    worktree temporal limpio de ese SHA (con node_modules enlazados) bajo el
    semáforo de suites (`suite_semaforo`, TOPE_SUITES cupos), y lo retira
    siempre. Sin `gate` corre `scripts/verificar-commit.sh <sha>` en el
    checkout principal, igual que hoy, también bajo el semáforo.

    DREAM-UMBRALES §0: cada corrida que corre deja 1 fila en
    `<gestion>/.sesiones/gates.jsonl` (`inicio`, `proyecto`, `ticket`, `pr`,
    `sha` del head gateado, `gate_base` (G: el main sobre el que pasó el gate,
    MERGE-SIN-REGATE), `tree`, `fallos` (módulos en rojo; [] si verde;
    None si no se identificaron), `espera_s`, `duracion_s`, `resultado`
    ok|rojo|tope, `carga_1m` al partir).
    `espera_s` es lo que el cupo tardó en conseguirse y `duracion_s` la
    corrida sola (QTEST-6 paso 7: antes la duración incluía la espera).
    El registro
    es best-effort (ver `_registrar_gate`) y un árbol ya verde en caché no es
    corrida: no deja fila.
    MERGE-ETAPAS: `etapa` (p. ej. "fusionado") marca la fila del gate que corre
    dentro de mergear, sin cambiar el veredicto.
    Punto 6 (gate incremental): un re-registro con corrección mínima deja fila
    `ok-incremental` con `etapa` "incremental" (ver `_gate_incremental`); esas
    filas nunca sirven de base (la base siempre es un gate completo, sin etapa).
    """
    import gestion
    tip = _commit(project, sha)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    verdes = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    if verdes.is_file() and tree in verdes.read_text().split():
        return tip  # mismo árbol ya verde: el merge de un head al día no se recompila al cerrar
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado = "rojo"
    fallos = None
    politica = None
    espera = 0.0
    try:
        import suite_semaforo
        with suite_semaforo.con_cupo() as espera:
            try:
                codigo, politica, salida = _verificar_gate(project, tip)
            except TopeExcedido:
                resultado = "tope"
                raise
            if salida:
                sys.stdout.write(salida)
            if codigo:
                resultado = "rojo"
                fallos = _fallos_unittest(salida)
                raise ValueError(f"gate rechazado ({codigo}); se conserva el worktree")
            resultado = "ok"
            fallos = []
    finally:
        total = time.monotonic() - t0
        fila = {
            "inicio": inicio,
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr,
            "sha": tip, "tree": tree, "fallos": fallos,
            "espera_s": round(espera, 2),
            "duracion_s": round(max(total - espera, 0.0)),
            "resultado": resultado, "carga_1m": carga}
        if gate_base is not None:
            fila["gate_base"] = gate_base
        if etapa is not None:
            fila["etapa"] = etapa
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
            fila["avisos"] = avisos
        _registrar_gate(project, fila)
    with verdes.open("a") as f:
        f.write(tree + "\n")
    return tip


def _verificar_gate(project: str, tip: str):
    """(codigo, politica, salida): corre el gate y devuelve la salida combinada.

    No lanza por rojo (codigo != 0; el llamador decide con `fallos`); el
    TopeExcedido se propaga (el gate queda rojo por tope). Punto 6: la salida
    vuelve para identificar los módulos que fallaron (antes se imprimía y se
    perdía); `gate()` la reemite tal cual por stdout.
    """
    import contextlib
    import gestion
    import io
    tope = _tope_gate(project)
    comando = gestion.gate(project)
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        if comando is None:
            verifier = Path(project) / "scripts/verificar-commit.sh"
            if not verifier.is_file():
                raise ValueError('sin gate para el proyecto: declara gate = "<comando>" en .scrum.toml '
                                 "o agrega scripts/verificar-commit.sh")
            codigo, salida = _correr_con_tope(["bash", str(verifier), tip], project, None, tope)
            if salida:
                sys.stdout.write(salida)
            politica = None
        else:
            codigo, politica = _correr_en_temporal(project, tip, comando, tope=tope,
                                                   despues=lambda temporal: _politica_tests(project, temporal))
    return codigo, politica, buf.getvalue()


# Punto 6 (gate incremental, dueño 2026-11-20): la selección vive aquí y la
# única lista de compartidos es COMPARTIDOS (junto a ES_TEST, un solo lugar).
_FALLO_RE = re.compile(r"^(?:FAIL|ERROR): \S+ \(([^()]*)\)", re.MULTILINE)


def _fallos_unittest(salida: str) -> list | None:
    """Módulos con tests en rojo en una salida de `python -m unittest`.

    Devuelve la lista ordenada (p. ej. `["test_dev_worktree"]`) o None si no se
    pudo identificar (sin líneas FAIL/ERROR, o módulo punteado ajeno al
    descubrimiento plano): ante la duda el re-registro corre suite completa.
    """
    if not salida:
        return None
    modulos = set()
    for m in _FALLO_RE.finditer(salida):
        partes = m.group(1).split(".")
        if len(partes) != 2:
            return None  # punteado (loader, subpaquete): no es el plano test_*
        modulos.add(partes[0])
    return sorted(modulos) or None


def _forma_descubrimiento(comando: str | None) -> tuple | None:
    """(python, banderas, dir_s) si el gate es discovery plano reescribible.

    Solo `python -m unittest discover -s DIR` (con banderas `-q`/`-v`/`-f`/`-b`)
    se reescribe a `python -m unittest mod...`. Cualquier otra forma
    (verifier-script, `-t`, `-p`/`-k` ya filtrado, ruta absoluta, flags
    desconocidos) → None: el re-registro corre suite completa.
    """
    import shlex
    if not comando:
        return None
    try:
        partes = shlex.split(comando)
    except ValueError:
        return None
    if len(partes) < 4 or partes[1:4] != ["-m", "unittest", "discover"]:
        return None
    dirdesc = None
    banderas = []
    i = 4
    while i < len(partes):
        a = partes[i]
        if a in ("-q", "-v", "-f", "-b"):
            banderas.append(a)
            i += 1
        elif a == "-s" and dirdesc is None and i + 1 < len(partes):
            dirdesc = partes[i + 1]
            i += 2
        else:
            return None
    if dirdesc is None:
        dirdesc = "."
    if os.path.isabs(dirdesc):
        return None
    return partes[0], banderas, dirdesc


def _comando_incremental(comando: str | None, modulos: list) -> tuple | None:
    """(argv, dir_s) para correr solo `modulos`, o None si no se reescribe."""
    for m in modulos:
        if not m or not re.fullmatch(r"[A-Za-z_]\w*", m):
            return None
    forma = _forma_descubrimiento(comando)
    if forma is None:
        return None
    python, banderas, dirdesc = forma
    return [python, "-m", "unittest", *banderas, *modulos], dirdesc


def _imports_de(texto: str) -> set:
    """Top-level importados por un .py (ast; ante error de sintaxis: vacío)."""
    import ast
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return set()
    nombres = set()
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            for alias in nodo.names:
                nombres.add(alias.name.split(".")[0])
        elif isinstance(nodo, ast.ImportFrom):
            if nodo.level:
                if nodo.module:
                    nombres.add(nodo.module.split(".")[0])
                else:
                    for alias in nodo.names:
                        nombres.add(alias.name.split(".")[0])
            elif nodo.module:
                nombres.add(nodo.module.split(".")[0])
    return nombres


def _modulos_afectados(project: str, base: str, head: str, dirdesc: str) -> tuple:
    """(módulos | None, motivo). Stems de tests bajo `dirdesc` que importan lo cambiado (grafo, no nombre).

    (None, motivo) si el diff toca COMPARTIDOS o cualquier no-.py: los tests
    leen guard.js, shell_guard.js, umbrales.json, SKILL.md y references/*.md
    (M-181), dependencias invisibles al grafo de imports de .py → suite
    completa. El stem de cada .py cambiado es ancla (incluye los tests
    cambiados) y solo corren los tests que lo importan directo; lo indirecto
    lo atrapa la suite completa sobre main después del merge.
    """
    cambiados = [l for l in git(project, "diff", "--name-only", "--no-renames", base, head).splitlines()
                 if l.strip()]
    if any(c in COMPARTIDOS for c in cambiados):
        return None, "el diff toca COMPARTIDOS"
    if any(not c.endswith(".py") for c in cambiados):
        return None, "el diff toca no-.py"
    anclas = {Path(c).stem for c in cambiados}
    try:
        pys = [l for l in git(project, "ls-tree", "-r", "--name-only", head).splitlines()
               if l.strip().endswith(".py")]
    except ValueError:
        return None, "no se pudo listar el árbol al head"
    importa = {}
    for ruta in pys:
        try:
            texto = git(project, "show", f"{head}:{ruta}")
        except ValueError:
            continue
        importa[ruta] = _imports_de(texto)
    # Solo importadores DIRECTOS: el cierre transitivo elegía 60 de 71 archivos (QTEST-6 paso 8).
    alcanzados = set(anclas) | {Path(r).stem for r, imps in importa.items() if imps & anclas}
    prefijo = "" if dirdesc in (".", "./") else dirdesc.rstrip("/") + "/"
    tests = {r: imps for r, imps in importa.items()
             if r.startswith(prefijo) and "/" not in r[len(prefijo):] and Path(r).name.startswith("test")}
    elegidos = {Path(r).stem for r in tests if Path(r).stem in alcanzados}
    # Bootstrap: el test que importa el paquete de la suite (su __init__: aislamiento del
    # candado, tope y guard de procesos) corre siempre; `unittest mod...` no carga el
    # __init__ si nadie lo importa (protocolo de tests, 2026-11-20).
    paquete = Path(dirdesc.rstrip("/")).name
    if elegidos:
        elegidos |= {Path(r).stem for r, imps in tests.items() if paquete in imps}
    return sorted(elegidos), None


def _gate_de(project: str, pr: int, base: str) -> dict | None:
    """Última fila de gate COMPLETO (sin `etapa`) para ese (proyecto, pr, sha).

    Solo sirve con `fallos` identificados (lista, aunque vacía): las filas
    anteriores al punto 6 no traen `sha`/`fallos` y se ignoran, igual que las
    de tope (fallos None) → suite completa.
    """
    import gestion
    ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
    nombre = os.path.basename(os.path.abspath(project))
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return None
    hallada = None
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if fila.get("proyecto") != nombre or fila.get("pr") != pr:
            continue
        if fila.get("sha") != base or fila.get("etapa") is not None:
            continue
        if fila.get("resultado") not in ("ok", "rojo"):
            continue
        if fila.get("fallos") is None:
            continue
        hallada = fila
    return hallada


def _seleccion_gate(project: str, base: str | None, head: str, pr: int) -> tuple:
    """("completa", motivo) o ("incremental", desde, modulos). Gate selectivo (QTEST-6 paso 8).

    Todo PR corre solo los tests que importan DIRECTO lo que cambió respecto de
    origin/main (más los tests cambiados). La red de lo indirecto es la suite
    completa sobre main después del merge (decisión merge-sin-regate). Suite
    completa solo si el diff toca COMPARTIDOS o algo no-.py (los tests leen
    guard.js, SKILL.md, references: dependencias invisibles al grafo, M-181),
    o si no hay módulos identificables. `base` y `pr` quedan por compatibilidad.
    """
    import gestion
    forma = _forma_descubrimiento(gestion.gate(project))
    if forma is None:
        return ("completa", "el gate no es discovery reescribible")
    try:
        head = _commit(project, head)
        desde = git(project, "merge-base", "refs/remotes/origin/main", head)
    except ValueError:
        return ("completa", "sin merge-base con origin/main en local")
    dirdesc = forma[2]
    modulos, motivo = _modulos_afectados(project, desde, head, dirdesc)
    if modulos is None:
        return ("completa", motivo)
    if not modulos:
        return ("completa", "sin módulos afectados identificables")
    return ("incremental", desde, modulos)


def _gate_incremental(project: str, tip: str, modulos: list, base: str,
                      ticket: str | None = None, pr: int | None = None,
                      gate_base: str | None = None) -> str:
    """Gate incremental tras una corrección (punto 6): corre solo `modulos`.

    El head debe descender del `base` con gate completo (lo garantiza
    `_seleccion_gate`). Si pasa, la fila queda `ok-incremental` con `sha`,
    `tree`, `base` y `modulos` (referencia al gate completo base); si no,
    rojo con etapa incremental. Comparte la caché verde por árbol con el
    gate completo.
    Sin JUnit: la corrida selectiva no genera el reporte completo, así que la
    fila trae `modulos` en vez de `junit`/`avisos`.
    """
    import contextlib
    import gestion
    import io
    import shlex
    tip = _commit(project, tip)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    verdes = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    if verdes.is_file() and tree in verdes.read_text().split():
        return tip  # mismo árbol ya verde: no se re-corre
    comando = gestion.gate(project)
    reescrito = _comando_incremental(comando, modulos)
    if reescrito is None:
        print("[gate-incremental] gate no reescribible al correr: suite completa")
        return gate(project, tip, ticket=ticket, pr=pr)
    argv, dirdesc = reescrito
    print(f"[gate-incremental] base {base[:12]}: {' '.join(modulos)}")
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado = "rojo"
    fallos = None
    espera = 0.0
    salida = ""
    anterior = os.environ.get("PYTHONPATH")
    os.environ["PYTHONPATH"] = dirdesc + (os.pathsep + anterior if anterior else "")
    try:
        try:
            import suite_semaforo
            with suite_semaforo.con_cupo() as espera:
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    codigo = _correr_en_temporal(project, tip, shlex.join(argv))
                salida = buf.getvalue()
                if salida:
                    sys.stdout.write(salida)
                if codigo:
                    resultado = "rojo"
                    fallos = _fallos_unittest(salida)
                    raise ValueError(f"gate incremental rechazado ({codigo}); se conserva el worktree")
                resultado = "ok-incremental"
                fallos = []
        except TopeExcedido:
            resultado = "tope"
            raise
        finally:
            total = time.monotonic() - t0
            _registrar_gate(project, {
                "inicio": inicio,
                "proyecto": os.path.basename(os.path.abspath(project)),
                "ticket": ticket, "pr": pr,
                "sha": tip, "tree": tree,
                "etapa": "incremental", "base": base, "modulos": modulos,
                "gate_base": gate_base,
                "espera_s": round(espera, 2),
                "duracion_s": round(max(total - espera, 0.0)),
                "resultado": resultado, "fallos": fallos, "carga_1m": carga})
    finally:
        if anterior is None:
            os.environ.pop("PYTHONPATH", None)
        else:
            os.environ["PYTHONPATH"] = anterior
    with verdes.open("a") as f:
        f.write(tree + "\n")
    return tip


def _gate_registro(project: str, head: str, base: str | None,
                   ticket: str | None = None, pr: int | None = None,
                   gate_base: str | None = None) -> str:
    """Suite completa o incremental según `_seleccion_gate` (punto 6).

    `gate_base` (MERGE-SIN-REGATE) es el main sobre el que pasa el gate y
    queda en la fila para la vía rápida; vale en cualquier camino.
    """
    seleccion = _seleccion_gate(project, base, head, pr)
    if seleccion[0] == "incremental":
        _, base_sha, modulos = seleccion
        print(f"[gate-seleccion] incremental sobre {base_sha[:12]}: {' '.join(modulos)}")
        return _gate_incremental(project, head, modulos, base_sha, ticket=ticket, pr=pr,
                                 gate_base=gate_base)
    print(f"[gate-seleccion] completa: {seleccion[1]}")
    return gate(project, head, ticket=ticket, pr=pr, gate_base=gate_base)


# POLITICA-TESTS §2 (v1 solo avisa): el gate puede declarar un JUnit
# (`junit = "reports/junit.xml"` en .scrum.toml). Se lee en este chokepoint,
# se reduce a resumen, se compara contra pt_* de umbrales y solo avisa:
# nunca cambia el veredicto ni manda mensajes.
JUNIT_TOPE_BYTES = 20 * 1024 * 1024


def _leer_junit(temporal: str, relativo: str, project: str) -> tuple:
    """(resumen|None, avisos) del JUnit declarado. Nunca lanza: lo que falte
    o no se pueda leer es un aviso, no un rojo."""
    import xml.etree.ElementTree as ET
    ruta = os.path.join(temporal, relativo)
    if not os.path.isfile(ruta) or os.path.getsize(ruta) == 0:
        return None, ["junit declarado y no generado"]
    if os.path.getsize(ruta) > JUNIT_TOPE_BYTES:
        return None, ["reporte demasiado grande, no se parsea"]
    try:
        raiz = ET.parse(ruta).getroot()
    except Exception:
        return None, ["junit inválido, no se pudo parsear"]
    casos = list(raiz.iter("testcase"))

    def _entero(nodo, clave: str) -> int:
        try:
            return int(float(nodo.get(clave, 0)))
        except (TypeError, ValueError):
            return 0

    if casos:
        tests = len(casos)
        fallos = sum(1 for c in casos
                     if c.find("failure") is not None or c.find("error") is not None)
        saltados = sum(1 for c in casos if c.find("skipped") is not None)
    else:
        tests = _entero(raiz, "tests")
        fallos = _entero(raiz, "failures") + _entero(raiz, "errors")
        saltados = _entero(raiz, "skipped")
    import umbrales
    criterios = umbrales.leer(project)
    fallos_max, test_max_s = criterios["pt_fallos_max"], criterios["pt_test_max_s"]
    lentos: list = []
    if casos and test_max_s > 0:
        for c in casos:
            try:
                seg = float(c.get("time", 0) or 0)
            except (TypeError, ValueError):
                continue
            if seg > test_max_s:
                nombre = c.get("name", "?")
                if c.get("classname"):
                    nombre = f"{c.get('classname')}::{nombre}"
                lentos.append((nombre, seg))
        lentos.sort(key=lambda t: -t[1])
        lentos = lentos[:10]
    resumen = {"tests": tests, "fallos": fallos, "saltados": saltados,
               "lentos": [{"nombre": n, "segundos": round(s, 3)} for n, s in lentos]}
    avisos = []
    if tests == 0:
        avisos.append("el JUnit no trae ningún test")
    if fallos > fallos_max:
        avisos.append(f"gate verde con {fallos} tests fallando en el JUnit")
    if lentos:
        tope_txt = str(int(test_max_s)) if float(test_max_s) == int(test_max_s) else str(test_max_s)
        detalle = ", ".join(f"{n} ({s:.1f} s)" for n, s in lentos)
        avisos.append(f"{len(lentos)} tests sobre {tope_txt} s: {detalle}")
    return resumen, avisos


def _politica_tests(project: str, temporal: str):
    """Lee el JUnit declarado antes de retirar el temporal y lo avisa por stdout.

    Devuelve (resumen, avisos) para la fila de gate(), o None si el proyecto
    no declara `junit`. Solo la llama `_verificar_gate` (vía `despues`);
    `_rojo_sin_fix` no la pasa: sin JUnit y sin avisos.

    `gestion.junit` invalido (absoluta o con `..`) lanza ValueError: es un
    error de configuración y el gate queda rojo, igual que un gate mal
    declarado.
    """
    import gestion
    relativo = gestion.junit(project)
    if relativo is None:
        aviso = 'gate sin reporte de tests: declara junit = "<ruta>" en .scrum.toml'
        sys.stdout.write(f"[politica-tests] {aviso}\n")
        return (None, [aviso])
    resumen, avisos = _leer_junit(temporal, relativo, project)
    for aviso in avisos:
        sys.stdout.write(f"[politica-tests] {aviso}\n")
    return (resumen, avisos)


def _correr_en_temporal(project: str, tip: str, comando: str, preparar=None, tope: int | None = None,
                        despues=None):
    """Corre `comando` en un worktree temporal limpio de `tip` (bajo el semáforo
    de suites: un cupo por proceso, ver `suite_semaforo`) y lo retira.
    `preparar(directorio)` ajusta el árbol antes de correr; devuelve el código de salida.
    Pasado el tope (argumento `tope`, o `gate_tope_s` de umbrales) mata el process group y lanza
    TopeExcedido: el gate queda rojo y nunca se guarda verde en la caché.
    `despues(temporal)` corre antes de retirar el temporal y su retorno viaja
    con el código: sin `despues` devuelve el código; con `despues` devuelve
    (código, retorno de `despues`).
    El hijo hereda el cupo solo cuando el gate lo pasa explícitamente
    (`SCRUM_SUITE_SLOT` + `SCRUM_SUITE_HIJA` inyectados en su entorno, que
    el guard consume de un solo uso): una suite anidada que no es hija del
    gate ve el entorno limpio y cuenta su propio cupo (P7-R2)."""
    if tope is None:
        tope = _tope_gate(project)
    import suite_semaforo
    with suite_semaforo.con_cupo():
        indice = suite_semaforo.cupo_actual()
        base = tempfile.mkdtemp(prefix="gate-")
        temporal = os.path.join(base, "wt")
        try:
            git(project, "worktree", "add", "--detach", temporal, tip)
            _link_modules(project, temporal)
            if preparar:
                preparar(temporal)
            entorno = {k: v for k, v in os.environ.items()
                       if k not in (suite_semaforo.SLOT_ENV, suite_semaforo.HIJO_ENV)}
            entorno["VERIFICAR_COMMIT_LOCK_DIR"] = os.path.join(base, "lock")
            if indice is not None:
                entorno[suite_semaforo.SLOT_ENV] = str(indice)
                entorno[suite_semaforo.HIJO_ENV] = "1"
            codigo, salida = _correr_con_tope(["sh", "-c", comando], temporal, entorno, tope)
            if salida:
                sys.stdout.write(salida)
            if despues is None:
                return codigo
            return codigo, despues(temporal)
        finally:
            subprocess.run(["git", "-C", project, "worktree", "unlock", temporal], capture_output=True)
            try:
                git(project, "worktree", "remove", "--force", temporal)
            except ValueError:
                pass
            shutil.rmtree(base, ignore_errors=True)


def _retirar_worktree(project: str, directory: str, forzado: bool = False) -> None:
    """Retira el worktree si existe; forzado borra aunque no esté integrado."""
    if not Path(directory).exists():
        return
    if forzado:
        subprocess.run(["git", "-C", project, "worktree", "unlock", directory], capture_output=True)
        git(project, "worktree", "remove", "--force", directory)
        return
    git(project, "worktree", "unlock", directory)
    try:
        git(project, "worktree", "remove", directory)
    except ValueError:
        git(project, "worktree", "lock", "--reason", "cierre incompleto", directory)
        raise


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
    if "preview" not in data:
        raise ValueError("falta registrar preview o --sin-preview; no se retira la entrega")
    directory = entry["directory"]
    exists = Path(directory).exists()
    if exists:
        if metadata(directory) != {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory")}:
            raise ValueError("metadata no coincide")
        if git(directory, "rev-parse", "HEAD") != tip:
            raise ValueError("el worktree avanzó después de entregar")
        _clean(directory)
    elif data.get("verified") != sha:
        raise ValueError("el worktree desapareció antes del cierre; requiere revisión")
    _integrated(entry, sha, tip)
    import despliegue
    # Estado barato antes de cualquier trabajo (M-154): lo que no se puede
    # desplegar igual se cierra, pero queda visible en el recibo.
    estado_despliegue = despliegue.estado(project, sha)
    if synchronize:
        _traer_main(project)
    if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "la entrega (el tip actual o un ancestro posterior al merge) y repite el cierre")
    with inbox.launch_lock(root):
        _idle(root, entry, db_path)
        if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
            raise ValueError("main cambió y --integrado ya no está en main; repite con el SHA actual")
        branch_ref = f"refs/heads/{entry['branch']}"
        present = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref], capture_output=True, text=True)
        if present.returncode == 0 and present.stdout.strip() != tip:
            raise ValueError("la rama avanzó durante el cierre")
        if Path(directory).exists():
            if git(directory, "rev-parse", "HEAD") != tip:
                raise ValueError("el worktree avanzó durante el cierre")
            _clean(directory)
        preview = data["preview"]
        extra = _preview_extra(entry, data)
        if extra is not None:
            _integrated(entry, sha, preview["sha"])
            _clean(extra)
        if preview:
            import preview_process
            preview_process.stop(preview)
        data.update(verified=sha, status="verified")
        inbox.write_request(str(path), data)
        if extra is not None and Path(extra).exists():
            git(project, "worktree", "remove", extra)
        _retirar_worktree(project, directory)
        if present.returncode == 0:
            git(project, "update-ref", "-d", branch_ref, tip)
        # El cierre libera recursos igual; lo que no puede pasar es que un
        # «integrado sin desplegar» (p. ej. cupo del hosting) quede invisible.
        data.update(status="closed", despliegue=estado_despliegue)
        inbox.write_request(str(path), data)
        texto = despliegue.aviso(data["despliegue"])
        if texto:
            print(texto, file=sys.stderr)
        return data


# Dueño 2026-11-17: en costos el PR 118 perdió los sub-tabs que main ya tenía (base vieja) y 121 + 122,
# verdes cada uno por su lado, dejaron tsc rojo en main hasta el arreglo #125. Un head que contiene
# origin/main produce un merge con su mismo árbol: el gate del head es el gate de main.
# QTEST-2 (dueño, 2026-11-18): la debilidad típica del test escrito por IA es pasar aunque el código
# esté mal. Antes del merge, el gate se corre con la producción de la entrega revertida a la base:
# tiene que fallar. Un cambio sin comportamiento nuevo (refactor, docs) se salta con motivo explícito.
ES_TEST = re.compile(r"(^|/)(tests?|__tests__|spec)/|(^|/)test_[^/]*$|_test\.[^/.]+$"
                     r"|\.(test|spec)\.[^/]+$|Test\.java$|_spec\.rb$")
# ROJO-PROSA (dueño M-1122): la prosa no es producción para el rojo-sin-fix.
# Un PR solo de .md no corre el rojo. Criterio en un solo punto, como
# COMPARTIDOS del gate incremental (P6).
ES_PROSA = re.compile(r"\.md$")


# MERGE-SIN-CEREMONIA P6 + MERGE-SIN-REGATE: la única lista de compartidos es
# COMPARTIDOS (junto a ES_TEST, un solo lugar). Punto 6 (gate incremental):
# archivos que obligan a suite completa aunque el diff sea mínimo; la
# selección del gate (`_seleccion_gate`, vía `_modulos_afectados`) es la única
# lectora. Esta rama aún no trae el P6 de main (PR 134): la lista es idéntica
# para que el merge las unifique en una.
COMPARTIDOS = frozenset({
    "scripts/dev_worktree.py",
    "scripts/tests/__init__.py",
    "scripts/tests/integracion.py",
    "scripts/verificar-commit.sh",
    ".scrum.toml",
})


def _carga_1m():
    """Carga media de 1 min al partir, o None si no se puede leer."""
    try:
        return round(os.getloadavg()[0], 2)
    except OSError:
        return None


def _registrar_total(project: str, ticket: str | None, pr: int | None,
                     inicio: str, carga, etapas: dict,
                     resultado: str = "ok", motivo: str | None = None,
                     regate: str | None = None) -> None:
    """Fila total de mergear: suma atribuida de sus etapas en `etapas`.

    Sin `duracion_s` a propósito: dream solo mira `duracion_s` (sanos = ok,
    atípicos = tope o sobre el umbral) y el total no es una corrida del gate:
    no debe mover el p90 ni salir atípico. El detalle por etapa va en `etapas`.

    M-132: `resultado` distingue el desenlace (ok | error, antes siempre decía
    "total") y `motivo` dice por qué no completó (punto 4: sin suites en
    mergear, todo rechazo es error/error; el head cambiado se rechaza antes,
    sin fila). En el flujo limpio no va motivo: no cambia ninguna fila sana.
    La llama solo `_merge_pr` (un solo try/finally): cubre todos los caminos.
    MERGE-SIN-REGATE: `regate` (omitido | requerido) y `motivo` (al-dia,
    sin-solapamiento, solapamiento, compartidos, conflicto, sin-gate, error)
    miden cuántos gates se ahorran: omitido solo cuando el head atrasado
    mergeó sin regate.
    """
    redondeo = {k: round(v, 2) for k, v in etapas.items()}
    fila = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "mergear-total",
        "resultado": resultado, "total_s": round(sum(redondeo.values()), 2),
        "etapas": redondeo,
        "carga_1m": carga}
    if motivo is not None:
        fila["motivo"] = motivo
    if regate is not None:
        fila["regate"] = regate
    _registrar_gate(project, fila)


def _clasificar_total(exc: BaseException) -> tuple:
    """(resultado, motivo) de la fila mergear-total desde la excepción que cortó mergear.

    Punto 4: mergear solo verifica (al-día, candados) y mergea; sin suites no
    hay rojo ni tope propios. Todo rechazo deja error/error; el head cambiado
    se rechaza antes, sin fila.
    """
    return "error", "error"


def _previa_fusion(project: str, main: str, head: str) -> tuple:
    """Chequeo previo de la fusión con `git merge-tree` (rescate M-152).

    No toca el índice ni el worktree: segundos, sin correr suites. Devuelve
    (limpia, segundos, archivos_con_conflicto). Punto 4 la usa para clasificar
    el rechazo del PR atrasado en mergear (con conflicto → reubicar; limpio →
    re-registra); punto 7.1 la usa igual en registrar-pr, pero el limpio de
    una línea se auto-sincroniza en vez de rechazarse.
    """
    t0 = time.monotonic()
    proc = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", main, head],
        capture_output=True, text=True)
    duracion = time.monotonic() - t0
    if proc.returncode == 0:
        return True, duracion, []
    if proc.returncode == 1:
        archivos = [l for l in proc.stdout.splitlines()[1:] if l.strip()]
        return False, duracion, archivos
    raise ValueError(f"no se pudo pre-chequear la fusión ({(proc.stderr or '').strip()}); "
                     "no se mergeó")


# QTEST-4 (dueño, 2026-11-20): `python -m unittest` sale con código 5 y
# "NO TESTS RAN" cuando no descubre ningún test (pytest: 5 y "no tests
# ran"). Ese código no es rojo: es no haber probado nada. Antes contaba
# como rojo y el candado pasaba sin detectar nada.
_VACIA_RE = re.compile(r"Ran 0 tests|NO TESTS RAN|no tests ran|no tests collected", re.IGNORECASE)
_ALGUN_TEST_RE = re.compile(r"Ran [1-9]\d* tests?", re.IGNORECASE)

def _suite_vacia(codigo: int, salida: str) -> bool:
    """True si la corrida no corrió ningún test (nada que detectar).

    Código 5 (unittest y pytest: suite vacía) o el marcador en la salida;
    si la salida muestra tests corridos, no está vacía aunque el código sea 5
    (un gate ajeno puede usar ese código para otra cosa).
    """
    texto = salida or ""
    if _ALGUN_TEST_RE.search(texto):
        return False
    if codigo == 5:
        return True
    return bool(_VACIA_RE.search(texto))


def _tests_del_pr(project: str, base: str, head: str) -> list:
    """Rutas de test que el PR agrega o modifica y existen en el head.

    `--diff-filter=AM`: un test borrado no se puede correr. `--no-renames`
    para un solo diff neto (igual que `_candados_borrados`).
    """
    diff = git(project, "diff", "--name-only", "--no-renames", "--diff-filter=AM",
               base, head).splitlines()
    candidatos = sorted(p for p in diff if ES_TEST.search(p))
    if not candidatos:
        return []
    en_head = set(git(project, "ls-tree", "-r", "--name-only", head).splitlines())
    return [p for p in candidatos if p in en_head]


def _modulos_unittest(rutas: list) -> list:
    """Solo .py: es lo que `python3 -m unittest` sabe correr en este repo."""
    return sorted(p[:-3].replace("/", ".") for p in rutas if p.endswith(".py"))


def _ruta_cache_rojo(project: str) -> Path:
    return Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-rojo-verde"


def _rojo_cacheado(project: str, base: str, head: str) -> str | None:
    """Veredicto cacheado para el par (base, head), o None si nunca corrió."""
    ruta = _ruta_cache_rojo(project)
    if not ruta.is_file():
        return None
    for linea in ruta.read_text().splitlines():
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict) and fila.get("base") == base and fila.get("head") == head:
            return fila.get("veredicto")
    return None


def _cachear_rojo(project: str, base: str, head: str, veredicto: str, motivo: str | None = None) -> None:
    fila: dict = {"base": base, "head": head, "veredicto": veredicto}
    if motivo is not None:
        fila["motivo"] = motivo
    with _ruta_cache_rojo(project).open("a") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")


def _fila_rojo(project: str, ticket: str | None, pr: int | None, inicio: str,
               carga, duracion: float, resultado: str, motivo: str | None = None) -> None:
    fila: dict = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "rojo-sin-fix",
        "duracion_s": round(duracion),
        "resultado": resultado, "carga_1m": carga}
    if motivo is not None:
        fila["motivo"] = motivo
    _registrar_gate(project, fila)


def _rojo_sin_fix(project: str, base: str, head: str, *, ticket: str | None = None,
                  pr: int | None = None, sin_rojo: str | None = None) -> str | None:
    """El rojo corre en `registrar-pr`, acotado a los tests que toca el PR (ROJO-EN-REGISTRO).

    Solo los módulos de test que el PR agrega o modifica sobre la base, nunca la
    suite completa: segundos, no minutos. Se corren sobre el árbol base con los
    tests del head superpuestos: si al menos uno falla, el PR lo detecta (rojo
    confirmado). Caché por (base, head): un par que ya corrió no vuelve a correr.

    Devuelve None (detecta) o el motivo de excepción (refactor sin cambio de
    comportamiento, declarado con --sin-rojo en registrar-pr). Sin tests que
    correr y sin motivo, si ningún test falla sin el fix, o si la corrida
    acotada no corrió ningún test (QTEST-4: pase vacuo), rechaza: no registra.
    Un colgado (tope) no prueba nada: deja su fila y rechaza (fail-closed).
    ROJO-PROSA: la prosa (.md) no es producción; un PR solo de prosa vuelve
    en silencio, sin corrida ni fila.
    """
    motivo = (sin_rojo or "").strip() or None
    base = _commit(project, base)
    head = _commit(project, head)
    veredicto = _rojo_cacheado(project, base, head)
    if veredicto == "detecta":
        return None
    if veredicto == "excepcion":
        if motivo is None:
            raise ValueError("rojo sin el fix: el par ya quedó exceptuado pero la excepción se declara "
                             'en cada registro con --sin-rojo "<motivo>"; no se registra')
        return motivo
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    carga = _carga_1m()
    t0 = time.monotonic()
    if motivo is not None:
        _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "excepcion", motivo)
        _cachear_rojo(project, base, head, "excepcion", motivo)
        return motivo
    rutas = _tests_del_pr(project, base, head)
    modulos = _modulos_unittest(rutas)
    if not modulos:
        # ROJO-PROSA (dueño M-1122): la prosa no es producción para el
        # rojo-sin-fix. Un PR solo de .md no tiene fix que detectar: vuelve
        # en silencio, sin corrida ni fila.
        cambiadas = git(project, "diff", "--name-only", "--no-renames", base, head).splitlines()
        if cambiadas and all(ES_PROSA.search(p) for p in cambiadas):
            return None
        raise ValueError(
            "rojo sin el fix: el PR no agrega ni modifica tests ejecutables sobre la base. "
            "Agrega al menos un test que falle sin el fix, o declara la excepción de refactor "
            'sin cambio de comportamiento con --sin-rojo "<motivo>" en registrar-pr; no se registra')
    if shutil.which("python3") is None:
        raise ValueError("rojo sin el fix: sin python3 no se pueden correr los tests del PR; no se registra")
    muestra = ", ".join(modulos[:3]) + (" …" if len(modulos) > 3 else "")

    def superponer(directorio: str) -> None:
        for ruta in rutas:
            if not ruta.endswith(".py"):
                continue
            destino = Path(directorio, ruta)
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(git(project, "show", f"{head}:{ruta}"))

    try:
        # QTEST-4 en el rojo acotado (fusión con main): la salida se captura
        # para detectar la suite vacía; un 0 tests con código 0 es un pase
        # vacuo, no un rojo confirmado.
        import contextlib
        import io
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            codigo = _correr_en_temporal(project, base, "python3 -m unittest " + " ".join(modulos),
                                         superponer)
        salida = buf.getvalue()
        if salida:
            sys.stdout.write(salida)
    except TopeExcedido:
        _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "tope")
        raise ValueError("rojo sin el fix: la corrida acotada excedió el tope; no prueba nada "
                         "y no se registra") from None
    if _suite_vacia(codigo, salida):
        _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "vacia")
        raise ValueError(
            "rojo sin el fix: la corrida acotada sobre la base no corrió ningún test "
            f"(código {codigo}) sobre ({muestra}): el candado pasaría sin haber probado nada. "
            "Agrega un test que detecte el cambio, o declara la excepción con "
            '--sin-rojo "<motivo>" en registrar-pr; no se registra')
    _fila_rojo(project, ticket, pr, inicio, carga, time.monotonic() - t0, "ok" if codigo == 0 else "rojo")
    if codigo != 0:
        _cachear_rojo(project, base, head, "detecta")
        return None
    raise ValueError(f"rojo sin el fix: los tests del PR pasan sobre la base ({muestra}). "
                     "Ningún test detecta el cambio: agrega uno que falle sin él, o declara "
                     'la excepción con --sin-rojo "<motivo>" en registrar-pr; no se registra')


def _candados_borrados(project: str, base: str, head: str, candados_ok: str | None = None) -> str | None:
    """El diff neto base..head no debe borrar aserciones sin motivo explícito (CANDADOS-GATE, dueño M-344).

    Reutiliza scripts/candados.py: se conecta, no se reescribe. Un solo diff
    neto: lo borrado y reescrito dentro del PR (rework de su propio test,
    revert revertido, merge de sincronización) no cuenta. Devuelve el motivo
    saneado (para el recibo) o None; sin motivo y con borrados netos, rechaza el merge.
    """
    import candados
    motivo = (candados_ok or "").strip()
    borrados = candados.removed_net(project, _commit(project, base), _commit(project, head))
    if borrados and not motivo:
        raise ValueError(f"candados: el PR borra {candados.summary(borrados)} sin justificación. "
                         'Si la baja es intencional (refactor, limpieza, cambio de comportamiento), '
                         'repite con --candados-ok "<motivo>" y el motivo queda en el recibo')
    return motivo or None


def _traer_revision(project: str, number: int, head: str) -> None:
    """Si el head no está local, trae pull/N/head (el PR existe en origin aunque este clon no lo tenga)."""
    try:
        _commit(project, head)
    except ValueError:
        git(project, "fetch", "origin", f"pull/{number}/head")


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


def _gate_base_de(project: str, pr: int, head: str) -> str | None:
    """G del head gateado: `gate_base` de su última fila de gate.

    Última fila en gates.jsonl con ese (proyecto, pr, sha == head), de gate
    completo (sin `etapa`, resultado ok) o incremental (`etapa` incremental,
    resultado ok-incremental). None si no hay (filas viejas sin `sha` ni
    `gate_base`, o head sin gate registrado): sin G no hay vía rápida.
    """
    import gestion
    ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
    nombre = os.path.basename(os.path.abspath(project))
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return None
    base = None
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if fila.get("proyecto") != nombre or fila.get("pr") != pr:
            continue
        if fila.get("sha") != head:
            continue
        if fila.get("etapa") is None:
            if fila.get("resultado") != "ok":
                continue
        elif fila.get("etapa") == "incremental":
            if fila.get("resultado") != "ok-incremental":
                continue
        else:
            continue
        if fila.get("gate_base"):
            base = fila["gate_base"]
    return base


def _via_sin_regate(project: str, number: int, revisado: str, main: str) -> tuple:
    """(True, G, "") si el head atrasado mergea sin regate; si no, (False, causa, detalle).

    G = el main sobre el que pasó su gate ok (de la fila del gate); M = los
    archivos cambiados en main desde G; P = los del PR entre su merge-base y
    el head. Vía rápida solo si G sigue ancestro de ambos, `git merge-tree`
    funde limpio (lo verifica el llamador), M ∩ P = ∅ y nadie toca
    COMPARTIDOS (la misma lista del gate incremental P6).
    """
    g = _gate_base_de(project, number, revisado)
    if g is None:
        return False, "sin-gate", "sin gate registrado para este head"
    if not _ancestor(project, g, main) or not _ancestor(project, g, revisado):
        return False, "sin-gate", "el main del gate ya no es ancestro"
    base = git(project, "merge-base", main, revisado)
    m = {l for l in git(project, "diff", "--name-only", "--no-renames", g, main).splitlines()
         if l.strip()}
    p = {l for l in git(project, "diff", "--name-only", "--no-renames", base, revisado).splitlines()
         if l.strip()}
    solape = sorted(m & p)
    if solape:
        detalle = ", ".join(solape[:5]) + (" …" if len(solape) > 5 else "")
        return False, "solapamiento", detalle
    tocados = sorted((m | p) & COMPARTIDOS)
    if tocados:
        return False, "compartidos", ", ".join(tocados)
    return True, g, ""


def _prs_tras_verde(project: str, sha: str) -> tuple:
    """(último main verde | None, [#PRs]) entrados a main desde ese verde.

    El último verde es la última fila `etapa: main-post-merge` con resultado
    ok; los PR salen de los merge commits (`pull request #N`) entre ese sha y
    el actual. Sin verde previo, los últimos 20 merges. Best-effort: si git
    falla, (None, []).
    """
    import gestion
    ruta = os.path.join(gestion.raiz_gestion(project), ".sesiones", GATES)
    nombre = os.path.basename(os.path.abspath(project))
    ultimo = None
    try:
        with open(ruta, encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        lineas = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if (fila.get("proyecto") == nombre and fila.get("etapa") == "main-post-merge"
                and fila.get("resultado") == "ok" and fila.get("sha")):
            ultimo = fila["sha"]
    try:
        if ultimo:
            subjects = git(project, "log", "--merges", "--format=%s",
                           f"{ultimo}..{sha}").splitlines()
        else:
            subjects = git(project, "log", "--merges", "--format=%s", "-20", sha).splitlines()
    except ValueError:
        return None, []
    prs = []
    for s in subjects:
        m = re.search(r"pull request #(\d+)", s)
        if m and int(m.group(1)) not in prs:
            prs.append(int(m.group(1)))
    return ultimo, prs


def _avisar_rojo_en_main(root: str, project: str, sha: str, ticket: str | None,
                         pr: int | None, pm: str | None) -> str:
    """Aviso [rojo-en-main] al PO, a claude y al PM del PR. Devuelve el texto."""
    import inbox
    ultimo, prs = _prs_tras_verde(project, sha)
    base_txt = f"último main verde {ultimo[:12]}" if ultimo else "sin main verde previo registrado"
    prs_txt = ", ".join(f"#{n}" for n in prs) if prs else "sin identificar"
    texto = (f"[rojo-en-main] {sha[:12]}: el gate de main-post-merge salió rojo "
             f"tras el merge del PR #{pr} ({ticket or 'sin ticket'}); {base_txt}; "
             f"PR entrados desde entonces: {prs_txt}. Revisa y revierte si corresponde.")
    for buzon in dict.fromkeys(["PO", "claude", *([pm] if pm else [])]):
        inbox.send(root, buzon, "mergear", texto)
    return texto


def gate_main_post_merge(project: str, sha: str, ticket: str | None = None,
                         pr: int | None = None, root: str | None = None,
                         pm: str | None = None) -> str:
    """Gate de main tras el merge, sin bloquear (MERGE-SIN-REGATE punto 2).

    Corre el gate sobre el nuevo origin/main con su propio cupo del semáforo
    (vía `gate`; el semáforo aún no tiene niveles, eso es PREFERENTES) y deja
    su fila `etapa: main-post-merge`. En rojo avisa [rojo-en-main] al PO, a
    claude y al PM del PR. Devuelve ok|rojo; no lanza (vive en segundo plano).
    """
    try:
        gate(project, sha, ticket=ticket, pr=pr, etapa="main-post-merge", gate_base=sha)
    except ValueError:
        if root is not None:
            _avisar_rojo_en_main(root, project, sha, ticket, pr, pm)
        return "rojo"
    return "ok"


def _lanzar_main_post_merge(project: str, sha: str, ticket: str | None,
                            pr: int | None, root: str, pm: str | None) -> None:
    """Dispara `gate_main_post_merge` en segundo plano, sin bloquear el merge.

    Hijo detached (`start_new_session`, sin stdio): sigue vivo aunque el
    mergear termine. Punto de sutura para los tests (espían aquí que el merge
    lanza el gate sin correrlo en el flujo).
    """
    scripts = os.path.dirname(os.path.abspath(__file__))
    codigo = ("import sys; sys.path.insert(0, %r); import dev_worktree as _dw; "
              "_dw.gate_main_post_merge(%r, %r, ticket=%r, pr=%r, root=%r, pm=%r)"
              % (scripts, project, sha, ticket, pr, root, pm))
    subprocess.Popen([sys.executable, "-c", codigo], stdin=subprocess.DEVNULL,
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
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


def _merge_pr(project: str, number: int, head, candados_ok: str | None = None, *,
              ticket: str | None = None, post_merge: dict | None = None) -> str:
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
        inicio = datetime.now().astimezone().isoformat(timespec="seconds")
        carga = _carga_1m()
        etapas: dict = {}
        resultado, motivo, regate, clasificado = "error", "error", "requerido", False
        try:
            git(project, "fetch", "origin", "main")
            _traer_revision(project, number, revisado)
            main = git(project, "rev-parse", "refs/remotes/origin/main")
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
                    post_merge={"root": root, "pm": entry["pm"]})
    try:
        result = close_line(root, name, sha, db_path, synchronize=True)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre de la línea quedó pendiente: {exc}. "
                         f"Cuando se resuelva: dev_worktree.py cerrar {root} --linea {name} --integrado {sha} "
                         "--sincronizar") from exc
    inbox.send(root, entry["pm"], "mergear",
               f"[encargo] línea {name} integrada: PR #{pr} mergeado en main {sha[:12]}; cerrados "
               f"{', '.join(i.split('--')[0] for i in result['cerrados'])}"
               f"{'; sin integrar: ' + ', '.join(result['sin_integrar']) if result['sin_integrar'] else ''}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               "Marca closed en STATUS.md.")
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
                    post_merge={"root": root, "pm": entry["pm"]})
    try:
        result = close(root, request_id, sha, db_path, synchronize=True)
    except ValueError as exc:
        raise ValueError(f"merge hecho ({sha[:12]}) pero el cierre quedó pendiente: {exc}. "
                         f"Cuando se resuelva: {close_command(root, request_id, sha)}") from exc
    if data.get("status") == "closed":  # reintento de algo ya cerrado: el PM ya fue avisado
        return result
    despliegue = (result.get("despliegue") or {}).get("estado", "desconocido")
    inbox.send(root, entry["pm"], "mergear",
               f"[encargo] {entry['id'].split('--')[0]} integrado: PR #{number} mergeado en main {sha[:12]} "
               f"(pedido {request_id}); preview apagado, worktree y rama retirados, despliegue {despliegue}. "
               f"{'Candados-ok: ' + candados_ok.strip() + '. ' if (candados_ok or '').strip() else ''}"
               "Marca closed en STATUS.md.")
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


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="action", required=True)
    db = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))
    for action in ("entregar", "reubicar", "cerrar", "descartar", "registrar-pr", "registrar-preview", "integrar"):
        parser = sub.add_parser(action)
        parser.add_argument("root", help="directorio inbox, no su carpeta padre")
        if action in ("cerrar", "registrar-pr", "registrar-preview"):
            who = parser.add_mutually_exclusive_group(required=True)
            who.add_argument("--pedido")
            who.add_argument("--linea", help="todos los pedidos integrados a la línea")
        else:
            parser.add_argument("--pedido", required=True)
        if action == "registrar-pr":
            parser.add_argument("--pr", type=int, required=True)
            parser.add_argument("--sha", required=True, help="head revisado por el PM")
            parser.add_argument("--sin-rojo", metavar="MOTIVO", default=None,
                                help="excepción de refactor sin cambio de comportamiento: queda en el "
                                "recibo y en gates.jsonl; mergear exige el OK del dueño")
        elif action == "reubicar":
            mode = parser.add_mutually_exclusive_group()
            mode.add_argument("--continuar", action="store_true", help="tras resolver conflictos y git add")
            mode.add_argument("--abortar", action="store_true", help="vuelve a la entrega original")
        elif action == "registrar-preview":
            parser.add_argument("--pr", type=int, help="opcional; debe coincidir con el registro del PM")
            mode = parser.add_mutually_exclusive_group(required=True)
            mode.add_argument("--pid", type=int)
            mode.add_argument("--sin-preview", action="store_true")
            mode.add_argument("--preparar", action="store_true",
                              help="comprueba el preview antes de arrancar; no escribe ni inicia procesos")
            parser.add_argument("--puerto", type=int)
            parser.add_argument("--directorio")
            parser.add_argument("--sha")
            parser.add_argument("--rama-pr", help="rama real del PR si el PM transplantó el commit")
        elif action in ("entregar", "cerrar"):
            parser.add_argument("--commit" if action == "entregar" else "--integrado", required=action == "entregar")
            if action == "cerrar":
                parser.add_argument("--sincronizar", action="store_true")
                parser.add_argument("--sin-merge", action="store_true",
                                    help="ticket con Lane «solo lectura»: retira worktree y rama sin merge")
                parser.add_argument("--reporte", help="con --sin-merge: el reporte en gestión")
        elif action == "descartar":
            parser.add_argument("--motivo", required=True)
    parser = sub.add_parser("mergear", help="PO: merge del head revisado, cierre y aviso al PM en un comando")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument("--pedido")
    who.add_argument("--pr", type=int, help="busca la entrega pendiente que registró este PR; "
                     f"sin entrega, es un retoque del PO (hasta +{TOPE_RETOQUE} líneas, gate sobre el head)")
    parser.add_argument("--candados-ok", metavar="MOTIVO", help="acepta que el PR borre aserciones; el motivo "
                        "queda en el recibo")
    parser.add_argument("--sin-rojo", metavar="MOTIVO", help="el rojo-sin-fix pasa sin probar nada o en verde "
                        "en la base (solo retoque); el motivo queda en la salida")
    parser = sub.add_parser("preview", help="PO: levanta y registra el preview de una entrega en un comando")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    who = parser.add_mutually_exclusive_group(required=True)
    who.add_argument("--pedido")
    who.add_argument("--pr", type=int, help="busca la entrega pendiente que registró este PR")
    parser.add_argument("--espera", type=float, default=120, help="segundos máximos hasta que responda")
    parser = sub.add_parser("detener-preview", help="baja un servidor next de cualquier sesión, con motivo")
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--pid", type=int, required=True, help="PID del listener")
    parser.add_argument("--puerto", type=int, required=True)
    parser.add_argument("--por", required=True, help="tu buzón: quién lo baja")
    parser.add_argument("--motivo", required=True, help="por qué lo bajas")
    parser = sub.add_parser("linea", help="rama de integración del PM: un PR por lote")
    parser.add_argument("op", choices=("abrir", "sincronizar"))
    parser.add_argument("root", help="directorio inbox, no su carpeta padre")
    parser.add_argument("--linea", required=True)
    parser.add_argument("--pm", help="abrir: PM dueño de la línea")
    parser.add_argument("--repo", help="abrir: checkout principal de la aplicación")
    args = ap.parse_args(argv)
    each = lambda fn: [fn(d["id"]) for d in _line_requests(args.root, args.linea) if d.get("linea_integrada")]
    try:
        if args.action == "entregar":
            result = deliver(args.root, args.pedido, args.commit, os.getcwd())
        elif args.action == "reubicar":
            result = rebase(args.root, args.pedido, db,
                "continuar" if args.continuar else "abortar" if args.abortar else None)
        elif args.action == "integrar":
            result = integrate(args.root, args.pedido, db)
        elif args.action == "linea":
            if args.op == "abrir":
                if not args.pm or not args.repo:
                    raise ValueError("linea abrir requiere --pm y --repo")
                result = open_line(args.root, args.linea, args.pm, args.repo)
            else:
                result = sync_line(args.root, args.linea)
        elif args.action == "registrar-pr":
            fn = lambda pedido: register_pr(args.root, pedido, args.pr, args.sha, via_linea=bool(args.linea),
                                             sin_rojo=args.sin_rojo)
            result = each(fn) if args.linea else fn(args.pedido)
        elif args.action == "registrar-preview":
            if args.preparar:
                fn = lambda pedido: prepare_preview(args.root, pedido, args.pr, args.puerto,
                                                     args.directorio, args.sha, args.rama_pr)
            else:
                fn = lambda pedido: register_preview(args.root, pedido, args.pr, args.pid, args.puerto,
                                                     args.directorio, args.sha, args.rama_pr)
            result = each(fn) if args.linea else fn(args.pedido)
        elif args.action == "mergear":
            result = mergear(args.root, args.pedido, args.pr, db, args.candados_ok, sin_rojo=args.sin_rojo)
        elif args.action == "preview":
            result = preview(args.root, args.pedido, args.pr, args.espera)
        elif args.action == "detener-preview":
            result = stop_preview(args.root, args.pid, args.puerto, args.motivo, args.por)
        elif args.action == "descartar":
            result = descartar(args.root, args.pedido, args.motivo, db)
        elif args.sin_merge:
            if not args.pedido or not args.reporte or args.integrado:
                raise ValueError("--sin-merge exige --pedido y --reporte, y no lleva --integrado")
            result = close_sin_merge(args.root, args.pedido, args.reporte, db)
        elif not args.integrado:
            raise ValueError("cerrar exige --integrado (o --sin-merge para Lane «solo lectura»)")
        elif args.linea:
            result = close_line(args.root, args.linea, args.integrado, db, args.sincronizar)
        else:
            result = close(args.root, args.pedido, args.integrado, db, args.sincronizar)
    except (ValueError, OSError, KeyError) as exc:
        ap.exit(2, f"error: {exc}\nNo retires manualmente la entrega. "
                   f"Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail).\n")
    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
