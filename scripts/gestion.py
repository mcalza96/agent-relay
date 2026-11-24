#!/usr/bin/env python3
"""Un solo punto de resolución para la carpeta que contiene epic-*, focus/ e inbox/.

Lee de:

  1) variable de entorno SCRUM_GESTION (override para CI / tests temporales);
  2) archivo .scrum.toml en la raíz del repo con ``gestion = "gestion"``;
  3) por defecto la raíz del repo (``.``), igual que hoy.

Justificación: el archivo es persistente por repo (ORDEN-4 lo creará con
``gestion = "gestion"``) y no requiere dependencia externa; la env var
permite a scripts y tests apuntar a un repo temporal sin tocar el
filesystem. SCRUM_GESTION gana al archivo para que un CI pueda forzar
una ubicación sin editar el repo. Por defecto ``.`` mantiene compatibilidad
total: sin config los 5 scripts operan sobre la raíz y los tests existentes
pasan sin tocarlos.

Uso:
    from gestion import raiz_gestion
    gr = raiz_gestion(repo)          # -> /abs/path al root de gestión
    inbox_root = os.path.join(gr, "inbox")
    focus_root = os.path.join(gr, "focus")
"""
from __future__ import annotations

import os
import re

ENV_VAR = "SCRUM_GESTION"

# SUITE-SIN-GESTION-SUBPROCESO: la suite fija estas dos variables en su
# chokepoint (`scripts/tests/__init__.py`) para que sus subprocesos hereden el
# mismo aislamiento que el parche en memoria. No se usa SCRUM_GESTION: fijarlo
# globalmente gana también a los .scrum.toml de las fixtures y rompió 99 tests
# (PR 329). El aislamiento vale solo para el repo bajo prueba y solo si ningún
# test ha fijado su propia gestión con SCRUM_GESTION/GESTION.
TEST_REPO_ENV = "SCRUM_TEST_REPO"
TEST_GESTION_ENV = "SCRUM_TEST_GESTION_DIR"

CONFIG_NAMES = (".scrum.toml", "scrum.toml")  # .scrum.toml es el canónico
_KEY_RE = re.compile(r'^\s*gestion\s*=\s*["\']([^"\']+)["\']\s*(?:#.*)?$')
_JUNIT_RE = re.compile(r"""^\s*junit\s*=\s*(?:"([^"]+)"|'([^']+)'|([A-Za-z0-9._/-]+))\s*(?:#.*)?$""")
_GATE_RE = re.compile(r"""^\s*gate\s*=\s*(?:"([^"]+)"|'([^']+)')\s*(?:#.*)?$""")

BINARIO = "relay.pyz"  # el binario vive en la raíz del proyecto (DIST-MODO)


def _from_env() -> str | None:
    for name in (ENV_VAR, "GESTION"):
        value = os.environ.get(name, "").strip()
        if value:
            return value
    return None


def _from_file(repo: str) -> str | None:
    for name in CONFIG_NAMES:
        path = os.path.join(repo, name)
        try:
            with open(path, encoding="utf-8") as f:
                for line in f:
                    m = _KEY_RE.match(line)
                    if m:
                        return m.group(1).strip()
                    # también soporta gestion = gestion sin comillas (tolerante)
                    m2 = re.match(r'^\s*gestion\s*=\s*([A-Za-z0-9._/-]+)\s*(?:#.*)?$', line)
                    if m2:
                        return m2.group(1).strip()
        except FileNotFoundError:
            continue
        except OSError:
            continue
    return None


def declarada(repo: str) -> str | None:
    """La gestión que el repo declara (SCRUM_GESTION o .scrum.toml), o None si no declara."""
    return _from_env() or _from_file(os.path.abspath(repo))


def _valor(repo: str, clave: str) -> str | None:
    """Valor tal cual de `clave = "..."` en .scrum.toml (comillas o desnudo), o None si no está."""
    patron = re.compile(r"^\s*" + re.escape(clave)
                        + r"""\s*=\s*(?:"([^"]+)"|'([^']+)'|([/]?[A-Za-z0-9._/-]+))\s*(?:#.*)?$""")
    for name in CONFIG_NAMES:
        try:
            with open(os.path.join(repo, name), encoding="utf-8") as f:
                for line in f:
                    m = patron.match(line)
                    if m:
                        valor = (m.group(1) or m.group(2) or m.group(3)).strip()
                        if valor:
                            return valor
        except OSError:
            continue
    return None


def _relay_crudo(repo: str) -> str | None:
    """Valor tal cual de la clave `relay` en .scrum.toml, o None si no está."""
    return _valor(repo, "relay")


def modelo(repo: str, harness: str) -> str | None:
    """Modelo que el proyecto pide para ese harness (`modelo_<harness> = "..."`), o None."""
    return _valor(repo, f"modelo_{harness}")


def asistente_dueno(repo: str) -> str | None:
    """Buzón del asistente del dueño (`asistente_dueno = "..."` en .scrum.toml), o None.

    ASISTENTE-DUENO: una sola fuente; sin la clave rige el default `claude`
    (lo aplica el lector en inbox.py, no aquí: como `gate`/`junit`, esta
    función devuelve el valor tal cual o None si no está).
    """
    return _valor(repo, "asistente_dueno")


def modo_relay(repo: str) -> str:
    """Cómo corre este proyecto: "binario" o "codigo" (DIST-MODO).

    Solo `relay = "binario"` (o una ruta a un .pyz) activa el binario y
    solo `relay = "codigo"` (o la ausencia de la clave) vale lo de hoy;
    cualquier otro valor es un error explícito (un typo como `binaro`
    no cae en silencio a código).
    """
    crudo = _relay_crudo(repo)
    if crudo is None:
        return "codigo"
    if crudo.lower() == "binario" or crudo.endswith(".pyz"):
        return "binario"
    if crudo.lower() == "codigo":
        return "codigo"
    raise ValueError(
        'relay = %r desconocido: usa "binario", "codigo" o una ruta a un .pyz'
        % crudo)


def ruta_binario(repo: str) -> str | None:
    """Ruta al relay.pyz del proyecto, o None si corre desde el código.

    Sin ruta explícita es `<repo>/relay.pyz`: `relay init` en modo
    binario lo deja ahí y cada proyecto trae el suyo (no se pisan).
    """
    if modo_relay(repo) != "binario":
        return None
    crudo = _relay_crudo(repo) or ""
    if crudo.endswith(".pyz"):
        if os.path.isabs(crudo):
            return os.path.normpath(crudo)
        return os.path.normpath(os.path.join(os.path.abspath(repo), crudo))
    return os.path.join(os.path.abspath(repo), BINARIO)


def raiz_gestion(repo: str) -> str:
    """Carpeta que contiene epic-*, focus/ e inbox/. Por defecto es repo."""
    # repo debe ser directorio; si se pasa un archivo, usa su dirname
    base = os.path.abspath(repo)
    # si repo apunta a un archivo .scrum.toml dentro, normaliza a su dir?
    # no: repo es siempre el root del proyecto
    raw = _from_env()
    if raw is None:
        # Subprocesos de la suite: no importan `tests/__init__.py`, pero heredan
        # estas variables. Un hijo que resuelve la gestión del repo bajo prueba
        # (p. ej. `python3 scripts/relay.py` / `roles.py` que lanza el guard JS)
        # ve el temporal vacío en vez de la config de la gestión instalada.
        repo_aislado = os.environ.get(TEST_REPO_ENV, "").strip()
        gestion_aislada = os.environ.get(TEST_GESTION_ENV, "").strip()
        if (repo_aislado and gestion_aislada
                and os.path.realpath(base) == os.path.realpath(repo_aislado)):
            return os.path.normpath(gestion_aislada)
    if raw is None and os.path.isfile(os.path.join(base, ".git")):
        # `dev_worktree.metadata` es solo un re-export de `dw.nucleo.metadata`.
        # Importar el fachado aquí metía un ciclo: dev_worktree -> dw.cierre ->
        # pr_watch -> relay -> skill_al_dia -> roles.po() -> raiz_gestion.
        from dw.nucleo import metadata
        managed = metadata(base)
        if managed:
            raw = managed["gestion"]
    if raw is None:
        raw = _from_file(base)
    if raw is None or raw in (".", "./", ""):
        return base
    if os.path.isabs(raw):
        return os.path.normpath(raw)
    return os.path.normpath(os.path.join(base, raw))


def inbox_root(repo: str) -> str:
    return os.path.join(raiz_gestion(repo), "inbox")


def focus_root(repo: str) -> str:
    return os.path.join(raiz_gestion(repo), "focus")


def preview_env(repo: str) -> list[str]:
    """Archivos que el preview enlaza desde el checkout principal (`preview_env = [".env"]`).

    Sin la clave no se enlaza nada: la configuración del preview queda explícita por
    proyecto (dueño, 2026-11-13), porque localhost no implica DB local.
    """
    rx = re.compile(r"""^\s*preview_env\s*=\s*\[([^\]]*)\]\s*(?:#.*)?$""")
    for name in CONFIG_NAMES:
        try:
            with open(os.path.join(repo, name), encoding="utf-8") as f:
                for line in f:
                    m = rx.match(line)
                    if m:
                        return re.findall(r"""["']([^"']+)["']""", m.group(1))
        except OSError:
            continue
    return []


def gate(repo: str) -> str | None:
    """Comando del gate del proyecto (`gate = "..."` en .scrum.toml) o None.

    Acepta la clave en la raíz y bajo `[project]`, como gestion: el lector
    ignora las secciones y solo exige `gate = "<comando>"` entre comillas.
    """
    for name in CONFIG_NAMES:
        path = os.path.join(repo, name)
        try:
            with open(path, encoding="utf-8") as f:
                for line in f:
                    m = _GATE_RE.match(line)
                    if m:
                        comando = (m.group(1) or m.group(2)).strip()
                        if comando:
                            return comando
                    # también soporta gate = comando sin comillas (tolerante)
                    m2 = re.match(r'^\s*gate\s*=\s*([A-Za-z0-9._/-]+)\s*(?:#.*)?$', line)
                    if m2:
                        return m2.group(1).strip()
        except FileNotFoundError:
            continue
        except OSError:
            continue
    return None


def _validar_junit(valor: str) -> str:
    """El reporte vive dentro del árbol del gate: ruta relativa sin `..`."""
    if os.path.isabs(valor) or ".." in valor.split("/"):
        raise ValueError(f"junit debe ser relativo dentro del árbol del gate: {valor!r}")
    return valor


def junit(repo: str) -> str | None:
    """Ruta del reporte JUnit del proyecto (`junit = "..."` en .scrum.toml) o None.

    Mismo parser tolerante de `gate`: vale en la raíz y bajo `[project]`,
    entre comillas o sin ellas. Ruta absoluta o con `..` → ValueError
    (error de configuración).
    """
    for name in CONFIG_NAMES:
        path = os.path.join(repo, name)
        try:
            with open(path, encoding="utf-8") as f:
                for line in f:
                    m = _JUNIT_RE.match(line)
                    if m:
                        valor = (m.group(1) or m.group(2) or m.group(3)).strip()
                        if valor:
                            return _validar_junit(valor)
        except FileNotFoundError:
            continue
        except OSError:
            continue
    return None
