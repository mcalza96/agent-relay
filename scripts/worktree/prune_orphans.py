#!/usr/bin/env python3
"""Retiro único de worktrees huérfanos y con rama ajena (M-2124).

Mantenimiento, no pasa por el gate. Por defecto corre en seco: solo lista cada
candidato con su motivo. `--ejecutar` respalda la lista y los marcadores antes
de retirar con `--force`; sin OK del PO no se corre contra el repo real.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from core.worktree_marker import MARKER, gitdir  # noqa: E402
from worktree.state import git, unlock_tolerante  # noqa: E402


def _porcelana(project: str) -> list[tuple[str, str | None]]:
    """Bloques (directorio, ref) de `git worktree list --porcelain`."""
    bloques, directorio, ref = [], None, None
    for linea in git(project, "worktree", "list", "--porcelain").splitlines() + [""]:
        if linea.startswith("worktree "):
            if directorio is not None:
                bloques.append((directorio, ref))
            directorio, ref = linea[len("worktree "):], None
        elif linea.startswith("branch "):
            ref = linea[len("branch "):]
    if directorio is not None:
        bloques.append((directorio, ref))
    return bloques


def _motivo(project: str, directory: str, ref: str | None) -> str | None:
    """Motivo de retiro, o None si el worktree es propio y su ref existe."""
    if not ref or Path(directory).resolve() == Path(project).resolve():
        return None
    if subprocess.run(["git", "-C", project, "show-ref", "--verify", "--quiet", ref],
                      capture_output=True).returncode:
        return f"HEAD en ref inexistente {ref}"
    gd = gitdir(directory)
    marker = gd / MARKER if gd else None
    if marker and marker.is_file():
        try:
            esperada = json.loads(marker.read_text()).get("branch")
        except (OSError, ValueError):
            esperada = None
        actual = ref[len("refs/heads/"):] if ref.startswith("refs/heads/") else ref
        if esperada and esperada != actual:
            return f"rama ajena {actual} (marcador: {esperada})"
    return None


def _respaldar(project: str, candidatos: list, destino: str | None = None) -> Path:
    """Guarda la lista porcelana y el contenido de cada marcador antes de retirar."""
    destino = Path(destino) if destino else (
        Path(project) / ".git" / f"scrum-prune-{datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%SZ')}")
    if destino.exists():
        raise ValueError(f"el respaldo ya existe: {destino}")
    destino.mkdir(parents=True)
    (destino / "worktree-list.txt").write_text(git(project, "worktree", "list", "--porcelain"))
    marcadores = {}
    for directory, _, _ in candidatos:
        gd = gitdir(directory)
        marker = gd / MARKER if gd else None
        marcadores[directory] = json.loads(marker.read_text()) if marker and marker.is_file() else None
    (destino / "marcadores.json").write_text(json.dumps(marcadores, ensure_ascii=False, indent=2) + "\n")
    return destino


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", help="checkout principal de la aplicación")
    parser.add_argument("--ejecutar", action="store_true", help="retira de verdad (por defecto solo lista)")
    parser.add_argument("--respaldo", help="ruta del respaldo (por defecto .git/scrum-prune-<fecha>)")
    args = parser.parse_args(argv)
    candidatos = []
    for directory, ref in _porcelana(args.project):
        if motivo := _motivo(args.project, directory, ref):
            candidatos.append((directory, ref, motivo))
            print(f"{'retirar' if args.ejecutar else 'seco'} {directory}: {motivo}")
    if not candidatos:
        print("sin huérfanos ni ramas ajenas")
    if not args.ejecutar or not candidatos:
        return 0
    print(f"respaldo: {_respaldar(args.project, candidatos, args.respaldo)}")
    for directory, _, _ in candidatos:
        unlock_tolerante(args.project, directory)
        git(args.project, "worktree", "remove", "--force", directory)
        print(f"retirado: {directory}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
