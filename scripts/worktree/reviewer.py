"""Revisor one-shot: un dev de una vuelta que lee el head exacto y solo escribe su veredicto.

Punto único de la política del revisor (REVISOR-UNA-VUELTA). No decide: entrega un
JSON fail-closed y avisa al que decide (PM o PO). Todo lo que necesita venir de
config viene de `roles`; aquí no se nombra ningún harness ni modelo.

Disparadores (sin turno de LLM de por medio):
  * `pm`: `worktree.delivery.completar` deja el pedido `delivered`;
  * `po`: `worktree.register` registra la PR y pasa la prefirma.

El grupo A/B se decide con un hash estable del pedido contra `fraccion`; el
mismo grupo se anota en el recibo para que `observe.pulse` pueda medir sin
recalcularlo.
"""
from __future__ import annotations

import datetime
import glob
import hashlib
import json
import os
from pathlib import Path
import re
import sys

import core.roles as roles
from core import paths as _paths
from core.paths import queue_dir as qdir_of  # R7: el literal de la cola vive en core

TIPOS = {"pm": "revisor_pm", "po": "revisor_po"}
PATRULLA = "patrulla"
_PERFIL_LECTURA = "solo_lectura"  # nombre del perfil del puerto, no del harness
_PLANTILLA_CAZA = "templates/PATROL.md"
GRUPO_REVISOR = "revisor"
GRUPO_HOY = "hoy"
DEVUELVE = "devuelvo"
FIRMO = "firmo"
MOTIVO_INCOMPLETO = "revisión incompleta"
_REVISIONES = ".revisiones"
_PLANTILLA = "templates/REVISOR.md"


# --- configuración y grupo -------------------------------------------------

def config(base=None) -> dict:
    """`[revisor]` validado en `roles`: sin sección, apagado y fracción 0."""
    return roles.revisor(base)


def _en_grupo(pedido: str, cfg: dict) -> bool:
    """Hash estable: el mismo pedido cae siempre en el mismo lado del corte."""
    if not cfg["activo"] or cfg["fraccion"] <= 0:
        return False
    if cfg["fraccion"] >= 1:
        return True
    valor = int.from_bytes(hashlib.sha256(str(pedido).encode()).digest()[:8], "big")
    return valor / 2 ** 64 < cfg["fraccion"]


def grupo(pedido: str, base=None) -> str:
    """Etiqueta del grupo del pedido (`revisor` o `hoy`), estable entre corridas."""
    return GRUPO_REVISOR if _en_grupo(pedido, config(base)) else GRUPO_HOY


def debe_revisar(pedido: str, base=None) -> bool:
    """¿Le toca revisión a este pedido?"""
    return grupo(pedido, base) == GRUPO_REVISOR


def lanzamiento(tipo: str, base=None) -> tuple[str | None, str | None]:
    """(harness, modelo) del rol del revisor; lo decide la config, no el código."""
    if tipo not in TIPOS:
        raise ValueError(f"revisor: tipo desconocido {tipo!r}; usa {sorted(TIPOS)}")
    return roles.harness_modelo(TIPOS[tipo], base)


# --- contexto inicial (nada de conversación del PM) ------------------------

def ruta_veredicto(gestion: str, pedido: str, sha: str) -> Path:
    """`<gestion>/inbox/.revisiones/<pedido>@<sha>.json`."""
    return Path(gestion) / "inbox" / _REVISIONES / f"{pedido}@{sha}.json"


def _uno(gestion: str, patron: str) -> str:
    hallados = sorted(glob.glob(os.path.join(gestion, patron)))
    return Path(hallados[0]).read_text(encoding="utf-8") if hallados else ""


def criterios_del_ticket(texto: str) -> list[dict]:
    """Criterios numerados `C1..` de la sección `## Criterios`; ids canónicos."""
    partes = re.split(r"^##\s+Criterios\s*$", texto, maxsplit=1, flags=re.M)
    if len(partes) < 2:
        return []
    cuerpo = re.split(r"^##\s+", partes[1], maxsplit=1, flags=re.M)[0]
    out = []
    for linea in cuerpo.splitlines():
        if re.match(r"^\s*[-*]\s+", linea):
            out.append({"id": f"C{len(out) + 1}", "texto": linea.strip()[2:].strip()})
    # Criterios re-declarados en el cuerpo («**Criterio 1 nuevo:** …») también
    # cuentan: el dueño puede sustituir un criterio sin reescribir la sección.
    for linea in texto.splitlines():
        m = re.match(r"^\s*(?:[-*]\s+)?\*\*Criterio\s+\d+[^:]*:\*\*\s*(.+)$", linea)
        if m:
            out.append({"id": f"C{len(out) + 1}", "texto": m.group(1).strip()})
    return out


def _diff(proyecto: str, base: str, sha: str) -> str:
    from worktree.state import git
    if not (proyecto and base and sha):
        return ""
    try:
        return git(proyecto, "diff", "--unified=3", f"{base}...{sha}", "--")
    except Exception:
        return ""


def armar_prompt(gestion: str, pedido: str, sha: str, *, tipo: str = "pm",
                 base: str = "", proyecto: str = "", ticket: str = "",
                 reporte: str = "", diff: str = "", ancla: str = "",
                 prefirma: dict | None = None, criterios: list | None = None,
                 destino: str = "") -> str:
    """Prompt desde `templates/REVISOR.md`: ticket, reporte, diff y ancla; nada más."""
    texto = (_paths.ruta(_PLANTILLA)).read_text(encoding="utf-8")
    ticket = ticket or _uno(gestion, f"epic-*/tickets/{pedido}.md")
    reporte = reporte or _uno(gestion, f"epic-*/reports/{pedido}.md")
    diff = diff or _diff(proyecto, base, sha)
    if not ancla:
        try:
            import turn
            ancla = turn.ancla_texto(proyecto)
        except Exception:
            ancla = ""
    if criterios is None:
        criterios = criterios_del_ticket(ticket)
    ids = "\n".join(f"- {c['id']}: {c['texto']}" for c in criterios) or "(sin criterios)"
    reemplazos = {
        "{{pedido}}": pedido, "{{sha}}": sha, "{{base}}": base or "(base del recibo)",
        "{{tipo}}": tipo, "{{destino}}": destino or "el que decide",
        "{{ticket}}": ticket or "(sin ticket)", "{{reporte}}": reporte or "(sin reporte)",
        "{{diff}}": diff or "(sin diff)", "{{ancla}}": ancla or "(sin ancla)",
        "{{criterios}}": ids,
        "{{prefirma}}": json.dumps(prefirma or {}, ensure_ascii=False, indent=2),
        "{{veredicto}}": str(ruta_veredicto(gestion, pedido, sha)),
    }
    for clave, valor in reemplazos.items():
        texto = texto.replace(clave, valor)
    return texto


# --- veredicto fail-closed -------------------------------------------------

def _incompleto(gestion: str, pedido: str, sha: str, detalle: str) -> dict:
    return {"veredicto": DEVUELVE, "sha": sha, "criterios": [], "hallazgos": [],
            "leido": [], "motivo": MOTIVO_INCOMPLETO, "detalle": detalle,
            "ruta": str(ruta_veredicto(gestion, pedido, sha))}


def leer_veredicto(gestion: str, pedido: str, sha: str, criterios=(), *,
                   ruta: str | None = None) -> dict:
    """Verdicto normalizado. Ausente, inválido, sha ajeno o criterio faltante => devuelvo."""
    path = Path(ruta) if ruta else ruta_veredicto(gestion, pedido, sha)
    if not path.is_file():
        return _incompleto(gestion, pedido, sha, "veredicto ausente")
    try:
        datos = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return _incompleto(gestion, pedido, sha, "JSON inválido")
    if not isinstance(datos, dict):
        return _incompleto(gestion, pedido, sha, "JSON inválido")
    if datos.get("sha") != sha:
        return _incompleto(gestion, pedido, sha, "sha distinto del head")
    esperados = [c["id"] if isinstance(c, dict) else c for c in criterios]
    escritos = {c.get("id") for c in datos.get("criterios", ()) if isinstance(c, dict)}
    falta = [c for c in esperados if c not in escritos]
    if falta:
        return _incompleto(gestion, pedido, sha, "criterio faltante: " + ", ".join(falta))
    if datos.get("veredicto") not in (FIRMO, DEVUELVE):
        return _incompleto(gestion, pedido, sha, "veredicto inválido")
    datos = dict(datos)
    datos["motivo"] = (None if datos["veredicto"] == FIRMO
                       else datos.get("motivo") or "devuelto por el revisor")
    datos["detalle"] = None
    datos["ruta"] = str(path)
    return datos


def resumen(veredicto: dict) -> str:
    if veredicto.get("detalle"):
        return f"{MOTIVO_INCOMPLETO}: {veredicto['detalle']}"
    fallos = veredicto.get("hallazgos") or []
    return "; ".join(str(f.get("problema", "")) for f in fallos[:3]) or "sin hallazgos"


def destino_de(root: str, tipo: str, pedido: str) -> str:
    """A quién va el veredicto: PO para la PR, PM dueño del pedido para la entrega."""
    if tipo == "po":
        return roles.po(root)
    if tipo == "pm":
        try:
            import core.records as _rec
            for entrada in _rec.launch_records(root):
                if entrada.get("id") == pedido or entrada.get("ticket") == pedido:
                    if entrada.get("pm"):
                        return entrada["pm"]
        except Exception:
            pass
    return roles.po(root)


def avisar(root: str, tipo: str, pedido: str, sha: str, veredicto: dict) -> str | None:
    """`[encargo]` con `{clase:veredicto}` al que decide; una sola vez por (tipo, pedido, sha)."""
    import messaging.mailbox as inbox
    token = f"[revision:{tipo}:{pedido}@{sha}]"
    try:
        import worktree.pr_watch as pr_watch
        if pr_watch.already_delivered(Path(root), token):
            return None
    except Exception:
        pass
    texto = (f"[encargo] {token} revisor {tipo} de {pedido}@{sha[:12]}: "
             f"{veredicto['veredicto']} — {resumen(veredicto)}. "
             f"Veredicto en {veredicto.get('ruta') or ruta_veredicto(root, pedido, sha)} "
             "{clase:veredicto}")
    return inbox.send(root, destino_de(root, tipo, pedido), f"revisor-{pedido}", texto)


def veredicto_de(root: str, tipo: str, pedido: str, sha: str, criterios=(),
                 ruta: str | None = None, *, avisar_ya: bool = True) -> dict:
    """Lectura fail-closed + aviso al que decide (el revisor nunca aprueba ni mergea)."""
    v = leer_veredicto(root, pedido, sha, criterios, ruta=ruta)
    if avisar_ya:
        avisar(root, tipo, pedido, sha, v)
    return v


# --- lanzamiento del dev de una vuelta ------------------------------------

def _escribir_prompt(root: str, id_pedido: str, texto: str) -> str:
    qdir = os.path.join(qdir_of(root), "prompts-auto")
    os.makedirs(qdir, exist_ok=True)
    ruta = os.path.join(qdir, id_pedido + ".md")
    Path(ruta).write_text(texto, encoding="utf-8")
    return ruta


def _encolar(root: str, id_pedido: str, data: dict) -> str | None:
    """Escritura única de la cola: un pedido por id, sin sobrescribir el anterior."""
    from worktree.transition import transicionar
    from messaging.launch_queue import write_request

    path = os.path.join(qdir_of(root), id_pedido + ".json")
    if os.path.exists(path):
        return None  # un veredicto por (pedido, sha, tipo)
    write_request(path, data)
    transicionar(root, id_pedido, "encolado", **{k: v for k, v in data.items() if k != "id"})
    return id_pedido


def lanzar(root: str, tipo: str, pedido: str, sha: str, *, proyecto: str = "",
           base: str = "", ticket: str = "", reporte: str = "",
           prefirma: dict | None = None, destino: str = "") -> str | None:
    """Encola un revisor en la cola de siempre, con su harness/modelo y cupo compartido."""
    harness, modelo = lanzamiento(tipo, proyecto or root)
    if not harness or not debe_revisar(pedido, proyecto or root):
        return None
    destino = destino or destino_de(root, tipo, pedido)
    id_pedido = f"revisor-{tipo}-{pedido}-{sha[:8]}"
    prompt = armar_prompt(root, pedido, sha, tipo=tipo, base=base, proyecto=proyecto,
                          ticket=ticket, reporte=reporte, prefirma=prefirma,
                          destino=destino)
    ruta_prompt = _escribir_prompt(root, id_pedido, prompt)
    data = {"id": id_pedido, "ticket": pedido, "pm": destino, "from": "revisor",
            "created": datetime.datetime.now().astimezone().isoformat(),
            "status": "pending", "retry": False, "project": proyecto,
            "harness": harness, "modelo": modelo, "rol": "revisor",
            "buzon": f"revisor-{pedido}", "sha": sha, "base": base,
            "revision": tipo, "grupo": grupo(pedido, proyecto or root),
            "prompt": ruta_prompt,
            "expected": str(ruta_veredicto(root, pedido, sha))}
    return _encolar(root, id_pedido, data)


def armar_prompt_patrulla(id_pedido: str, evidencias: str, *, recorte: str = "",
                          expected: str = "", destino: str = "") -> str:
    """Prompt de caza desde `templates/PATROL.md`; solo datos del delta."""
    texto = (_paths.ruta(_PLANTILLA_CAZA)).read_text(encoding="utf-8")
    reemplazos = {
        "{{id}}": id_pedido, "{{evidencias}}": evidencias or "(sin evidencias)",
        "{{recorte}}": recorte or "", "{{expected}}": str(expected),
        "{{destino}}": destino or roles.po(),
    }
    for clave, valor in reemplazos.items():
        texto = texto.replace(clave, valor)
    return texto


def lanzar_patrulla(root: str, id_pedido: str, evidencias: str, *, expected: str,
                    sha: str = "", base: str = "", proyecto: str = "",
                    recorte: str = "", destino: str = "") -> str | None:
    """Sesión efímera de caza: harness/modelo de `[roles.patrulla]` y perfil de solo lectura.

    Punto público de entrada para el barrido; el worktree lo prepara el launcher
    como revisor (bloqueado) y el adaptador hace cumplir los permisos.
    """
    harness, modelo = roles.harness_modelo(PATRULLA, proyecto or root)
    if not harness:
        raise ValueError("patrulla: [roles.patrulla].harness no declarado")
    destino = destino or roles.po(root)
    prompt = armar_prompt_patrulla(id_pedido, evidencias, recorte=recorte,
                                   expected=expected, destino=destino)
    ruta_prompt = _escribir_prompt(root, id_pedido, prompt)
    data = {"id": id_pedido, "ticket": id_pedido, "pm": destino, "from": "caza",
            "created": datetime.datetime.now().astimezone().isoformat(),
            "status": "pending", "retry": False, "project": proyecto,
            "harness": harness, "modelo": modelo, "rol": "revisor",
            "perfil": _PERFIL_LECTURA, "buzon": f"caza-{id_pedido}",
            "sha": sha, "base": base, "expected": str(expected), "prompt": ruta_prompt}
    return _encolar(root, id_pedido, data)


def preparar(root: str, entry: dict) -> dict:
    """Worktree de solo lectura en el head exacto; la ficha dice `rol: revisor`."""
    from worktree.state import MARKER, _binding, _gitdir, _location, git, metadata

    sha = entry["sha"]
    project = _binding(root, entry["project"])
    directory, branch = _location(project, entry["id"])
    actual = metadata(directory) if Path(directory).exists() else None
    if actual and actual.get("sha") == sha:
        return actual
    if actual:
        raise ValueError("el worktree del revisor no está en el head pedido")
    git(project, "worktree", "add", "--detach", directory, sha)
    git(project, "worktree", "lock", "--reason", "revisor de solo lectura", directory)
    datos = {"id": entry["id"], "project": project, "branch": branch, "base": sha,
             "gestion": str(Path(root).resolve().parent), "directory": directory,
             "sha": sha, "rol": "revisor"}
    gd = _gitdir(directory)
    if gd is None:
        raise ValueError("sin gitdir no hay ficha de revisor")
    (gd / MARKER).write_text(json.dumps(datos, ensure_ascii=False, indent=2) + "\n",
                             encoding="utf-8")
    return datos


# --- disparadores ----------------------------------------------------------

def ruta_grupos(root: str) -> str:
    """Recibo aparte del A/B: no ensucia el recibo de entrega que el PM verifica."""
    return os.path.join(qdir_of(root), ".revisiones-grupos.txt")


def _anotar(root: str, id_pedido: str, pedido: str, tipo: str, sha: str) -> bool:
    import messaging.mailbox as inbox
    g = grupo(pedido, root)
    ruta = ruta_grupos(root)
    with inbox.launch_lock(root):
        filas = []
        if os.path.isfile(ruta):
            filas = [f for f in Path(ruta).read_text(encoding="utf-8").splitlines()
                     if f and f.split("\t", 1)[0] != pedido]
        filas.append("\t".join((pedido, g, tipo, sha, id_pedido)))
        tmp = ruta + ".tmp"
        Path(tmp).write_text("\n".join(sorted(filas)) + "\n", encoding="utf-8")
        os.replace(tmp, ruta)
    return g == GRUPO_REVISOR


def _disparar(root: str, entry: dict, tipo: str, sha: str, **opciones) -> str | None:
    """Efecto secundario: si el revisor falla, la entrega o el registro siguen."""
    pedido = entry.get("ticket") or entry["id"]
    try:
        if not _anotar(root, entry["id"], pedido, tipo, sha):
            return None
        return lanzar(root, tipo, pedido, sha, **opciones)
    except Exception as exc:
        print(f"revisor: disparo {tipo} de {pedido} omitido: {exc}", file=sys.stderr)
        return None


def disparar_pm(root: str, entry: dict, vigente: dict) -> str | None:
    """Tras `delivered`: anota el grupo y, si toca, lanza el revisor del PM."""
    return _disparar(root, entry, "pm", vigente.get("commit") or entry.get("sha", ""),
                     proyecto=entry.get("project") or "", base=entry.get("base") or "")


def disparar_po(root: str, entry: dict, data: dict, prefirma: dict | None) -> str | None:
    """Tras registrar la PR con prefirma limpia: anota el grupo y lanza el del PO."""
    return _disparar(root, entry, "po", data.get("pr_head") or "",
                     proyecto=entry.get("project") or "", base=entry.get("base") or "",
                     prefirma=prefirma, destino=entry.get("pm") or "")


def main(argv=None) -> int:
    """`veredicto <gestion> <tipo> <pedido> <sha> [criterios.json]`: lee, avisa y
    imprime el JSON. Quien decide firma o devuelve; esto nunca aprueba ni mergea.
    """
    argv = list(sys.argv[1:] if argv is None else argv)
    if len(argv) < 4 or argv[0] != "veredicto":
        print("uso: reviewer.py veredicto <gestion> <pm|po> <pedido> <sha> [criterios.json]",
              file=sys.stderr)
        return 2
    gestion, tipo, pedido, sha = argv[1:5]
    criterios = (json.loads(Path(argv[5]).read_text(encoding="utf-8"))
                 if len(argv) > 5 else [])
    v = veredicto_de(gestion, tipo, pedido, sha, criterios, avisar_ya=True)
    print(json.dumps(v, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
