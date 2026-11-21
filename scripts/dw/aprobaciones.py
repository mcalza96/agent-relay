"""Registro único de firmas que autorizan integrar un head exacto."""
from __future__ import annotations

from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import tomllib

_SHA = re.compile(r"^[0-9a-f]{40}$")
_FIRMAS = {"po": "PO", "tecnica": "claude"}


def politica(project: str) -> list[str]:
    path = Path(project) / ".scrum.toml"
    config = tomllib.loads(path.read_text(encoding="utf-8")) if path.is_file() else {}
    firmas = config.get("merge_autoriza", ["po"])
    if (not isinstance(firmas, list) or not firmas or
            any(not isinstance(f, str) or f not in _FIRMAS for f in firmas) or
            len(set(firmas)) != len(firmas)):
        raise ValueError('.scrum.toml: merge_autoriza debe ser una lista no vacía de "po" y/o "tecnica"')
    return firmas


def _identidad() -> str:
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    for firma, identidad in _FIRMAS.items():
        if buzon == identidad:
            return firma
    raise ValueError("sin identidad válida en AGENT_RELAY_BUZON (PO o claude)")


def aprobar(root: str, pr: int, sha: str, nota: str | None = None) -> dict:
    if not isinstance(pr, int) or pr < 1:
        raise ValueError("--pr debe ser entero positivo")
    if not _SHA.fullmatch(sha):
        raise ValueError("--sha debe ser un SHA completo de 40 caracteres hexadecimales")
    por = _identidad()
    import inbox
    from gestion import raiz_gestion
    proyectos = {e["project"] for e in inbox.launch_records(root) if e.get("project")}
    if len(proyectos) != 1:
        raise ValueError(f"aprobar: el buzón no apunta a un único proyecto ({len(proyectos)})")
    project = proyectos.pop()
    if por not in politica(project):
        raise ValueError(f"firma {por} no exigida por merge_autoriza")
    path = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    fila = {"pr": pr, "sha": sha, "por": por,
            "fecha": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    if nota:
        fila["nota"] = nota
    with path.open("a", encoding="utf-8") as archivo:
        archivo.write(json.dumps(fila, ensure_ascii=False) + "\n")
    return fila


def exigir(project: str, root: str, pr: int, sha: str) -> None:
    requeridas = set(politica(project))
    from gestion import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    obtenidas = set()
    if ruta.is_file():
        for linea in ruta.read_text(encoding="utf-8").splitlines():
            try:
                fila = json.loads(linea)
            except json.JSONDecodeError:
                continue
            if fila.get("pr") == pr and fila.get("sha") == sha and fila.get("por") in requeridas:
                obtenidas.add(fila["por"])
    faltan = sorted(requeridas - obtenidas)
    if faltan:
        raise ValueError(f"faltan aprobaciones {', '.join(faltan)} para PR #{pr} sobre HEAD {sha}; "
                         f"registra con: dev_worktree.py aprobar {root} --pr {pr} --sha {sha}")
