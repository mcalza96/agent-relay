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

import datetime
import fcntl
import os
import re
import subprocess
import sys
import time

ENV_VAR = "SCRUM_GESTION"

# GESTION-COMMITEADA: un solo punto de commit para toda la gestión. Reintentos
# cortos ante index.lock (otro commit en curso) y nunca lanza: si falla, deja
# una línea en el log y sigue. El log vive dentro de inbox/, que ya está en
# .gitignore, para que el propio barrido no lo vuelva a commitear.
COMMIT_REINTENTOS = 8
COMMIT_ESPERA_S = 0.1
LOG_COMMIT = "commitear.log"
RUTAS_IGNORADAS = ("inbox", ".sesiones")

# SUITE-SIN-GESTION-SUBPROCESO: la suite fija estas dos variables en su
# chokepoint (`scripts/tests/__init__.py`) para que sus subprocesos hereden el
# mismo aislamiento que el parche en memoria. No se usa SCRUM_GESTION: fijarlo
# globalmente gana también a los .scrum.toml de las fixtures y rompió 99 tests
# (PR 329). El aislamiento vale solo para el repo bajo prueba y solo si ningún
# test ha fijado su propia gestión con SCRUM_GESTION/GESTION.
TEST_REPO_ENV = "SCRUM_TEST_REPO"
TEST_GESTION_ENV = "SCRUM_TEST_GESTION_DIR"


# SUITE-SIN-HIJOS: un solo predicado fail-closed para «¿estoy en la suite?».
# Corta con la variable de aislamiento (la heredan los subprocesos) o con
# unittest/pytest cargados (rojo-sin-fix y regates que no importan `tests`).
def en_suite() -> bool:
    """True bajo la suite: ningún proceso suelto, cargue o no el paquete `tests`."""
    return bool(os.environ.get(TEST_REPO_ENV, "").strip()) or (
        "unittest" in sys.modules or "pytest" in sys.modules)

# ROLES-CONFIG R6: los nombres los decide `contrato.NOMBRES` (un solo lugar).
# Import perezoso: contrato ya importa gestion de forma perezosa en
# `comando_rojo`; no invertimos ese sentido.


def _nombres_config():
    """Nombres de config vigentes; `contrato.NOMBRES` manda (sin ciclo)."""
    from dw import contrato
    return contrato.NOMBRES


_RESERVA_AVISADA: set[str] = set()


def _ruta_config(repo: str, nombre: str) -> str:
    """Ruta de config; avisa una vez si se cae a `.scrum.toml` sin config."""
    nombres = _nombres_config()
    ruta = os.path.join(repo, nombre)
    if (nombre != nombres[0] and os.path.isfile(ruta)
            and not os.path.isfile(os.path.join(repo, nombres[0]))
            and ruta not in _RESERVA_AVISADA):
        _RESERVA_AVISADA.add(ruta)
        print(f"[aviso] {nombres[0]} no existe; leyendo {nombre} ({ruta}). "
              f"Migra la configuración a {nombres[0]}.", file=sys.stderr)
    return ruta
_KEY_RE = re.compile(r'^\s*gestion\s*=\s*["\']([^"\']+)["\']\s*(?:#.*)?$')
_GATE_RE = re.compile(r"""^\s*gate\s*=\s*(?:"([^"]+)"|'([^']+)')\s*(?:#.*)?$""")
_GATE_LISTA_RE = re.compile(r"""^\s*gate\s*=\s*\[([^\]]*)\]\s*(?:#.*)?$""")

BINARIO = "relay.pyz"  # el binario vive en la raíz del proyecto (DIST-MODO)


def _from_env() -> str | None:
    for name in (ENV_VAR, "GESTION"):
        value = os.environ.get(name, "").strip()
        if value:
            return value
    return None


def _from_file(repo: str) -> str | None:
    for name in _nombres_config():
        path = _ruta_config(repo, name)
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
    for name in _nombres_config():
        try:
            with open(_ruta_config(repo, name), encoding="utf-8") as f:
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
    for name in _nombres_config():
        try:
            with open(_ruta_config(repo, name), encoding="utf-8") as f:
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
    Una lista (`gate = ["cmd1", "cmd2"]`) se devuelve como lista de fases.
    """
    for name in _nombres_config():
        path = _ruta_config(repo, name)
        try:
            with open(path, encoding="utf-8") as f:
                for line in f:
                    m = _GATE_RE.match(line)
                    if m:
                        comando = (m.group(1) or m.group(2)).strip()
                        if comando:
                            return comando
                    ml = _GATE_LISTA_RE.match(line)
                    if ml:
                        fases = re.findall(r"""["']([^"']+)["']""", ml.group(1))
                        if fases:
                            return fases
                    # también soporta gate = comando sin comillas (tolerante)
                    m2 = re.match(r'^\s*gate\s*=\s*([A-Za-z0-9._/-]+)\s*(?:#.*)?$', line)
                    if m2:
                        return m2.group(1).strip()
        except FileNotFoundError:
            continue
        except OSError:
            continue
    return None


def _es_repo(raiz: str) -> bool:
    """¿`raiz` es un repo git? Sin procesos: un checkout trae `.git` dir o archivo."""
    gitdir = os.path.join(raiz, ".git")
    return os.path.isdir(gitdir) or os.path.isfile(gitdir)


def _corre_git(raiz: str, *args: str) -> tuple[int, str, str]:
    """(código, stdout, stderr) de `git -C raiz ...`; errores de proceso como fallo."""
    try:
        done = subprocess.run(["git", "-C", raiz, *args],
                              capture_output=True, text=True, timeout=30)
        return done.returncode, done.stdout, done.stderr
    except (OSError, subprocess.SubprocessError) as exc:
        return 1, "", str(exc)


def _log_fallo(raiz: str, mensaje: str) -> None:
    """Una línea en el log (y en stderr), sin lanzar nunca."""
    sello = datetime.datetime.now().astimezone().strftime("%Y-%m-%d %H:%M %z")
    linea = f"{sello} commitear: {mensaje}\n"
    try:
        print(linea.rstrip(), file=sys.stderr)
    except Exception:
        pass
    try:
        buzon = os.path.join(raiz, "inbox")  # ignorado por git, no se commitea
        if os.path.isdir(buzon):
            with open(os.path.join(buzon, LOG_COMMIT), "a", encoding="utf-8") as f:
                f.write(linea)
    except OSError:
        pass


def commitear(raiz: str, rutas, mensaje: str) -> str | None:
    """Commitea SOLO `rutas` en la gestión (`git commit --only -- <rutas>`).

    Un flock por repo serializa a los llamadores (GESTION-COMMIT-FLOCK: dos commits a la vez
    perdían uno con «cannot lock ref HEAD»); si igual choca con un git externo, reintenta
    ante cualquier lock de git. Nunca lanza: si falla, deja una línea
    en el log y sigue. Devuelve la sha del commit, o None si no hubo commit.
    `rutas` puede ser una ruta o un iterable de rutas, relativas a `raiz` o
    absolutas dentro de ella. Las rutas ajenas y lo ignorado nunca se arrastran.
    """
    try:
        raiz = os.path.abspath(raiz)
        if not _es_repo(raiz):
            return None
        if isinstance(rutas, str):
            rutas = [rutas]
        limpias: list[str] = []
        for ruta in rutas:
            if not isinstance(ruta, str) or not ruta.strip():
                continue
            absruta = ruta if os.path.isabs(ruta) else os.path.join(raiz, ruta)
            rel = os.path.relpath(os.path.normpath(absruta), raiz)
            if rel == ".." or rel.startswith(".." + os.sep) or rel == ".":
                continue
            if rel not in limpias:
                limpias.append(rel)
        if not limpias:
            return None
        texto = str(mensaje or "gestion: snapshot automatico").strip()
        texto = texto or "gestion: snapshot automatico"
        codigo, gitdir, err = _corre_git(raiz, "rev-parse", "--absolute-git-dir")
        if codigo != 0:
            _log_fallo(raiz, f"sin git dir: {(err or '').strip()[:300]}")
            return None
        with open(os.path.join(gitdir.strip(), "commitear.lock"), "a") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)
            for intento in range(COMMIT_REINTENTOS):
                # `commit --only` no conoce untracked: `add -N` les da entrada en el
                # index sin escalar contenido ni tocar rutas ajenas.
                codigo, _out, err = _corre_git(raiz, "add", "-N", "--", *limpias)
                if codigo == 0:
                    codigo, out, err = _corre_git(
                        raiz, "commit", "--only", "-m", texto, "--", *limpias)
                else:
                    out = ""
                if codigo == 0:
                    # `[main 47f6677] mensaje con espacios`: la sha es el último
                    # token entre corchetes, no la última palabra del mensaje.
                    encontrado = re.search(r"\[[^\]]*?([0-9a-f]{7,40})\]", out)
                    return encontrado.group(1) if encontrado else None
                err = (err or out or "git falló sin detalle").strip()
                if "lock" in err.lower() and intento + 1 < COMMIT_REINTENTOS:  # index.lock o «cannot lock ref»
                    time.sleep(COMMIT_ESPERA_S)
                    continue
                if "nothing to commit" in err.lower() or "no changes added to commit" in err.lower():
                    return None  # otro proceso ya lo commiteó: no es un fallo
                _log_fallo(raiz, f"falló tras {intento + 1} intento(s): {err[:300]}")
                return None
    except Exception as exc:
        try:
            _log_fallo(raiz, f"falló: {exc}")
        except Exception:
            pass
    return None


def pendientes(raiz: str) -> list[str]:
    """Rutas con cambios sin commitear en `raiz`, sin lo ignorado por git.

    `porcelain -z` evita las comillas de rutas con espacios. Lo que está en
    .gitignore (inbox, .sesiones) no aparece; además se filtra por prefijo para
    que una gestión sin .gitignore tampoco lo arrastre.
    """
    if not _es_repo(raiz):
        return []
    codigo, out, _err = _corre_git(raiz, "status", "--porcelain=v1", "-z",
                                   "--untracked-files=all")
    if codigo != 0 or not out:
        return []
    rutas: list[str] = []
    campos = out.split("\0")
    i = 0
    while i < len(campos):
        entrada = campos[i]
        i += 1
        if not entrada:
            continue
        estado, ruta = entrada[:2], entrada[3:]
        if "R" in estado or "C" in estado:  # rename/copy: el campo siguiente es el destino
            if i >= len(campos):
                break
            ruta = campos[i]
            i += 1
        if any(ruta == ig or ruta.startswith(ig + "/") for ig in RUTAS_IGNORADAS):
            continue
        if ruta not in rutas:
            rutas.append(ruta)
    return rutas
