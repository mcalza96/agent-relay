#!/usr/bin/env python3
"""Capas 2-3 de SKILL-AL-DIA: traer la skill instalada al día y avisar del texto.

Punto único (SKILL-SIGUE-MAIN): `sincronizar()` hace `git fetch origin main`
en el clon de la skill y delega en `verificar()`. Lo lanza el reloj del check
(evento de despertar) como consumidor propio `relay skill_al_dia <inbox>`, y
`mergear` lo llama tras cada merge; `relay <módulo>` sigue llamando a
`verificar()` solo (con el último fetch, sin red).

Con P2 (decisión D1 del dueño) el avance automático llega solo al commit
first-parent más nuevo con veredicto de `mergear` ok en el libro del proyecto
fuente (fila `mergear-total` ok sobre la F; un merge directo sin fila no cuenta);
si `origin/main` va más allá, avisa una vez «retenida en <sha12>».
`--forzar` avanza a `origin/main` sin mirar el libro. Sin proyecto fuente rige
P1 (todo `origin/main`, como el contrato original).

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

Expuesto como `relay skill_al_dia <inbox> [--forzar]` (D3): el `main()` mínimo
reutiliza `sincronizar()` sin crear otro módulo.
"""
from __future__ import annotations

from core import main as refmain
import contextlib
import fcntl
import io
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from datetime import datetime, timedelta
from pathlib import Path

from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: primitiva baja huerfano()
from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento

sys.path.insert(0, str(_paths.SCRIPTS))
import core.roles as roles  # noqa: E402 -- punto único de edición del buzón del rol

REMOTO = refmain.REF
RAMA_ESPERADA = refmain.NOMBRE
REMITENTE = "relay"

_MENSAJE_ATRASADA = "[bloqueo] skill atrasada en %d commits y no se puede avanzar: %s"
_MENSAJE_RETENIDA = ("skill retenida en %s: main %s sin veredicto de `mergear`; "
                     "`relay skill_al_dia --forzar` o el próximo `mergear` la instalan")
_MARCA_BLOQUEO = ".skill-al-dia-bloqueo"
_MARCA_BINARIO = "relay-bin-head"  # sha del HEAD con que se publicó bin/relay, en el git-dir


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
    from core import consumer
    return consumer._pyz_relay() is not None


def _skill_dir() -> str:
    from core import installation
    return str(installation.skill_dir())


def _raiz_buzon() -> str | None:
    """Carpeta inbox del proyecto en curso (cwd), o None si no se resuelve."""
    try:
        import core.config as gestion
        buzon = gestion.inbox_root(os.getcwd())
    except Exception:
        return None
    return buzon if os.path.isdir(buzon) else None


def _con_actividad(raiz: str, buzon: str, ahora=None) -> bool:
    """WAKE-AGRUPADO: ¿pedido vivo o mensaje propio en las últimas 24 h?

    Un buzón sin trabajo no necesita releer la skill: el aviso solo va a quien
    tiene pedido vivo (`records.vivo_para`) o escribió algo en el último día.
    Best-effort: sin gestión o con datos ilegibles no cuenta como actividad.
    """
    import messaging.mailbox as inbox
    ahora = ahora if ahora is not None else datetime.now().astimezone()
    corte = ahora - timedelta(days=1)
    for m in inbox.messages(raiz, buzon):
        try:
            enviado = datetime.strptime(m.sent, inbox.FMT)
        except (ValueError, TypeError):
            continue
        if enviado >= corte:
            return True
    try:
        import core.roles as roles
        from core.records import estado_pedido, launch_records, vivo_para
        for entrada in launch_records(raiz):
            if roles.es_pm(buzon, raiz) and entrada.get("pm") != buzon:
                continue
            if vivo_para(estado_pedido(entrada, raiz), cupo=False):
                return True
    except Exception:
        pass
    return False


def _buzones(raiz: str) -> list:
    """Buzones con sesión registrada de rol y actividad: los del aviso de skill.

    Solo PO/PM-* (`pm_sessions.managed`) con entrada en `.pm-sessions.json`
    (`pm_sessions.registry`) y un pedido vivo o mensaje propio en 24 h
    (WAKE-AGRUPADO): quedan fuera los buzones de dev, los de sistema, los
    inactivos y cualquier otro harness sin sesión de rol.
    """
    import messaging.mailbox as inbox
    import wakeup.sessions as pm_sessions
    registro = pm_sessions.registry(raiz)
    return [b for b in inbox.mailboxes(raiz)
            if pm_sessions.managed(b) and b in registro and _con_actividad(raiz, b)]


def _reemplazar_avisos_anteriores(raiz: str, buzon: str, mid: str | None) -> None:
    """WAKE-AGRUPADO: los avisos de skill sin leer previos quedan reemplazados.

    Usa `ruteo.reemplazar` (el único que marca la fila anterior como leída y
    anota el reemplazo) para que un mismo buzón no acumule avisos sin leer.
    """
    if not mid:
        return
    import messaging.mailbox as inbox
    import messaging.routing as ruteo
    anteriores = [m for m in inbox.messages(raiz, buzon)
                  if m.unread and m.id != mid
                  and (m.text or "").startswith("[aviso] skill actualizada")]
    for anterior in anteriores:
        try:
            ruteo.reemplazar(raiz, {"buzon": buzon, "mid": anterior.id}, mid)
        except Exception:
            pass


def _enviar(raiz: str, to: str, texto: str) -> str | None:
    import messaging.routing as ruteo, core.roles as roles
    pm = to if roles.es_pm(to, raiz) else None
    # El mid lo necesita `_reemplazar_avisos_anteriores` (WAKE-AGRUPADO).
    return ruteo.enviar(raiz, "resultado" if pm else "decision", REMITENTE,
                        texto, pm=pm)


def _reconciliar(argv: list[str]) -> None:
    """Lanza `argv` en proceso nuevo y desacoplado; best-effort, nunca en suite.

    Proceso nuevo para que el plist se compare con el código recién avanzado;
    `start_new_session` para que sobreviva si el `unload` mata al job que lo
    lanzó. Nada en binario (no hay skill que reconciliar) ni bajo unittest
    (ningún proceso suelto en la suite).
    """
    import core.config as gestion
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
    try:
        # La rama esperada (main local), no la del invocador: quien verifica
        # desde un worktree en rama dev/… no mide su propia rama (M-2934).
        esperado = git(skill, "rev-parse", refmain.LOCAL)
    except Exception:
        esperado = None
    limpio = not git(skill, "status", "--porcelain")
    atras = int(git(skill, "rev-list", "--count", head + ".." + remoto))
    adelante = int(git(skill, "rev-list", "--count", remoto + ".." + head))
    return {"head": head, "remoto": remoto, "rama": rama, "limpio": limpio,
            "atras": atras, "adelante": adelante, "esperado": esperado}


def _compilar(skill: str) -> Path | None:
    """`cargo build --release` en la skill; None bajo suite (sin procesos reales)."""
    import core.config as gestion
    if gestion.en_suite():
        return None
    proc = subprocess.run(["cargo", "build", "--release"], cwd=skill,
                          capture_output=True, text=True, timeout=600)
    if proc.returncode:
        detalle = (proc.stderr or proc.stdout).strip().splitlines()
        raise ValueError("cargo build --release: %s" % (detalle[0] if detalle else "falló"))
    return Path(skill) / "target" / "release" / "relay"


def _instalar(fuente: Path, skill: str) -> Path:
    """Publica `bin/relay` con rename atómico: nunca deja binario a medias."""
    destino = Path(skill) / "bin" / "relay"
    destino.parent.mkdir(parents=True, exist_ok=True)
    temporal = destino.with_name("relay.tmp")
    try:
        shutil.copy2(fuente, temporal)
        os.chmod(temporal, 0o755)
        os.replace(temporal, destino)
    finally:
        if temporal.exists():
            temporal.unlink()
    return destino


def _ruta_marca_binario(skill: str) -> Path | None:
    """La marca vive en el git-dir (como el lock): nunca ensucia `status`."""
    entrada = Path(skill) / ".git"
    if entrada.is_dir():
        return entrada / _MARCA_BINARIO
    try:  # worktree enlazado: `.git` es un archivo `gitdir: ...`
        texto = entrada.read_text(encoding="utf-8").strip()
    except OSError:
        return None
    if not texto.startswith("gitdir: "):
        return None
    gitdir = Path(texto[len("gitdir: "):])
    return (gitdir if gitdir.is_absolute() else Path(skill) / gitdir) / _MARCA_BINARIO


def _marcar_binario(skill: str, sha: str) -> None:
    """Anota el HEAD con que se publicó el binario. Best-effort como el lock."""
    ruta = _ruta_marca_binario(skill)
    if ruta is None:
        return
    try:
        ruta.write_text(sha, encoding="utf-8")
    except OSError:
        pass


def _sha_binario(skill: str) -> str | None:
    """HEAD con que se publicó bin/relay; None si no hay marca (pull manual)."""
    ruta = _ruta_marca_binario(skill)
    if ruta is None:
        return None
    try:
        return ruta.read_text(encoding="utf-8").strip()
    except OSError:
        return None


def avanzar(git, skill: str, remoto: str, destino: str | None = None,
            compilar=None, instalar=None) -> str:
    """Avanza al ref ya traído (o sha verde, P2) y publica el binario.

    Si la compilación falla o no produce el binario, revierte al head previo
    (`git reset --hard`) y lanza: nunca queda skill nueva sin binario.
    `compilar(skill)` e `instalar(fuente, skill)` son el punto de sutura de los
    tests (dobles, sin cargo real); None usa los reales.
    """
    if compilar is None:
        compilar = _compilar
    if instalar is None:
        instalar = _instalar
    viejo = git(skill, "rev-parse", "HEAD")
    git(skill, "merge", "--ff-only", destino or remoto)
    return _publicar(git, skill, viejo, compilar, instalar)


def _publicar(git, skill: str, viejo: str, compilar, instalar) -> str:
    """Compila, publica y marca el binario; revierte a `viejo` si falla."""
    try:
        fuente = compilar(skill)
        if fuente is not None:
            if not fuente.is_file():
                raise ValueError("sin binario compilado: %s" % fuente)
            instalar(fuente, skill)
    except Exception:
        git(skill, "reset", "--hard", viejo)
        raise
    head = git(skill, "rev-parse", "HEAD")
    _marcar_binario(skill, head)
    return head


def recompilar(git, skill: str, compilar=None, instalar=None) -> str:
    """Publica el binario del HEAD actual sin merge (salida del pull manual).

    Comparte `_publicar` con `avanzar`: mismo rollback y misma marca, sin abrir
    una segunda puerta de avance.
    """
    if compilar is None:
        compilar = _compilar
    if instalar is None:
        instalar = _instalar
    return _publicar(git, skill, git(skill, "rev-parse", "HEAD"), compilar, instalar)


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
            mid = enviar(raiz_buzon, to, texto)
            _reemplazar_avisos_anteriores(raiz_buzon, to, mid)
        except Exception:
            pass


# --- consumidor del reloj del check (SKILL-AL-DIA-TRAS-MERGE) --------------
# El lock del clon es el más interno: se toma dentro de `.merge.lock` y de
# `.barrido.lock`; dentro de él no se toma ninguno de los dos.


def _ruta_candado(git, skill: str) -> str | None:
    """`<git-dir>/skill_al_dia.lock`; fail-open si el git-dir no se resuelve."""
    try:
        gitdir = git(skill, "rev-parse", "--git-dir")
    except Exception:
        return None
    if not gitdir:
        return None
    if not os.path.isabs(gitdir):
        gitdir = os.path.join(skill, gitdir)
    return os.path.join(gitdir, "skill_al_dia.lock")


@contextlib.contextmanager
def _candado_clon(git, skill: str, *, bloqueante: bool = False):
    """flock del clon: no bloqueante desde `relay`, bloqueante al sincronizar."""
    ruta = _ruta_candado(git, skill)
    if ruta is None:
        yield True
        return
    try:
        candado = open(ruta, "a+")
    except OSError:
        yield True  # fail-open, como `sweep._exclusivo`
        return
    with candado:
        try:
            fcntl.flock(candado, fcntl.LOCK_EX | (0 if bloqueante else fcntl.LOCK_NB))
        except OSError:
            yield False
            return
        try:
            yield True
        finally:
            fcntl.flock(candado, fcntl.LOCK_UN)


def _merge_en_curso() -> bool:
    """True si alguna gestión registrada tiene tomado su `.merge.lock`."""
    import core.projects as proyectos
    for gestion in proyectos.gestiones():
        ruta = os.path.join(gestion, _paths.QUEUE_DIRNAME, ".merge.lock")
        try:
            candado = open(ruta, "r")
        except OSError:
            continue
        with candado:
            try:
                fcntl.flock(candado, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                return True
    return False


def _proyecto_fuente(git, skill: str) -> str | None:
    """Registrado que autoriza `installation.modo_auto_hospedado` o el del mismo remote."""
    import core.projects as proyectos
    from core import installation
    registrados = [e.get("repo") for e in proyectos.lista() if e.get("repo")]
    for repo in registrados:
        try:
            if installation.modo_auto_hospedado(repo):
                return repo
        except Exception:
            pass
    try:
        url = git(skill, "config", "--get", "remote.origin.url")
    except Exception:
        return None
    if not url:
        return None
    for repo in registrados:
        try:
            if git(repo, "config", "--get", "remote.origin.url") == url:
                return repo
        except Exception:
            pass
    return None


def _merge_ok(filas: list, sha: str) -> bool:
    """¿La F tiene veredicto de `mergear` ok en el libro? Sin definir verde.

    La señal es la fila `mergear-total` con `resultado: ok`, ligada a la F por
    la fila `mergear` de ese sha (mismo ticket y PR): la puerta de `mergear`
    dejó pasar la F aunque sus rojos sean heredados. En libros sin fila total
    (históricos o de prueba) la propia fila `mergear` ok es el veredicto. Sin
    fila de `mergear` no hay veredicto: un merge directo nunca avanza la skill,
    aunque su árbol tenga una completa verde.
    """
    propias = [f for f in filas if f.get("sha") == sha and f.get("etapa") == "mergear"]
    if not propias:
        return False
    if any(f.get("resultado") == "ok" for f in propias):
        return True
    ok = {(f.get("ticket"), f.get("pr")) for f in filas
          if f.get("etapa") == "mergear-total" and f.get("resultado") == "ok"
          and (f.get("ticket") is not None or f.get("pr") is not None)}
    return any((f.get("ticket"), f.get("pr")) in ok for f in propias)


def _destino(git, skill: str, foto: dict, forzar: bool) -> tuple[str, str | None]:
    """(sha hasta el que avanza, sha retenido o None). Sin libro legible, P1."""
    if forzar:
        return foto["remoto"], None
    project = _proyecto_fuente(git, skill)
    if project is None:
        return foto["remoto"], None
    try:
        cadena = [s.strip() for s in git(skill, "rev-list", "--first-parent",
                                        "%s..%s" % (foto["head"], foto["remoto"]))
                  .splitlines() if s.strip()]
    except Exception:
        return foto["remoto"], None
    if not cadena:
        return foto["remoto"], None
    from gate import runner as gate
    filas = gate._filas_gate(project)
    for sha in cadena:  # rev-list lista del más nuevo al más viejo
        if _merge_ok(filas, sha):
            return sha, None if sha == foto["remoto"] else sha
    return foto["head"], foto["head"]  # retenida en el head, no en origin/main


def _anotar_costo(raiz: str | None, t0: float, resultado: str) -> None:
    """Una fila `tarea: skill` en `costo_fondo`; best-effort."""
    if raiz is None or t0 is None:
        return
    try:
        import launcher.background_cost as costo_fondo
        costo_fondo.anotar("skill", raiz, t0, resultado)
    except Exception:
        pass


def verificar(git=None, skill: str | None = None, enviar=None, buzones=None,
              raiz_buzon: str | None = None, en_binario: bool | None = None,
              reconciliar=None, *, forzar: bool = False,
              candado_tenido: bool = False, salida: dict | None = None) -> str | None:
    """Puerta de capa 2 (+ capa 3 y reconciliación al actualizar). None = sigue.

    Compara la skill instalada con refs/remotes/origin/main sin red. Si está
    atrasada y el avance es fast-forward limpio, se actualiza sola, avisa a
    cada sesión gestionada activa (capa 3) y devuelve None. Si no se puede
    avanzar, devuelve el mensaje de rechazo («skill atrasada en N commits y no
    se puede avanzar: <causa>») y avisa al PO. Todo best-effort: lo que no se
    puede comparar o avisar no bloquea la acción.

    Desde `relay` el flock del clon es no bloqueante: si otro proceso está
    avanzando devuelve None sin mirar `status` ni avisar. `sincronizar()` ya
    tiene el lock y pasa `candado_tenido=True`. Con P2 el destino es el último
    árbol con gate verde; `forzar` llega a origin/main. `salida` (opcional)
    deja el resultado para la fila de costo del consumidor.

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
    gestor = (contextlib.nullcontext(True) if candado_tenido
              else _candado_clon(_git, skill, bloqueante=False))
    with gestor as tomado:
        if not tomado:
            return None
        try:
            foto = estado(_git, skill)
        except Exception:
            return None
        if salida is not None:
            salida["resultado"] = "al día"
        if foto["atras"] <= 0:
            # SKILL-BIN-SUCIO: un `pull` manual deja el HEAD nuevo con el
            # binario del viejo (o sin binario). La marca lo detecta y
            # recompila aquí, sin segunda puerta ni rechazo.
            if _sha_binario(skill) != foto["head"]:
                try:
                    recompilar(_git, skill)
                except Exception as exc:
                    # R2: no silenciar el fallo; avisar al PO una vez por head,
                    # sin lanzar: la acción sigue, como el resto de `verificar`.
                    detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
                    _avisar_bloqueo(enviar, raiz_buzon,
                                    "binario de la skill viejo: %s" % detalle,
                                    sha=foto["head"])
            return None
        n = foto["atras"]
        if foto["rama"] != RAMA_ESPERADA and foto.get("esperado") == foto["remoto"]:
            # La skill está en origin/main y quien invoca lo hace desde un
            # checkout en otra rama (worktree dev/…): la rama del invocador
            # no es la de la skill, así que no hay atraso que avisar (M-2934,
            # falso «skill atrasada»). No se toca el checkout ajeno.
            if salida is not None:
                salida["resultado"] = "al día"
            return None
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
            if salida is not None:
                salida["resultado"] = "bloqueado: %s" % causa
            return mensaje
        destino, retenida = _destino(_git, skill, foto, forzar)
        if retenida is not None:
            mensaje = _MENSAJE_RETENIDA % (retenida[:12], foto["remoto"][:12])
            _avisar_bloqueo(enviar, raiz_buzon, mensaje, sha=retenida)
            if salida is not None:
                salida["resultado"] = "retenida %s" % retenida[:12]
        if destino == foto["head"]:
            return None
        try:
            nuevo = avanzar(_git, skill, foto["remoto"], destino=destino)
        except Exception as exc:
            detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
            mensaje = _MENSAJE_ATRASADA % (n, "no se pudo avanzar: %s" % detalle)
            _avisar_bloqueo(enviar, raiz_buzon, mensaje, sha=foto["remoto"])
            if salida is not None:
                salida["resultado"] = "no se pudo avanzar"
            return mensaje
        if salida is not None and retenida is None:
            salida["resultado"] = "avanzó %s" % nuevo[:12]
        _avisar_actualizada(enviar, buzones, raiz_buzon, _git, skill,
                            foto["head"], nuevo)
        argv = [sys.executable, os.path.join(skill, "scripts", "relay.py"), "proyectos",
                "reconciliar"]
        try:
            reconciliar(argv)
        except Exception:
            pass
        return None


def sincronizar(git=None, skill: str | None = None, enviar=None, buzones=None,
                raiz_buzon: str | None = None, en_binario: bool | None = None,
                reconciliar=None, *, forzar: bool = False,
                consumidor: bool = False, salida: dict | None = None) -> str | None:
    """Único punto de avance de la skill instalada: fetch + `verificar()`.

    Trae `origin/main` al clon de la skill y delega en `verificar()` el
    fast-forward limpio (D-3b), los avisos a sesiones y el rechazo con aviso
    al PO (una vez por sha). Best-effort: si el fetch falla devuelve un mensaje
    para el log del llamador, sin lanzar. En modo binario no hay checkout que
    sincronizar: no-op.

    Como consumidor del reloj (`consumidor=True`) mira primero los `.merge.lock`
    de las gestiones registradas: con un merge en curso sale sin fetch y anota
    `omitido: merge en curso`. El lock del clon se sostiene durante fetch +
    `verificar()`, bloqueante y acotado por el `timeout=120` de `_corre` de
    quien lo tiene; el post-merge de `mergear` nunca pierde su avance. `forzar`
    (D3) llega a origin/main sin mirar el libro de gate.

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
    if salida is None:
        salida = {}
    raiz = (raiz_buzon or _raiz_buzon()) if consumidor else raiz_buzon
    t0 = None
    if consumidor:
        try:
            import launcher.background_cost as costo_fondo
            t0 = costo_fondo.ahora_ms()
        except Exception:
            pass
        try:
            en_merge = _merge_en_curso()
        except Exception:
            en_merge = False
        if en_merge:
            _anotar_costo(raiz, t0, "omitido: merge en curso")
            return None
    with _candado_clon(_git, skill, bloqueante=True):
        try:
            _git(skill, "fetch", "origin", refmain.NOMBRE)
        except Exception as exc:
            detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
            mensaje = "skill sin sincronizar: fetch de origin/main falló (%s)" % detalle
            _anotar_costo(raiz, t0, mensaje)
            return mensaje
        rechazo = verificar(git=_git, skill=skill, enviar=enviar, buzones=buzones,
                            raiz_buzon=raiz_buzon, en_binario=False,
                            reconciliar=reconciliar, forzar=forzar,
                            candado_tenido=True, salida=salida)
    if consumidor:
        _anotar_costo(raiz, t0, salida.get("resultado", "al día"))
    return rechazo


def main(argv: list[str]) -> int:
    """`relay skill_al_dia <inbox> [--forzar]`: sincroniza e imprime el resultado."""
    args = [a for a in argv if a != "--forzar"]
    raiz = args[0] if args else _raiz_buzon()
    if raiz is None:
        print("skill_al_dia: falta la ruta del buzón", file=sys.stderr)
        return 2
    salida: dict = {}
    rechazo = sincronizar(raiz_buzon=raiz, forzar="--forzar" in argv,
                          consumidor=True, salida=salida)
    print(rechazo or salida.get("resultado") or "skill al día")
    return 0


# --- GATE-PROCESO-ESTABLE -------------------------------------------------
# El hijo del gate corre sobre una instantánea inmutable de la skill: si la
# skill avanza a mitad de corrida, un módulo viejo en `sys.modules` no convive
# con otro nuevo leído del checkout (G-907). Todo best-effort: sin SHA, en modo
# binario o si falla el archive, el hijo corre desde la ruta del módulo y se anota el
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
            raise ValueError("sin HEAD de skill instalada")
        if _es_binario():
            raise ValueError("modo binario (relay.pyz)")
        skill = _skill_dir()
        _corre(skill, "rev-parse", "--git-dir")  # fail-open si no es checkout
        import core.projects as proyectos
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
                fcntl.flock(f, fcntl.LOCK_SH)
                yield
        return str(ruta), "", usar()
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        return None, "instantánea no disponible (%s)" % detalle, contextlib.nullcontext()


# CORTE-CAPAS-FONDO R3: solo lee /tmp y argv; bajó a capa 0 sin copia.
huerfano = _fondo.huerfano




if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
