#!/usr/bin/env python3
"""Un solo punto de resolución para la carpeta que contiene epic-*, focus/ e inbox/.

El lector único de configuración vive aquí (ESTRUCTURA-CONFIG-UNICA). Lee:

  1) variable de entorno SCRUM_GESTION (override para CI / tests temporales);
  2) `.agent-relay/proyecto.toml` (versionado, manda) y `.agent-relay/local.toml`
     (dato de instalación de esta máquina, ignorado por git);
  3) un `.scrum.toml` sin migrar, solo en lectura y con aviso, para que los
     proyectos que todavía no migraron sigan funcionando;
  4) por defecto la raíz del repo (``.``), igual que hoy.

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
import tomllib

ENV_VAR = "SCRUM_GESTION"

# ESTRUCTURA-CONFIG-UNICA: dos archivos en la misma carpeta. El versionado manda;
# el local lleva solo datos de instalación (ruta de la gestión, relay, buzón del
# asistente). El tercer nombre existe SOLO para leer un proyecto sin migrar y
# avisar: nunca se escribe.
RUTA_CONFIG = ".agent-relay/proyecto.toml"
RUTA_LOCAL = ".agent-relay/local.toml"
RUTA_LEGACY = ".scrum.toml"
NOMBRES = (RUTA_CONFIG, RUTA_LOCAL, RUTA_LEGACY)
TABLA_PROYECTO = "project"
_RESERVA_AVISADA: set[str] = set()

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

def _nombres_config():
    """Nombres de config vigentes (los mismos que expone el contrato)."""
    return NOMBRES


def _fusionar(base: dict, nuevo: dict) -> dict:
    """`nuevo` manda por clave; donde ambos son tablas, se fusiona en profundidad."""
    salida = dict(base)
    for clave, valor in nuevo.items():
        if isinstance(valor, dict) and isinstance(salida.get(clave), dict):
            salida[clave] = _fusionar(salida[clave], valor)
        else:
            salida[clave] = valor
    return salida


def _leer_archivo(camino: str) -> dict | None:
    """TOML de un archivo con `[project]` aplanado; None si no existe."""
    try:
        with open(camino, "rb") as f:
            actual = tomllib.load(f)
    except OSError:
        return None
    except tomllib.TOMLDecodeError as exc:
        raise ValueError(f"{camino}: TOML roto ({exc})") from exc
    tabla = actual.get(TABLA_PROYECTO)
    return {**tabla, **actual} if isinstance(tabla, dict) else actual


def leer(proyecto: str) -> dict:
    """Lector único: `.agent-relay/` manda; un legacy sin migrar se lee y avisa.

    Nunca escribe. `[project]` se aplana en cada archivo antes de fusionar, así
    una clave bajo esa tabla no se pierde aunque otro archivo traiga la suya.
    Un `.toml` desconocido dentro de `.agent-relay/` es un error explícito:
    CONFIG-HUERFANA (2026-11-26) dejó un buzón en silencio.
    El aviso sale solo cuando el legacy es la única config (proyecto sin
    migrar): con `proyecto.toml` o `local.toml` presentes el legacy solo
    rellena en silencio, para no romper la paridad de salidas entre la
    entrada relay y los módulos directos.
    """
    base = os.path.abspath(os.fspath(proyecto))
    carpeta = os.path.join(base, os.path.dirname(RUTA_CONFIG))
    permitidos = {os.path.basename(RUTA_CONFIG), os.path.basename(RUTA_LOCAL)}
    huerfanos = sorted(n for n in (os.listdir(carpeta) if os.path.isdir(carpeta) else ())
                       if n.endswith(".toml") and n not in permitidos)
    if huerfanos:
        raise ValueError(f"{carpeta}: {', '.join(huerfanos)} no se lee; "
                         f"fusiónalo en {os.path.basename(RUTA_CONFIG)} y bórralo")
    propio = _leer_archivo(os.path.join(base, RUTA_CONFIG))
    local = _leer_archivo(os.path.join(base, RUTA_LOCAL))
    legacy = None
    camino_legacy = os.path.join(base, RUTA_LEGACY)
    if os.path.isfile(camino_legacy):
        if propio is None and local is None and camino_legacy not in _RESERVA_AVISADA:
            _RESERVA_AVISADA.add(camino_legacy)
            print(f"[aviso] {RUTA_LEGACY} sin migrar ({camino_legacy}); "
                  f"migra con relay config migrar.", file=sys.stderr)
        legacy = _leer_archivo(camino_legacy)
    if propio is None and local is None and legacy is None:
        return {}
    return _fusionar(_fusionar(legacy or {}, local or {}), propio or {})


def _config(repo: str) -> dict:
    """Config del proyecto leída por `leer` (tomllib, lector único)."""
    return leer(repo)

BINARIO = "relay.pyz"  # el binario vive en la raíz del proyecto (DIST-MODO)


def _from_env() -> str | None:
    for name in (ENV_VAR, "GESTION"):
        value = os.environ.get(name, "").strip()
        if value:
            return value
    return None


def _from_file(repo: str) -> str | None:
    return _config(repo).get("gestion")


def declarada(repo: str) -> str | None:
    """La gestión que el repo declara (SCRUM_GESTION o .scrum.toml), o None si no declara."""
    return _from_env() or _from_file(os.path.abspath(repo))


def _valor(repo: str, clave: str) -> str | list | None:
    """Valor tal cual de `clave` en la config vigente (raíz o `[project]`), o None."""
    return _config(repo).get(clave)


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
        # CORTE-CAPAS-CORE: `metadata` bajó a `core.worktree_marker`. Antes
        # importar el fachado metía un ciclo: dev_worktree -> dw.cierre ->
        # pr_watch -> relay -> skill_al_dia -> roles.po() -> raiz_gestion.
        from core.worktree_marker import metadata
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
    return _config(repo).get("preview_env") or []


def gate(repo: str) -> str | list | None:
    """Comando del gate del proyecto o lista de fases, None si no está.

    Lo lee `contrato.leer` con tomllib: la clave vale en la raíz o bajo
    `[project]`, y un TOML roto propaga su ValueError con la ruta.
    """
    return _config(repo).get("gate")


def _es_repo(raiz: str) -> bool:
    """¿`raiz` es un repo git? Sin procesos: un checkout trae `.git` dir o archivo."""
    gitdir = os.path.join(raiz, ".git")
    return os.path.isdir(gitdir) or os.path.isfile(gitdir)


# BUZON-ANIDADO-TRAS-MERGE: una sola definición de qué es un buzón. La usa
# todo lo que persiste o consume una raíz de buzón; ningún llamador fabrica
# `<buzón>/inbox` ni decide por su cuenta qué hacer con una ruta relativa.
def es_gestion(ruta: str) -> bool:
    """¿`ruta` es una carpeta de gestión, no un buzón? Usa las marcas de `raiz_gestion`."""
    r = os.path.realpath(ruta)
    if not os.path.isdir(r) or os.path.basename(r) == "inbox":
        return False
    return (os.path.isdir(os.path.join(r, "inbox"))
            or os.path.isdir(os.path.join(r, os.path.dirname(RUTA_LOCAL)))
            or _es_repo(r)
            or (_from_env() is not None and os.path.realpath(raiz_gestion(r)) == r))


def _bajo_buzon(r: str) -> bool:
    """¿Algún ancestro de `r` es un buzón? Aunque el ancestro no exista."""
    padre = os.path.dirname(r)
    while padre != os.path.dirname(padre):
        if os.path.basename(padre) == "inbox":
            return True
        padre = os.path.dirname(padre)
    return False


def buzon(ruta: str) -> str:
    """Raíz del buzón resuelta una sola vez: realpath o ValueError.

    Una gestión o un repo derivan `inbox_root`; cualquier otra ruta es el
    buzón que se nombra. La relativa se resuelve contra este cwd, una vez.
    Nunca crea directorios y rechaza lo que ya esté bajo un buzón.
    """
    if not isinstance(ruta, str) or not ruta.strip():
        raise ValueError(f"ruta de buzón inválida: {ruta!r}")
    r = os.path.realpath(os.path.abspath(ruta))
    if _bajo_buzon(r):
        raise ValueError(f"{ruta} está bajo un buzón: usa la raíz del buzón")
    if es_gestion(r) or _es_repo(r):
        r = os.path.realpath(inbox_root(r))
        if _bajo_buzon(r):
            raise ValueError(f"{ruta} está bajo un buzón: usa la raíz del buzón")
    return r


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
