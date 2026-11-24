#!/usr/bin/env python3
"""Firmas de fricción deterministas (épica DREAM, F2). Sin LLM.

Cada detector recibe eventos (o filas ya archivadas) y devuelve una lista de
`Firma(clase, clave, n, evidencia)`. La clave es la forma abstracta estilo AWM
(clase + clave normalizada: rutas de worktree -> `<wt>`, observación ->
`sha1(salida)[:8]` para repetición), nunca la sesión: dos sesiones con la
misma fricción producen la misma clave y se agregan.

Detectores (PLAN F2 + DREAM-PODA):

- `repeticion`: OpenHands StuckDetector escenario 1 (misma acción + misma
  observación, umbral 3). Los comandos de espera no cuentan.
- `error_herramienta`: la herramienta falló (estado error) o mal uso
  (exit != 0 con salida de uso); clave = herramienta + tipo. Absorbe a
  `uso_cli`, que deja de existir como clase aparte.
- `error_turno`: el turno murió con `data.error`; clave = tipo de error.
- `bloqueo_guard`: líneas de `inbox/.bloqueos.log` de la sesión que no son de
  segundo plano (el guard permite `&`: eso no es fricción). Solo
  reincidencia (n≥2); la primera vez la cuenta `bloqueo_primera_vez`
  (0/1 por sesión, el paquete la suma).
- `compactacion`: conteo de filas type='compaction'.

`archivo_sesiones.metricas()` arma los eventos desde los mensajes archivados,
por eso las firmas son re-calculables desde el `.gz`.

Helpers compartidos (DREAM-PODA, punto único): `_repo_dream`, `_parse_iso`,
`_consciente`, `_filas_jsonl` y `_p90` vivían copiados en `dream.py` y
`observa.py`; quedan acá porque `firmas` ya lo importan los dos (el import
inverso sería un ciclo).
"""
from __future__ import annotations

import datetime
import hashlib
import json
import math
import os
import re
import shlex
from typing import TypedDict


class Firma(TypedDict):
    clase: str
    clave: str
    n: int
    evidencia: list[str]


# DREAM-PODA: punto único de los 5 ayudantes que `dream.py` y `observa.py`
# traían copiados. Se usan como `firmas._parse_iso(...)` (o alias de
# módulo) para no tocar cada sitio de llamada.
_DIR_SESIONES = ".sesiones"


def _repo_dream() -> str:
    """Repo que contiene a `scripts/dream.py` (por ruta, no por cwd)."""
    return os.path.normpath(os.path.join(
        os.path.dirname(os.path.abspath(__file__)), ".."))


def _parse_iso(texto) -> datetime.datetime | None:
    """datetime del ISO o None si no parsea (acepta `Z` como UTC)."""
    if not isinstance(texto, str) or not texto.strip():
        return None
    try:
        return datetime.datetime.fromisoformat(
            texto.strip().replace("Z", "+00:00"))
    except ValueError:
        return None


def _consciente(dt: datetime.datetime) -> datetime.datetime:
    """Naive se asume UTC para poder comparar con inicios con zona."""
    if dt.tzinfo is None:
        return dt.replace(tzinfo=datetime.timezone.utc)
    return dt


def _filas_jsonl(gestion: str, nombre: str) -> list[dict]:
    """Filas dict de un jsonl bajo `.sesiones`; ausente = sin filas (aporta 0).

    La gestión sí debe existir (un typo no es «cero filas»). El JSON inválido
    falla en voz alta, como `_leer_filas` con metricas.jsonl.
    """
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    try:
        with open(os.path.join(gestion, _DIR_SESIONES, nombre),
                  encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except OSError:
        return []
    filas = []
    for i, linea in enumerate(lineas, 1):
        if not linea.strip():
            continue
        try:
            fila = json.loads(linea)
        except ValueError:
            raise ValueError(f"{nombre} línea {i}: JSON inválido")
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


def _p90(vals: list):
    """p90 por rango más cercano (el elemento, sin interpolación)."""
    s = sorted(vals)
    k = math.ceil(0.9 * len(s)) - 1
    return s[max(0, min(k, len(s) - 1))]


_WT = re.compile(r"[^\s'\"]*\.scrum-worktrees/[^\s'\"]*")
_ABS = re.compile(r"(?:/tmp|/private/tmp|/Users|/home)[^\s'\"]*")
_USO_CLI = re.compile(
    r"usage:|unrecognized arguments|unexpected (?:positional )?argument|invalid choice",
    re.IGNORECASE,
)
# Comandos de espera (DREAM-PODA): sondear no es fricción del agente, es
# espera. Salen de `repeticion` por primera palabra del comando.
_ESPERA = frozenset({"true", "echo", "ps", "sleep"})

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
    """Misma acción + misma observación >= umbral (StuckDetector esc. 1).

    Los comandos de espera (`true`, `echo`, `ps`, `sleep`) no cuentan: el
    sondeo es espera, no un patrón que se traba.
    """
    grupos: dict[str, list[dict]] = {}
    for e in eventos:
        cmd = e.get("comando", e.get("accion", ""))
        if not cmd:
            continue
        primera = str(cmd).strip().split(None, 1)
        if primera and primera[0].split("/")[-1] in _ESPERA:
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


def _herramienta_evento(e: dict) -> str:
    """Herramienta del evento para `error_herramienta`.

    Shell: binario + subcomando (`_clave_cli`, lo que era la clave de
    `uso_cli`); el resto: el nombre de la herramienta (`edit`, ...).
    """
    if (e.get("herramienta") or "").split(":")[0] in ("shell", "bash"):
        return _clave_cli(str(e.get("comando", e.get("accion", ""))))
    if e.get("herramienta"):
        return str(e["herramienta"])
    cmd = str(e.get("comando", e.get("accion", "")))
    return cmd.strip().split(None, 1)[0] if cmd.strip() else ""


_BLOQUEADO_RE = re.compile(r"bloqueado:\s*([A-Za-z0-9][A-Za-z0-9_-]*)")


def _tipo_herramienta(salida: str, error: str, exit) -> str:
    """Tipo normalizado del fallo: lo que se repite entre sesiones."""
    texto = f"{error or ''} {salida or ''}"
    if "Could not find oldString" in texto:
        return "oldString"
    if "No changes to apply" in texto:
        return "sin-cambios"
    if "matches for oldString" in texto:
        return "oldstring-multiple"
    if _USO_CLI.search(texto):
        return "uso"
    m = _BLOQUEADO_RE.search(texto)
    if m:
        return f"bloqueo-{m.group(1)}"
    if isinstance(exit, int) and exit not in (None, 0):
        return f"exit-{exit}"
    return "error"


def error_herramienta(eventos: list[dict]) -> list[Firma]:
    """La herramienta falló: estado error, o exit != 0 con salida de uso.

    Clave = herramienta + tipo. Absorbe a `uso_cli` (tipo `uso`); un
    comando que falla (pytest rojo, exit 1) no es un fallo de la
    herramienta y no cuenta.
    """
    grupos: dict[str, list[dict]] = {}
    for e in eventos:
        if not isinstance(e, dict):
            continue
        salida = _salida(e)
        error = e.get("error") if isinstance(e.get("error"), str) else ""
        exit = e.get("exit")
        if not error and not (exit not in (None, 0)
                              and _USO_CLI.search(f"{error} {salida}")):
            continue
        herramienta = _herramienta_evento(e)
        if not herramienta:
            continue
        clave = f"{herramienta}:{_tipo_herramienta(salida, error, exit)}"
        grupos.setdefault(clave, []).append(e)
    return [{
        "clase": "error_herramienta",
        "clave": clave,
        "n": len(items),
        "evidencia": [_salida(i)[:120] or
                      (i.get("error") or "")[:120] for i in items[:3]],
    } for clave, items in sorted(grupos.items())]


def error_turno(errores) -> list[Firma]:
    """El turno murió con `data.error`: clave = tipo de error.

    `errores` = tipos (`provider.go-limit`, `aborted`, ...) de los mensajes
    de la sesión; cada tipo agrupa en una firma con su conteo.
    """
    grupos: dict[str, int] = {}
    for err in errores or []:
        tipo = err.get("type") if isinstance(err, dict) else err
        if not isinstance(tipo, str) or not tipo.strip():
            continue
        grupos[tipo] = grupos.get(tipo, 0) + 1
    return [{
        "clase": "error_turno",
        "clave": tipo,
        "n": n,
        "evidencia": [],
    } for tipo, n in sorted(grupos.items())]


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
    """Reincidencias del guard en la sesión (n≥2), sin las de segundo plano.

    Clave = regla del guard (punto único: `normalizar_clave_bloqueo`).
    Solo valen reglas del catálogo (`REGLAS_GUARD`): una regla desconocida
    (fragmento de línea vieja, p. ej. `import`, o regla inventada) no
    produce firma y cuenta como «no parsea» (`bloqueo_no_parsean`).
    El comando queda como ejemplo en la evidencia (hasta 3): cada línea
    bloqueada cuenta en `n` (instancias distintas sí cuentan), pero no
    parte la firma (el mismo patrón relanzado no la duplica).
    Una sola línea es el guard funcionando (primera vez): no genera firma;
    la cuenta `bloqueo_primera_vez`.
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
    } for clave, items in sorted(grupos.items()) if len(items) >= 2]


def _lineas_sesion(bloqueos_log, sid: str | None) -> list[tuple[str, str]]:
    """(cmd, regla) del catálogo de la sesión, sin segundo plano."""
    if isinstance(bloqueos_log, str):
        lineas = bloqueos_log.splitlines()
    else:
        lineas = list(bloqueos_log or [])
    out = []
    for linea in lineas:
        parsed = _linea_bloqueo(linea)
        if parsed is None:
            continue
        lsid, cmd, regla = parsed
        if sid is not None and lsid != sid:
            continue
        if regla == "segundo-plano" or regla not in REGLAS_GUARD:
            continue
        out.append((cmd, regla))
    return out


def bloqueo_primera_vez(bloqueos_log, sid: str | None = None) -> int:
    """1 si la sesión tiene exactamente una línea del guard (primera vez).

    El guard funcionando a la primera no es fricción: no genera firma y el
    paquete lo suma como tasa (primera vez / sesiones).
    """
    return 1 if len(_lineas_sesion(bloqueos_log, sid)) == 1 else 0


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
