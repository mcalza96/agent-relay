#!/usr/bin/env python3
"""Firmas de fricción deterministas (épica DREAM, F2). PUENTE (RUST-84B).

La detección vive en el binario (`relay signatures <op> --payload-json`;
`relay-observe::firmas`); este módulo conserva la misma API y delega cada
detector en una llamada al puente (`scripts/core/rust_puente.py`). Se borra
cuando `core/session_archive.py` y `observe/*` dejen de importarlo (RUST-84C).

Se quedan en Python, sin duplicar en Rust, dos cosas que los importadores
vivos usan por línea o por alias y que migran con `observe.py` (RUST-84C):

- el parseador `_linea_bloqueo` (+ `normalizar_comando`,
  `normalizar_clave_bloqueo`, `REGLAS_GUARD`): `observe.py` lo llama por
  línea y `test_guard`/`test_turno_trabado`/`test_sync_reglas` lo fijan;
- los ayudantes compartidos `_repo_dream`, `_parse_iso`, `_consciente`,
  `_filas_jsonl` y `_p90`: punto único DREAM-PODA que `observe.py`,
  `observe_devs.py`, `panel.py` y `pulse.py` usan por alias.

Detectores (misma API, cuerpo al binario):

- `repeticion`: misma acción + misma observación >= umbral.
- `error_herramienta`: la herramienta falló o mal uso; clave = herramienta
  + tipo. Absorbe a `uso_cli`.
- `error_turno`: el turno murió con `data.error`; clave = tipo de error.
- `bloqueo_guard`: reincidencia del guard (n≥2), sin segundo plano.
- `compactacion`: conteo de filas type='compaction'.
"""
from __future__ import annotations

import datetime
import math
import re
from typing import TypedDict

from core import paths as _paths
import core.records as registros
from core import rust_puente as _puente


class Firma(TypedDict):
    clase: str
    clave: str
    n: int
    evidencia: list[str]


# DREAM-PODA: punto único de los 5 ayudantes que `observe/dream` y
# `observa.py` traían copiados. Migran con `observe.py` (RUST-84C); el
# puente no los toca.


def _repo_dream() -> str:
    """Repo que contiene al comando dream (por ruta, no por cwd)."""
    return str(_paths.REPO)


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


# REGISTROS-LECTOR-UNICO: alias de una línea al punto único. Antes había acá
# un lector jsonl copiado; `registros` cuenta las rotas sin vaciar el resto.
_filas_jsonl = registros.filas_jsonl


def _p90(vals: list):
    """p90 por rango más cercano (el elemento, sin interpolación)."""
    s = sorted(vals)
    k = math.ceil(0.9 * len(s)) - 1
    return s[max(0, min(k, len(s) - 1))]


_WT = re.compile(r"[^\s'\"]*\.scrum-worktrees/[^\s'\"]*")
_ABS = re.compile(r"(?:/tmp|/private/tmp|/Users|/home)[^\s'\"]*")

# Catálogo único de reglas que el guard emite de verdad (chokepoint lector).
# Copia viva en `relay-observe::firmas::bloqueo::REGLAS_GUARD`; el candado
# `test_sync_reglas` la compara contra los escritores y el test Rust
# `catalogo_reglas_completo` fija la copia nativa. Migra con `observe.py`.
REGLAS_GUARD = frozenset({
    "escritura-principal", "subagente-rol", "servidor-duplicado",
    "tope-servidores", "segundo-plano", "sleep-loop", "sleep-umbral",
    "espera-vacia", "launchctl-barrido", "copia-repo", "pkill-bloqueado",
    "kill-lsof-bloqueado",
    "kill-protegido", "kill-ajeno", "git-stash", "git-checkout",
    "git-reset-hard", "git-clean", "git-add-todo", "git-commit-todo",
    "git-cierre-administrado", "integrar-a-main", "pm-sesion-directa",
    "mensaje-dolar", "skill-instalada", "sesion-solo-po", "error-plugin",
    "question", "sesion-relevada", "publicar-solo-dueno", "mergear-solo-po",
    "status-solo-statuspy", "away-owner-only", "skill-forzar-po",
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


def repeticion(eventos: list[dict], umbral: int = 3) -> list[Firma]:
    """Misma acción + misma observación >= umbral (puente al binario)."""
    return _puente.llamar("signatures repetition",
                          {"eventos": eventos, "umbral": umbral})["firmas"]


def error_herramienta(eventos: list[dict]) -> list[Firma]:
    """La herramienta falló o mal uso (puente al binario)."""
    return _puente.llamar("signatures tool_error",
                          {"eventos": eventos})["firmas"]


def error_turno(errores) -> list[Firma]:
    """El turno murió con `data.error` (puente al binario)."""
    return _puente.llamar("signatures turn_error",
                          {"errores": errores})["firmas"]


def bloqueo_guard(bloqueos_log, sid: str | None = None) -> list[Firma]:
    """Reincidencias del guard en la sesión (puente al binario)."""
    return _puente.llamar("signatures guard_block",
                          {"bloqueos": bloqueos_log, "sid": sid})["firmas"]


def bloqueo_no_parsean(bloqueos_log, sid: str | None = None) -> int:
    """Líneas que no aportan firma (puente al binario)."""
    return _puente.llamar("signatures guard_unparsed",
                          {"bloqueos": bloqueos_log, "sid": sid})["n"]


def bloqueo_primera_vez(bloqueos_log, sid: str | None = None) -> int:
    """1 si la sesión tiene exactamente una línea del guard (puente)."""
    return _puente.llamar("signatures guard_first_seen",
                          {"bloqueos": bloqueos_log, "sid": sid})["n"]


def compactacion(eventos) -> list[Firma]:
    """Conteo de filas type='compaction' (puente al binario)."""
    return _puente.llamar("signatures compaction",
                          {"eventos": eventos})["firmas"]
