#!/usr/bin/env python3
"""Firmas de fricción deterministas (épica DREAM, F2). Sin LLM.

Cada detector recibe eventos (o filas ya archivadas) y devuelve una lista de
`Firma(clase, clave, n, evidencia)`. La clave es la forma abstracta estilo AWM
(clase + clave normalizada: rutas de worktree -> `<wt>`, observación ->
`sha1(salida)[:8]` para repetición), nunca la sesión: dos sesiones con la
misma fricción producen la misma clave y se agregan.

Detectores (PLAN F2):

- `repeticion`: OpenHands StuckDetector escenario 1 (misma acción + misma
  observación, umbral 3).
- `uso_cli`: exit != 0 y salida ~ usage|unrecognized|invalid choice.
- `bloqueo_guard`: líneas de `inbox/.bloqueos.log` de la sesión que no son de
  segundo plano (el guard permite `&`: eso no es fricción).
- `relanzamiento`: mismo ticket con >1 sesión dev.
- `retrabajo_preview`: encargo `-fix` / "falla en preview" tras una entrega.
- `compactacion`: conteo de filas type='compaction'.

`archivo_sesiones.metricas()` arma los eventos desde los mensajes archivados,
por eso las firmas son re-calculables desde el `.gz`.
"""
from __future__ import annotations

import hashlib
import os
import re
import shlex
from typing import TypedDict


class Firma(TypedDict):
    clase: str
    clave: str
    n: int
    evidencia: list[str]


_WT = re.compile(r"[^\s'\"]*\.scrum-worktrees/[^\s'\"]*")
_ABS = re.compile(r"(?:/tmp|/private/tmp|/Users|/home)[^\s'\"]*")
_USO_CLI = re.compile(
    r"usage:|unrecognized arguments|unexpected (?:positional )?argument|invalid choice",
    re.IGNORECASE,
)
_RETRABAJO = re.compile(r"-fix\b|falla en preview", re.IGNORECASE)
_TICKET = re.compile(r"[\w-]+")

_INTERPRETES = {"python3", "python", "node", "deno", "bun", "bash", "sh"}

# Catálogo único de reglas que el guard emite de verdad (chokepoint lector).
#
# Los escritores son 15 sitios en dos archivos congelados para este ticket
# (tocarlos lo revisa claude): `adapters/opencode/guard.js` (logBloqueo con
# escritura-principal, subagente-rol, servidor-duplicado, tope-servidores,
# segundo-plano, sleep-loop/sleep-umbral, espera-vacia, git-* (GIT_RULES),
# git-cierre-administrado, integrar-a-main, launchctl-barrido,
# pkill-bloqueado, kill-lsof-bloqueado, kill-protegido, kill-ajeno, question;
# logError con error-plugin) y `adapters/lib/shell_guard.js` (enforce* con
# pm-sesion-directa, mensaje-dolar, skill-instalada, sesion-solo-po,
# publicar-solo-dueno).
# Todo lo que produce firmas pasa por `bloqueo_guard` (archivado en
# `archivo_sesiones._firmas_sesion`, re-derivado en `dream._firmas_desde_archivo`
# y display en `tablero_dream.bloqueos` vía `_linea_bloqueo`, que es solo
# sintaxis). Regla fuera del catálogo: no produce firma y cuenta como
# «no parsea» (`bloqueo_no_parsean`).
REGLAS_GUARD = frozenset({
    "escritura-principal", "subagente-rol", "servidor-duplicado",
    "tope-servidores", "segundo-plano", "sleep-loop", "sleep-umbral",
    "espera-vacia", "launchctl-barrido", "pkill-bloqueado",
    "kill-lsof-bloqueado",
    "kill-protegido", "kill-ajeno", "git-stash", "git-checkout",
    "git-reset-hard", "git-clean", "git-add-todo", "git-commit-todo",
    "git-cierre-administrado", "integrar-a-main", "pm-sesion-directa",
    "mensaje-dolar", "skill-instalada", "sesion-solo-po", "error-plugin",
    "question", "sesion-relevada", "publicar-solo-dueno", "mergear-solo-po",
})


def normalizar_comando(cmd: str) -> str:
    """Forma abstracta de un comando: worktree y rutas absolutas -> `<wt>`."""
    cmd = _WT.sub("<wt>", cmd)
    cmd = _ABS.sub("<wt>", cmd)
    return re.sub(r"\s+", " ", cmd).strip()[:200]


def normalizar_clave_bloqueo(regla: str) -> str:
    """Punto único: la clave de `bloqueo_guard` es la regla del guard.

    El comando queda como ejemplo en la evidencia (hasta 3), nunca en
    la clave: dos comandos distintos bajo la misma regla son UNA firma.

    Si no se puede extraer una regla válida (fragmento de una línea
    vieja con comillas sin escapar, p. ej. `p` o `t`), la clave es
    `sin-regla`: nunca un fragmento.
    """
    clave = re.sub(r"\s+", " ", str(regla or "")).strip()
    if len(clave) < 2 or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", clave):
        return "sin-regla"
    return clave


def _obs_id(salida: str) -> str:
    return hashlib.sha1(salida.encode("utf-8", "replace")).hexdigest()[:8]


def _salida(e: dict) -> str:
    sal = e.get("salida", e.get("observacion", ""))
    if isinstance(sal, list):
        sal = " ".join(str(x) for x in sal)
    return str(sal or "")


def repeticion(eventos: list[dict], umbral: int = 3) -> list[Firma]:
    """Misma acción + misma observación >= umbral (StuckDetector esc. 1)."""
    grupos: dict[str, list[dict]] = {}
    for e in eventos:
        cmd = e.get("comando", e.get("accion", ""))
        if not cmd:
            continue
        clave = f"{normalizar_comando(str(cmd))} obs:{_obs_id(_salida(e))}"
        grupos.setdefault(clave, []).append(e)
    firmas = []
    for clave in sorted(grupos):
        items = grupos[clave]
        if len(items) >= umbral:
            firmas.append({
                "clase": "repeticion",
                "clave": clave,
                "n": len(items),
                "evidencia": [normalizar_comando(
                    str(i.get("comando", i.get("accion", "")))) for i in items[:3]],
            })
    return firmas


def _clave_cli(cmd: str) -> str:
    try:
        toks = shlex.split(cmd)
    except ValueError:
        toks = cmd.split()
    toks = [t for t in toks if t]
    while toks and os.path.basename(toks[0]) in _INTERPRETES:
        toks.pop(0)
    for i, t in enumerate(toks):
        base = os.path.basename(t)
        if base.endswith((".py", ".js", ".sh")):
            sub = toks[i + 1] if i + 1 < len(toks) and not toks[i + 1].startswith("-") else None
            return f"{base} {sub}" if sub else base
    if not toks:
        return ""
    base = os.path.basename(toks[0])
    if len(toks) > 1 and not toks[1].startswith("-"):
        return f"{base} {toks[1]}"
    return base


def uso_cli(eventos: list[dict]) -> list[Firma]:
    """Exit != 0 con salida de uso inválido; clave = binario + subcomando."""
    grupos: dict[str, list[dict]] = {}
    for e in eventos:
        if e.get("exit") in (None, 0):
            continue
        if not _USO_CLI.search(_salida(e)):
            continue
        clave = _clave_cli(str(e.get("comando", e.get("accion", ""))))
        if clave:
            grupos.setdefault(clave, []).append(e)
    return [{
        "clase": "uso_cli",
        "clave": clave,
        "n": len(items),
        "evidencia": [_salida(i)[:120] for i in items[:3]],
    } for clave, items in sorted(grupos.items())]


_LINEA_BLOQUEO = re.compile(r'(\S+)\s+(\S+)\s+"((?:[^"\\]|\\.)*)"\s+(\S+)(.*)$')
_DESESCAPE = re.compile(r'\\(["\\])')


def _linea_bloqueo(linea: str) -> tuple[str, str, str] | None:
    """`fecha sid "cmd" regla resto` -> (sid, cmd, regla).

    Entiende comillas escapadas del formato actual de `logBloqueo`
    (DREAM-F7: `"` -> `'`; la `\\` se deja tal cual): `\"` dentro del
    campo vale `"` literal y `\\\\` vale `\\`; cualquier otra `\\x` se
    deja intacta. Una `"` sin escapar sigue cerrando el campo (líneas
    pre-DREAM-F7 se cortan igual que antes: el catálogo las descarta).
    """
    m = _LINEA_BLOQUEO.match(linea.strip())
    if not m:
        return None
    return m.group(2), _DESESCAPE.sub(r"\1", m.group(3)), m.group(4)


def bloqueo_no_parsean(bloqueos_log, sid: str | None = None) -> int:
    """Líneas que no aportan firma: no parsean o traen regla fuera del
    catálogo (`REGLAS_GUARD`). `segundo-plano` no cuenta: se entiende y
    se excluye por diseño (no es fricción)."""
    if isinstance(bloqueos_log, str):
        lineas = bloqueos_log.splitlines()
    else:
        lineas = list(bloqueos_log or [])
    n = 0
    for linea in lineas:
        parsed = _linea_bloqueo(linea)
        if parsed is None:
            n += 1
            continue
        lsid, _, regla = parsed
        if sid is not None and lsid != sid:
            continue
        if regla == "segundo-plano":
            continue
        if regla not in REGLAS_GUARD:
            n += 1
    return n


def bloqueo_guard(bloqueos_log, sid: str | None = None) -> list[Firma]:
    """Líneas del guard de esa sesión, sin las de regla segundo-plano.

    Clave = regla del guard (punto único: `normalizar_clave_bloqueo`).
    Solo valen reglas del catálogo (`REGLAS_GUARD`): una regla desconocida
    (fragmento de línea vieja, p. ej. `import`, o regla inventada) no
    produce firma y cuenta como «no parsea» (`bloqueo_no_parsean`).
    El comando queda como ejemplo en la evidencia (hasta 3): cada línea
    bloqueada cuenta en `n` (instancias distintas sí cuentan), pero no
    parte la firma (el mismo patrón relanzado no la duplica).
    """
    if isinstance(bloqueos_log, str):
        lineas = bloqueos_log.splitlines()
    else:
        lineas = list(bloqueos_log or [])
    grupos: dict[str, list[str]] = {}
    for linea in lineas:
        parsed = _linea_bloqueo(linea)
        if parsed is None:
            continue
        lsid, cmd, regla = parsed
        if sid is not None and lsid != sid:
            continue
        if regla == "segundo-plano":
            continue
        if regla not in REGLAS_GUARD:
            continue
        clave = normalizar_clave_bloqueo(regla)
        grupos.setdefault(clave, []).append(normalizar_comando(cmd))
    return [{
        "clase": "bloqueo_guard",
        "clave": clave,
        "n": len(items),
        "evidencia": items[:3],
    } for clave, items in sorted(grupos.items())]


def relanzamiento(ticket: str | None, sesiones: list) -> list[Firma]:
    """Mismo ticket con >1 sesión dev: la clave es el ticket, no la sesión."""
    if not ticket:
        return []
    ids = sorted({s.get("gen_ai.conversation.id", s) if isinstance(s, dict) else s
                  for s in sesiones})
    if len(ids) < 2:
        return []
    return [{"clase": "relanzamiento", "clave": ticket, "n": len(ids),
             "evidencia": ids[:3]}]


def retrabajo_preview(metricas: list[dict], reportes: list) -> list[Firma]:
    """Encargo `-fix` / "falla en preview" tras una entrega del mismo ticket."""
    entregados = {f.get("ticket") for f in metricas if f.get("ticket")}
    grupos: dict[str, list[str]] = {}
    for r in reportes:
        texto = r.get("texto", r) if isinstance(r, dict) else r
        texto = str(texto or "")
        if not _RETRABAJO.search(texto):
            continue
        tickets = set(_TICKET.findall(texto)) & entregados
        ticket = next((t for t in sorted(tickets)), None)
        if ticket is None and len(entregados) == 1:
            ticket = next(iter(entregados))
        if ticket is not None:
            grupos.setdefault(ticket, []).append(texto[:200])
    return [{
        "clase": "retrabajo_preview",
        "clave": ticket,
        "n": len(items),
        "evidencia": items[:3],
    } for ticket, items in sorted(grupos.items())]


def compactacion(eventos) -> list[Firma]:
    """Conteo de filas type='compaction' (acepta el conteo o los eventos)."""
    if isinstance(eventos, int):
        n = eventos
    else:
        n = sum(1 for e in eventos
                if (e.get("tipo") == "compaction" if isinstance(e, dict) else e == "compaction"))
    if n < 1:
        return []
    return [{"clase": "compactacion", "clave": "compaction", "n": n, "evidencia": []}]


# DREAM-ATIPICOS §2 (dueño, M-213): catálogo cerrado de causas de atípicos.
# Punto único: se extiende aquí, no en cada informe. `origen_causa` deriva el
# origen (el agente no lo escribe: un dato menos para equivocarse); `otra`
# exige `descripcion` y queda sin origen (la clasifica el PM al crearla).
CLASE_ATIPICO = "atipico"

CAUSAS_RELAY = frozenset({
    "candado",
    "gate-lento-relay",
    "wake",
    "lanzador",
    "carga-maquina",
})

CAUSAS_PROYECTO = frozenset({
    "ticket-grande",
    "tests-lentos",
    "tests-fragiles",
    "archivo-caliente",
    "dependencia",
})

CAUSAS_ATIPICO = CAUSAS_RELAY | CAUSAS_PROYECTO | frozenset({"otra"})

_ORIGEN_CAUSA = ({c: "agent-relay" for c in CAUSAS_RELAY}
                 | {c: "proyecto" for c in CAUSAS_PROYECTO})


def origen_causa(causa: str | None) -> str | None:
    """Origen derivado de la causa, o None si no se puede derivar (`otra`)."""
    return _ORIGEN_CAUSA.get(causa) if isinstance(causa, str) else None
