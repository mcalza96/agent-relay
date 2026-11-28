#!/usr/bin/env python3
"""Capas 2-3 de SKILL-AL-DIA: traer la skill instalada al día y avisar del texto.

Punto único (SKILL-SIGUE-MAIN): `sincronizar()` hace `git fetch origin main`
en el clon de la skill y delega en `verificar()`. El barrido lo llama en cada
pasada y `mergear` tras cada merge; `relay <módulo>` sigue llamando a
`verificar()` solo (con el último fetch, sin red).

Capa 2: `verificar()` compara la skill instalada con
`refs/remotes/origin/main`. Si está atrasada y el avance es fast-forward
limpio, se actualiza sola (merge local del ref ya traído) y la acción sigue.
Si no se puede (cambios locales, otra rama, divergencia), rechaza con mensaje
claro y avisa al PO por buzón, una sola vez por sha de origin/main. En modo
binario (corre desde relay.pyz) no hay checkout que comparar: la vía es
`relay update` contra la última release.

Capa 3: cuando la versión cambia CON .md cambiados, deja en el buzón de cada
sesión de rol registrada (PO/PM-*, la fuente de `wake.py --pm`) «skill
actualizada a <sha>: relee SKILL.md y <refs>», con la lista de .md cambiados.
Sin .md cambiados no se envía nada: un avance sin texto no despierta a nadie.

Solo `sincronizar()` toca la red (el fetch); `verificar()` y el resto son
locales (rev-parse, rev-list, status, merge de un ref ya traído, diff entre
shas). Best-effort: si la skill no se puede comparar o avisar, la acción
sigue sin ruido.

Módulo librería (sin main): no queda expuesto como subcomando de relay.
"""
from __future__ import annotations

import contextlib
import fcntl
import io
import os
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
from datetime import datetime
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import roles  # noqa: E402 -- punto único de edición del buzón del rol

REMOTO = "refs/remotes/origin/main"
RAMA_ESPERADA = "main"
REMITENTE = "relay"

_MENSAJE_ATRASADA = "[bloqueo] skill atrasada en %d commits y no se puede avanzar: %s"
_MARCA_BLOQUEO = ".skill-al-dia-bloqueo"


class NoVerificable(Exception):
    """La skill no se puede comparar: no es clon, sin fetch previo o error ajeno."""


def _corre(skill: str, *args: str) -> str:
    """Corre un git en la skill (el fetch incluido); ValueError si falla."""
    resultado = subprocess.run(["git", "-C", skill, *args], capture_output=True,
                               text=True, timeout=120)
    if resultado.returncode:
        detalle = (resultado.stderr or resultado.stdout).strip()
        raise ValueError("git %s: %s" % (" ".join(args), detalle))
    return resultado.stdout.strip()


def _es_binario() -> bool:
    """True si este relay corre desde relay.pyz (DIST: sin checkout que comparar)."""
    import relay
    return relay._pyz() is not None


def _skill_dir() -> str:
    import install
    return str(install.skill_dir())


def _raiz_buzon() -> str | None:
    """Carpeta inbox del proyecto en curso (cwd), o None si no se resuelve."""
    try:
        import gestion
        buzon = gestion.inbox_root(os.getcwd())
    except Exception:
        return None
    return buzon if os.path.isdir(buzon) else None


def _buzones(raiz: str) -> list:
    """Buzones con sesión registrada de rol: la fuente que usa `wake.py --pm`.

    Solo PO/PM-* (`pm_sessions.managed`) con entrada en `.pm-sessions.json`
    (`pm_sessions.registry`): quedan fuera los buzones de dev, los de sistema
    y cualquier otro harness sin sesión de rol. Las sesiones sin registrar no
    se despiertan.
    """
    import inbox
    import pm_sessions
    registro = pm_sessions.registry(raiz)
    return [b for b in inbox.mailboxes(raiz)
            if pm_sessions.managed(b) and b in registro]


def _enviar(raiz: str, to: str, texto: str) -> None:
    import ruteo, roles
    pm = to if roles.es_pm(to, raiz) else None
    ruteo.enviar(raiz, "resultado" if pm else "decision", REMITENTE, texto, pm=pm)


def _reconciliar(argv: list[str]) -> None:
    """Lanza `argv` en proceso nuevo y desacoplado; best-effort, nunca en suite.

    Proceso nuevo para que el plist se compare con el código recién avanzado;
    `start_new_session` para que sobreviva si el `unload` mata al job que lo
    lanzó. Nada en binario (no hay skill que reconciliar) ni bajo unittest
    (ningún proceso suelto en la suite).
    """
    import gestion
    if gestion.en_suite():
        return
    log = os.path.expanduser("~/Library/Logs/relay-fondo.log")
    os.makedirs(os.path.dirname(log), exist_ok=True)
    with open(log, "a", encoding="utf-8") as salida:
        subprocess.Popen(argv, stdout=salida, stderr=subprocess.STDOUT,
                         start_new_session=True, close_fds=True)


def estado(git, skill: str) -> dict:
    """Foto local de la skill. Lanza NoVerificable si no se puede comparar."""
    try:
        git(skill, "rev-parse", "--git-dir")
    except Exception:
        raise NoVerificable("no es un clon git: %s" % skill)
    try:
        remoto = git(skill, "rev-parse", REMOTO)
    except Exception:
        raise NoVerificable("sin fetch previo de origin/main")
    head = git(skill, "rev-parse", "HEAD")
    rama = git(skill, "rev-parse", "--abbrev-ref", "HEAD")
    limpio = not git(skill, "status", "--porcelain")
    atras = int(git(skill, "rev-list", "--count", head + ".." + remoto))
    adelante = int(git(skill, "rev-list", "--count", remoto + ".." + head))
    return {"head": head, "remoto": remoto, "rama": rama, "limpio": limpio,
            "atras": atras, "adelante": adelante}


def avanzar(git, skill: str, remoto: str) -> str:
    """Avanza la skill al ref ya traído, sin fetch. Devuelve el nuevo head."""
    git(skill, "merge", "--ff-only", remoto)
    return git(skill, "rev-parse", "HEAD")


def md_cambiados(git, skill: str, viejo: str, nuevo: str) -> list:
    """Archivos .md que cambian entre dos versiones, ordenados. Vacío si no se sabe."""
    try:
        salida = git(skill, "diff", "--name-only", viejo, nuevo)
    except Exception:
        return []
    return sorted({linea.strip() for linea in salida.splitlines()
                   if linea.strip().endswith(".md")})


def texto_actualizada(sha: str, mds: list) -> str:
    """Aviso de capa 3 con el sha y la lista de .md cambiados. '' si no hay .md."""
    resto = [m for m in mds if m != "SKILL.md"]
    if resto:
        return "[aviso] skill actualizada a %s: relee SKILL.md y %s" % (sha, ", ".join(resto))
    if "SKILL.md" in mds:
        return "[aviso] skill actualizada a %s: relee SKILL.md" % sha
    return ""


def _ya_avisado(raiz: str, sha: str) -> bool:
    """True si el PO ya fue avisado por este sha de origin/main."""
    try:
        with open(os.path.join(raiz, _MARCA_BLOQUEO), encoding="utf-8") as f:
            return f.read().strip() == sha
    except OSError:
        return False


def _marcar_avisado(raiz: str, sha: str) -> None:
    try:
        with open(os.path.join(raiz, _MARCA_BLOQUEO), "w", encoding="utf-8") as f:
            f.write(sha)
    except OSError:
        pass


def _avisar_bloqueo(enviar, raiz_buzon: str | None, mensaje: str,
                    sha: str | None = None) -> None:
    """Avisa al PO una sola vez por sha (sin reintento ruidoso en cada pasada)."""
    if raiz_buzon is None:
        try:
            raiz_buzon = _raiz_buzon()
        except Exception:
            return
    if raiz_buzon is None:
        return
    if sha is not None and _ya_avisado(raiz_buzon, sha):
        return
    if enviar is None:
        enviar = _enviar
    try:
        enviar(raiz_buzon, roles.po(), mensaje)
    except Exception:
        return
    if sha is not None:
        _marcar_avisado(raiz_buzon, sha)


def _avisar_actualizada(enviar, buzones, raiz_buzon: str | None,
                        git, skill: str, viejo: str, nuevo: str) -> None:
    if raiz_buzon is None:
        try:
            raiz_buzon = _raiz_buzon()
        except Exception:
            return
    if raiz_buzon is None:
        return
    if enviar is None:
        enviar = _enviar
    if buzones is None:
        buzones = _buzones
    mds = md_cambiados(git, skill, viejo, nuevo)
    if not mds:
        return
    texto = texto_actualizada(nuevo, mds)
    if not texto:
        return
    try:
        destinos = buzones(raiz_buzon)
    except Exception:
        return
    if not destinos:
        return
    for to in destinos:
        try:
            enviar(raiz_buzon, to, texto)
        except Exception:
            pass


def verificar(git=None, skill: str | None = None, enviar=None, buzones=None,
              raiz_buzon: str | None = None, en_binario: bool | None = None,
              reconciliar=None) -> str | None:
    """Puerta de capa 2 (+ capa 3 y reconciliación al actualizar). None = sigue.

    Compara la skill instalada con refs/remotes/origin/main sin red. Si está
    atrasada y el avance es fast-forward limpio, se actualiza sola, avisa a
    cada sesión gestionada activa (capa 3) y devuelve None. Si no se puede
    avanzar, devuelve el mensaje de rechazo («skill atrasada en N commits y no
    se puede avanzar: <causa>») y avisa al PO. Todo best-effort: lo que no se
    puede comparar o avisar no bloquea la acción.

    Los parámetros son el punto de sutura para los tests (dobles, sin
    procesos reales): `git(skill, *args) -> salida`, `enviar(raiz, to, texto)`,
    `buzones(raiz) -> [nombres]`, `reconciliar(argv)`. Tras un avance exitoso
    lanza `proyectos.py reconciliar` de la skill en un proceso aparte: si
    falla, la acción sigue (best-effort, como el resto de `verificar`).
    """
    _git = git if git is not None else _corre
    if reconciliar is None:
        reconciliar = _reconciliar
    if en_binario is None:
        try:
            en_binario = _es_binario()
        except Exception:
            en_binario = False
    if en_binario:
        return None
    if skill is None:
        try:
            skill = _skill_dir()
        except Exception:
            return None
    try:
        foto = estado(_git, skill)
    except Exception:
        return None
    if foto["atras"] <= 0:
        return None
    n = foto["atras"]
    if foto["rama"] != RAMA_ESPERADA:
        rama = foto["rama"] if foto["rama"] != "HEAD" else "detached HEAD"
        causa = "otra rama %s" % rama
    elif not foto["limpio"]:
        causa = "cambios locales"
    elif foto["adelante"] > 0:
        causa = "divergencia"
    else:
        causa = None
    if causa is not None:
        mensaje = _MENSAJE_ATRASADA % (n, causa)
        _avisar_bloqueo(enviar, raiz_buzon, mensaje, sha=foto["remoto"])
        return mensaje
    try:
        nuevo = avanzar(_git, skill, foto["remoto"])
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        mensaje = _MENSAJE_ATRASADA % (n, "no se pudo avanzar: %s" % detalle)
        _avisar_bloqueo(enviar, raiz_buzon, mensaje, sha=foto["remoto"])
        return mensaje
    _avisar_actualizada(enviar, buzones, raiz_buzon, _git, skill,
                        foto["head"], nuevo)
    argv = [sys.executable, os.path.join(skill, "scripts", "proyectos.py"),
            "reconciliar"]
    try:
        reconciliar(argv)
    except Exception:
        pass
    return None


def sincronizar(git=None, skill: str | None = None, enviar=None, buzones=None,
                raiz_buzon: str | None = None, en_binario: bool | None = None,
                reconciliar=None) -> str | None:
    """Único punto de avance de la skill instalada: fetch + `verificar()`.

    Trae `origin/main` al clon de la skill y delega en `verificar()` el
    fast-forward limpio (D-3b), los avisos a sesiones y el rechazo con aviso
    al PO (una vez por sha). No agrega otra lógica de avance. Best-effort: si
    el fetch falla devuelve un mensaje para el log del llamador, sin lanzar.
    En modo binario no hay checkout que sincronizar: no-op.

    Los parámetros son el punto de sutura para los tests (dobles de git y de
    buzón, sin procesos ni red reales).
    """
    _git = git if git is not None else _corre
    if en_binario is None:
        try:
            en_binario = _es_binario()
        except Exception:
            en_binario = False
    if en_binario:
        return None
    if skill is None:
        try:
            skill = _skill_dir()
        except Exception:
            return None
    try:
        _git(skill, "fetch", "origin", "main")
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        return "skill sin sincronizar: fetch de origin/main falló (%s)" % detalle
    return verificar(git=_git, skill=skill, enviar=enviar, buzones=buzones,
                     raiz_buzon=raiz_buzon, en_binario=False,
                     reconciliar=reconciliar)


# --- GATE-PROCESO-ESTABLE -------------------------------------------------
# El hijo del gate corre sobre una instantánea inmutable de la skill: si la
# skill avanza a mitad de corrida, un módulo viejo en `sys.modules` no convive
# con otro nuevo leído del checkout (G-907). Todo best-effort: sin SHA, en modo
# binario o si falla el archive, el hijo corre desde `__file__` y se anota el
# motivo. Un gate nunca se detiene por esto.


def _podar(base, usar):
    """Borra instantáneas ajenas con más de 24 h y sin hijo que las use."""
    for d in list(base.iterdir()):
        if d == usar or not d.is_dir() or d.name.startswith(".tmp-"):
            continue
        if time.time() - d.stat().st_mtime <= 86400:
            continue
        with contextlib.suppress(OSError):
            with open(d / ".uso", "a+") as f:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                shutil.rmtree(d)


def instantanea(sha):
    """(ruta|None, motivo, contextmanager) para el hijo del gate.

    `git archive <sha>` se extrae en un temporal hermano y se renombra a
    `<raíz de la máquina>/skill/<sha12>`; si ya existe se reutiliza. El
    contextmanager mantiene vivo el uso mientras corre el hijo. Nunca lanza.
    """
    try:
        if not sha:
            raise ValueError("sin HEAD de skill al importar")
        if _es_binario():
            raise ValueError("modo binario (relay.pyz)")
        skill = _skill_dir()
        _corre(skill, "rev-parse", "--git-dir")  # fail-open si no es checkout
        import proyectos
        base = Path(proyectos.base()) / "skill"
        base.mkdir(parents=True, exist_ok=True)
        ruta = base / sha[:12]
        if not ruta.is_dir():
            tmp = Path(tempfile.mkdtemp(prefix=".tmp-", dir=str(base)))
            try:
                tarball = subprocess.run(
                    ["git", "-C", str(skill), "archive", sha],
                    capture_output=True, check=True).stdout
                with tarfile.open(fileobj=io.BytesIO(tarball)) as tar:
                    tar.extractall(str(tmp))
                os.replace(str(tmp), str(ruta))
            except Exception:
                shutil.rmtree(str(tmp), ignore_errors=True)
                raise
        _podar(base, ruta)

        @contextlib.contextmanager
        def usar():
            with open(ruta / ".uso", "a+") as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                yield
        return str(ruta), "", usar()
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        return None, "instantánea no disponible (%s)" % detalle, contextlib.nullcontext()


def senales(log, gid):
    """Instala SIGTERM/SIGHUP/SIGINT: una línea con hora, pid, ppid, pgid,
    señal e id del gate; vuelve a SIG_DFL y re-lanza la señal. Devuelve la
    función que escribe el fin. Sin línea = SIGKILL (o el sistema)."""
    def linea(texto):
        with contextlib.suppress(OSError):
            with open(log, "a", encoding="utf-8") as f:
                f.write("%s %s\n" % (
                    datetime.now().astimezone().isoformat(timespec="seconds"), texto))

    def manejador(signum, _frame):
        linea("pid=%d ppid=%d pgid=%d señal=%d gate=%s" % (
            os.getpid(), os.getppid(), os.getpgid(0), signum, gid))
        signal.signal(signum, signal.SIG_DFL)
        os.kill(os.getpid(), signum)

    for signum in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        with contextlib.suppress(ValueError):  # signal solo en el hilo principal
            signal.signal(signum, manejador)
    linea("inicio pid=%d gate=%s" % (os.getpid(), gid))
    return lambda: linea("fin pid=%d gate=%s" % (os.getpid(), gid))


def huerfano(pedido):
    """Datos del detectador y del `wt` temporal para un `interrumpido`."""
    base = tempfile.gettempdir()
    try:
        wts = [n for n in os.listdir(base) if n.startswith("gate-")
               and os.path.isdir(os.path.join(base, n, "wt"))
               and os.path.getmtime(os.path.join(base, n, "wt"))
               >= (pedido.get("inicio_ts") or 0)]
    except OSError:
        wts = []
    return {"detectado_por": "pid %d %s" % (os.getpid(), " ".join(sys.argv)),
            "wt_en_disco": wts}
