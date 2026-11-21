"""Aprobaciones explícitas del HEAD que se autoriza a integrar."""
from __future__ import annotations

from datetime import datetime, timezone
import json
from pathlib import Path
import re
import tomllib

_SHA = re.compile(r"^[0-9a-f]{40}$")


def politica(project: str) -> str:
    config = Path(project) / ".scrum.toml"
    valores = tomllib.loads(config.read_text(encoding="utf-8")) if config.is_file() else {}
    quien = valores.get("merge_autoriza", "dueño")
    if quien not in ("tecnica", "dueño"):
        raise ValueError('.scrum.toml: merge_autoriza debe ser "tecnica" o "dueño"')
    return quien


def aprobar(root: str, pr: int, sha: str, por: str, nota: str | None = None) -> dict:
    if not _SHA.fullmatch(sha):
        raise ValueError("--sha debe ser un SHA completo de 40 caracteres hexadecimales")
    if por not in ("claude", "dueño"):
        raise ValueError("--por debe ser claude o dueño")
    import inbox
    from gestion import raiz_gestion
    proyectos = {e["project"] for e in inbox.launch_records(root) if e.get("project")}
    if len(proyectos) != 1:
        raise ValueError(f"aprobar: el buzón no apunta a un único proyecto ({len(proyectos)})")
    project = proyectos.pop()
    gestion = Path(raiz_gestion(project)) / ".sesiones"
    gestion.mkdir(parents=True, exist_ok=True)
    fila = {"pr": pr, "sha": sha, "por": por,
            "fecha": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    if nota:
        fila["nota"] = nota
    with (gestion / "aprobaciones.jsonl").open("a", encoding="utf-8") as archivo:
        archivo.write(json.dumps(fila, ensure_ascii=False) + "\n")
    return fila


def exigir(project: str, root: str, pr: int, sha: str) -> None:
    quien = politica(project)
    requeridos = {"dueño"} if quien == "dueño" else {"claude", "dueño"}
    from gestion import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    if ruta.is_file():
        for linea in ruta.read_text(encoding="utf-8").splitlines():
            try:
                fila = json.loads(linea)
            except json.JSONDecodeError:
                continue
            if fila.get("pr") == pr and fila.get("sha") == sha and fila.get("por") in requeridos:
                return
    permitidos = "claude|dueño" if quien == "tecnica" else "dueño"
    raise ValueError(f"falta aprobación {quien} para PR #{pr} sobre HEAD {sha}; registra con: "
                     f"dev_worktree.py aprobar {root} --pr {pr} --sha {sha} --por <{permitidos}>")
