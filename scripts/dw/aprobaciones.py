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


def _patch_id(project: str, sha: str) -> str | None:
    """`git diff <merge-base(origin/main, sha)> sha | git patch-id --stable`.

    None si no hay repo, no existe `origin/main` o el SHA no es consultable: en
    ese caso no hay equivalencia que reclamar y `exigir` sigue como siempre.
    """
    if not (Path(project) / ".git").exists() or not _SHA.fullmatch(sha):
        return None
    import subprocess
    from .nucleo import git
    try:
        base = git(project, "merge-base", "origin/main", sha)
        diff = git(project, "diff", base, sha)
    except (ValueError, OSError):
        return None
    if not diff:
        return None
    try:
        resultado = subprocess.run(["git", "patch-id", "--stable"], input=diff,
                                   capture_output=True, text=True)
    except OSError:
        return None
    if resultado.returncode or not resultado.stdout.strip():
        return None
    return resultado.stdout.split()[0]


def exigir(project: str, root: str, pr: int, sha: str) -> list[dict]:
    requeridas = set(politica(project))
    from gestion import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    filas = []
    if ruta.is_file():
        for linea in ruta.read_text(encoding="utf-8").splitlines():
            try:
                fila = json.loads(linea)
            except json.JSONDecodeError:
                continue
            if fila.get("pr") == pr and fila.get("por") in requeridas:
                filas.append(fila)

    exactas = {f["por"]: dict(f) for f in filas if f.get("sha") == sha}
    usadas = list(exactas.values())
    heredadas = []
    pendientes_por_rol = sorted(requeridas - set(exactas))

    # Un delta idéntico contra el merge-base es la MISMA aprobación, aunque la
    # sincronización haya cambiado el head. Solo cubre el rol firmado (po no
    # cubre técnica ni al revés) y no escribe filas nuevas: se recalcula de git.
    if pendientes_por_rol:
        propio = _patch_id(project, sha)
        if propio is not None:
            for rol in pendientes_por_rol:
                for fila in filas:
                    origen = fila.get("sha")
                    if fila.get("por") != rol or origen == sha or not _SHA.fullmatch(origen or ""):
                        continue
                    if _patch_id(project, origen) == propio:
                        usada = dict(fila)
                        usada["heredada"] = f"heredada de {origen[:12]} (patch-id igual)"
                        usadas.append(usada)
                        heredadas.append(usada)
                        break

    pendientes = sorted(requeridas - {f["por"] for f in usadas})
    if pendientes:
        detalle = ""
        if heredadas:
            detalle = "; " + "; ".join(sorted({h["heredada"] for h in heredadas}))
        raise ValueError(f"faltan aprobaciones {', '.join(pendientes)} para PR #{pr} sobre HEAD {sha}; "
                         f"registra con: dev_worktree.py aprobar {root} --pr {pr} --sha {sha}{detalle}")
    if heredadas:
        print("; ".join(sorted({h["heredada"] for h in heredadas})))
    return usadas
