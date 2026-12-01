"""Despliegue alojado (Vercel, Netlify…) visto desde GitHub, sin credenciales del proveedor.

Dos preguntas, un solo lugar:

- `estado(repo, sha)`: ¿el commit integrado llegó a desplegarse? Lee los statuses
  del commit. Un «rate limited» o «quota» es `bloqueado_cupo`: el merge está en
  main pero el sitio no lo tiene. Antes nadie lo veía y el PO cerraba igual.
- `cupo(repo)`: ¿cuántos despliegues van en las últimas 24 h? Con
  AGENT_RELAY_TOPE_DESPLIEGUES (p. ej. 100) marca `cerca` desde el 80 %: el PM
  junta entregas en la línea en vez de hacer un push por pedido.

Un repo sin despliegue alojado responde `sin_estado` / 0 y nada cambia.
"""
import argparse
from datetime import datetime, timedelta, timezone
import json
import os
import sys

import worktree.pr_watch as pr_watch

PALABRAS_CUPO = ("rate limit", "rate-limit", "quota", "cuota", "limit exceeded")
UMBRAL_CERCA = 0.8


def _repo(project: str) -> str:
    return pr_watch._gh(project, "repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner").strip()


def clasificar(statuses: list[dict]) -> dict:
    """Puro. GitHub entrega los statuses del más nuevo al más viejo; manda el último de cada contexto."""
    ultimos: dict[str, dict] = {}
    for s in statuses:
        ultimos.setdefault(s.get("context") or "", s)
    if not ultimos:
        return {"estado": "sin_estado"}
    vistos = list(ultimos.values())
    for s in vistos:
        if s.get("state") in ("failure", "error"):
            desc = s.get("description") or ""
            cupo = any(p in desc.lower() for p in PALABRAS_CUPO)
            return {"estado": "bloqueado_cupo" if cupo else "fallido",
                    "contexto": s.get("context"), "detalle": desc}
    if any(s.get("state") == "pending" for s in vistos):
        return {"estado": "pendiente"}
    return {"estado": "desplegado"}


def contar(deployments: list[dict], ahora: datetime, horas: int = 24) -> int:
    """Puro: despliegues creados en la ventana (ahora − horas, ahora]."""
    desde = ahora - timedelta(hours=horas)
    n = 0
    for d in deployments:
        try:
            creado = datetime.fromisoformat(str(d["created_at"]).replace("Z", "+00:00"))
        except (KeyError, ValueError):
            continue
        if desde < creado <= ahora:
            n += 1
    return n


def evaluar_cupo(usados: int, tope: int | None) -> dict:
    """Puro."""
    if not tope:
        return {"ultimas_24h": usados, "tope": None, "cerca": False}
    return {"ultimas_24h": usados, "tope": tope, "cerca": usados >= tope * UMBRAL_CERCA}


def _tope() -> int | None:
    valor = os.environ.get("AGENT_RELAY_TOPE_DESPLIEGUES", "").strip()
    return int(valor) if valor.isdigit() and int(valor) > 0 else None


def estado(project: str, sha: str) -> dict:
    try:
        datos = json.loads(pr_watch._gh(project, "api", f"repos/{_repo(project)}/commits/{sha}/statuses"))
    except (ValueError, OSError) as exc:
        return {"estado": "desconocido", "detalle": str(exc)}
    return {"sha": sha, **clasificar(datos)}


def cupo(project: str, ahora: datetime | None = None) -> dict:
    try:
        datos = json.loads(pr_watch._gh(project, "api", f"repos/{_repo(project)}/deployments?per_page=100"))
    except (ValueError, OSError) as exc:
        return {"ultimas_24h": None, "tope": _tope(), "cerca": False, "detalle": str(exc)}
    return evaluar_cupo(contar(datos, ahora or datetime.now(timezone.utc)), _tope())


def aviso(resultado: dict) -> str | None:
    """Texto para stderr cuando el PO o el PM tienen que actuar; None si no hay nada que decir."""
    e = resultado.get("estado")
    if e == "bloqueado_cupo":
        return (f"ALERTA: integrado sin desplegar — {resultado.get('contexto')}: {str(resultado.get('detalle')).rstrip('.')}. "
                "Producción no tiene este commit; avisa al dueño y no lo des por cerrado en el sitio.")
    if e == "fallido":
        return f"ALERTA: el despliegue falló — {resultado.get('contexto')}: {resultado.get('detalle')}."
    if e == "pendiente":
        return "Despliegue pendiente: confírmalo con despliegue.py estado antes de anunciar el cierre."
    if resultado.get("cerca"):
        return (f"Cupo de despliegues: {resultado['ultimas_24h']}/{resultado['tope']} en 24 h. "
                "Junta entregas en la línea en vez de un push por pedido.")
    return None


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="accion", required=True)
    p = sub.add_parser("estado", help="¿el commit llegó a desplegarse?")
    p.add_argument("repo")
    p.add_argument("sha")
    p = sub.add_parser("cupo", help="despliegues de las últimas 24 h")
    p.add_argument("repo")
    args = ap.parse_args(argv)
    resultado = estado(args.repo, args.sha) if args.accion == "estado" else cupo(args.repo)
    texto = aviso(resultado)
    if texto:
        print(texto, file=sys.stderr)
    print(json.dumps(resultado, ensure_ascii=False))
    return 1 if resultado.get("estado") in ("bloqueado_cupo", "fallido") else 0


if __name__ == "__main__":
    sys.exit(main())
