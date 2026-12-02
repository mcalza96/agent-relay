"""GATE-TIBIO: worktree del gate reutilizable, por proyecto y por ranura.

Dueño 2026-12-02: cada gate clonaba `[estado].dependencias` (en costos,
`node_modules`) a un worktree nuevo: decenas de miles de archivos por gate y
`fseventsd` sobre 150 % de CPU. Enlazarlas no sirve (Turbopack rechaza un
enlace que sale de la raíz del proyecto). La raíz: el worktree persiste entre
gates; cada gate hace `checkout -f` al SHA y `git clean -ffdx`, y la limpieza
excluye solo las dependencias cuyo origen no cambió desde que se clonaron.
El árbol que se prueba es el mismo: todo archivo versionado o sin versionar
se repone o se borra; lo único que sobrevive es la copia de las dependencias.

Solo aplica con `[estado].dependencias` declarado. Sin ranura libre o si git
falla, `tomar` rinde None y el gate sigue por el temporal de siempre.
"""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
import shutil
import subprocess
from pathlib import Path

RANURAS = 4  # una por gate simultáneo del proyecto; más allá, temporal


def _git(directorio: str, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["git", "-C", directorio, *args], capture_output=True, text=True)


def raiz(project: str) -> Path:
    """Junto a los worktrees de los devs (`.scrum-worktrees/<proyecto>`)."""
    return Path(project).parent / ".scrum-worktrees" / Path(project).name / ".gate-tibio"


def sello(origen: Path) -> int:
    """Cambia cuando se reinstala la dependencia: mtime del directorio y de sus hijos directos."""
    try:
        return max([origen.stat().st_mtime_ns] + [h.stat(follow_symlinks=False).st_mtime_ns for h in os.scandir(origen)])
    except OSError:
        return -1


def _registrado(project: str, wt: str) -> bool:
    if not os.path.isdir(wt):
        return False
    propio = _git(wt, "rev-parse", "--path-format=absolute", "--git-common-dir").stdout.strip()
    comun = _git(project, "rev-parse", "--path-format=absolute", "--git-common-dir").stdout.strip()
    return bool(propio) and os.path.realpath(propio) == os.path.realpath(comun)


def _preparar(project: str, wt: str, tip: str, deps, sellos: dict) -> bool:
    """Deja `wt` limpio en `tip`; conserva solo las dependencias con el mismo sello."""
    if not _registrado(project, wt):
        shutil.rmtree(wt, ignore_errors=True)
        _git(project, "worktree", "prune")
        sellos.clear()
        return _git(project, "worktree", "add", "--detach", wt, tip).returncode == 0
    if _git(wt, "checkout", "-q", "--detach", "-f", tip).returncode:
        return False
    vigentes = [r for r in deps if sellos.get(r) == sello(Path(project) / r)]
    for r in list(sellos):
        if r not in vigentes: sellos.pop(r)
    excluir = [a for r in vigentes for a in ("-e", "/" + r.strip("/"))]
    if _git(wt, "clean", "-ffdxq", *excluir).returncode:
        return False
    return not _git(wt, "status", "--porcelain").stdout.strip()


@contextlib.contextmanager
def tomar(project: str, tip: str, deps):
    """Rinde la ruta de un worktree limpio en `tip`, o None (sin ranura o git falló)."""
    if not deps:
        yield None
        return
    base = raiz(project)
    try:
        base.mkdir(parents=True, exist_ok=True)
    except OSError:
        yield None
        return
    for i in range(RANURAS):
        fd = os.open(base / f"{i}.lock", os.O_CREAT | os.O_RDWR, 0o644)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            os.close(fd)
            continue
        try:
            wt, ruta_sellos = str(base / str(i)), base / f"{i}.sellos.json"
            try:
                sellos = json.loads(ruta_sellos.read_text())
            except (OSError, ValueError):
                sellos = {}
            if not _preparar(project, wt, tip, deps, sellos):
                ruta_sellos.unlink(missing_ok=True)
                yield None
                return
            # Se sella antes de clonar: si el origen cambia durante la corrida,
            # el próximo gate verá otro sello y volverá a clonar.
            ruta_sellos.write_text(json.dumps({**sellos, **{r: sello(Path(project) / r) for r in deps}}))
            yield wt
            return
        finally:
            fcntl.flock(fd, fcntl.LOCK_UN)
            os.close(fd)
    yield None
