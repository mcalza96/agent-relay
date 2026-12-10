#!/usr/bin/env python3
"""Layers 2-3 of SKILL-AL-DIA, thin bridge over the relay binary (RUST-56).

Single point (SKILL-SIGUE-MAIN): `sincronizar()` fetches origin/main in the
skill clone and delegates to `verificar()`. The check clock launches it as its
own consumer `relay skill_al_dia <inbox>`, and `mergear` calls it after every
merge; `relay <module>` keeps calling `verificar()` alone (last fetch, no net).

Decisions live in the binary (`skill.*` ops over `core/rust_puente.py`): this
module gathers the git state and performs the effects (fetch, merge, mailbox
sends). The compile, sign and publish of the binary run in the binary
(`skill.publish_binary`, RUST-FIRMA-ESTABLE). User-facing strings stay in
Spanish, like the behavior they preserve.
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

from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: low-level huerfano()
from core import paths as _paths  # repo paths: no __file__ of its own after the move
from core import rust_puente as _puente

sys.path.insert(0, str(_paths.SCRIPTS))
import core.roles as roles  # noqa: E402 -- single editing point of the role mailbox

REMOTO = refmain.REF
RAMA_ESPERADA = refmain.NOMBRE
REMITENTE = "relay"

_MENSAJE_ATRASADA = "[bloqueo] skill atrasada en %d commits y no se puede avanzar: %s"
_MARCA_BLOQUEO = ".skill-al-dia-bloqueo"
_MARCA_BINARIO = "relay-bin-head"  # HEAD the binary was published from, in the git-dir


class NoVerificable(Exception):
    """The skill cannot be compared: not a clone, no prior fetch, alien error."""


# `skill.publish_binary` compiles the release binary: under load it takes
# minutes, and the bridge's 60 s default rolled the skill back (2026-12-09).
_TOPE_S = {"skill.publish_binary": 900}


def _responder(op: str, carga: dict) -> dict:
    """One binary call: serialize, call, deserialize (no logic)."""
    carga = dict(carga)
    carga["op"] = op
    return _puente.llamar("motor", carga, timeout=_TOPE_S.get(op, 60))


def _corre(skill: str, *args: str) -> str:
    """Run a git in the skill (fetch included); ValueError on failure."""
    resultado = subprocess.run(["git", "-C", skill, *args], capture_output=True,
                               text=True, timeout=120)
    if resultado.returncode:
        detalle = (resultado.stderr or resultado.stdout).strip()
        raise ValueError("git %s: %s" % (" ".join(args), detalle))
    return resultado.stdout.strip()


def _es_binario() -> bool:
    """True when this relay runs from relay.pyz (DIST: no checkout to compare)."""
    from core import consumer
    return consumer._pyz_relay() is not None


def _skill_dir() -> str:
    from core import installation
    return str(installation.skill_dir())


def _raiz_buzon() -> str | None:
    """Inbox folder of the running project (cwd), or None when unresolvable."""
    try:
        import core.config as gestion
        buzon = gestion.inbox_root(os.getcwd())
    except Exception:
        return None
    return buzon if os.path.isdir(buzon) else None


def _con_actividad(raiz: str, buzon: str, ahora=None) -> bool:
    """WAKE-AGRUPADO: live order or own message in the last 24 h?

    A mailbox with no work does not re-read the skill: the notice only goes to
    whoever holds a live order (`records.vivo_para`) or wrote something in the
    last day. Best-effort: unmanageable data or unreadable data is no activity.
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
    """Mailboxes with a registered role session and activity: the skill notice.

    Only PO/PM-* (`pm_sessions.managed`) with an entry in `.pm-sessions.json`
    (`pm_sessions.registry`) and a live order or own message in 24 h
    (WAKE-AGRUPADO): dev mailboxes, system ones, inactive ones and any other
    harness without a role session stay out.
    """
    import messaging.mailbox as inbox
    import wakeup.sessions as pm_sessions
    registro = pm_sessions.registry(raiz)
    return [b for b in inbox.mailboxes(raiz)
            if pm_sessions.managed(b) and b in registro and _con_actividad(raiz, b)]


def _reemplazar_avisos_anteriores(raiz: str, buzon: str, mid: str | None) -> None:
    """WAKE-AGRUPADO: previous unread skill notices stand replaced.

    Uses `ruteo.reemplazar` (the only one that marks the previous row as read
    and notes the replacement) so one mailbox never piles unread notices.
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
    # `_reemplazar_avisos_anteriores` needs the mid (WAKE-AGRUPADO).
    return ruteo.enviar(raiz, "resultado" if pm else "decision", REMITENTE,
                        texto, pm=pm)


def estado(git, skill: str) -> dict:
    """Local snapshot of the skill. Raises NoVerificable when uncomparable."""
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
        # The expected branch (local main), not the invoker's: whoever verifies
        # from a dev worktree does not measure their own branch (M-2934).
        esperado = git(skill, "rev-parse", refmain.LOCAL)
    except Exception:
        esperado = None
    limpio = not git(skill, "status", "--porcelain")
    atras = int(git(skill, "rev-list", "--count", head + ".." + remoto))
    adelante = int(git(skill, "rev-list", "--count", remoto + ".." + head))
    return {"head": head, "remoto": remoto, "rama": rama, "limpio": limpio,
            "atras": atras, "adelante": adelante, "esperado": esperado}


def _ruta_marca_binario(skill: str) -> Path | None:
    """The mark lives in the git-dir (like the lock): never dirties `status`."""
    entrada = Path(skill) / ".git"
    if entrada.is_dir():
        return entrada / _MARCA_BINARIO
    try:  # linked worktree: `.git` is a `gitdir: ...` file
        texto = entrada.read_text(encoding="utf-8").strip()
    except OSError:
        return None
    if not texto.startswith("gitdir: "):
        return None
    gitdir = Path(texto[len("gitdir: "):])
    return (gitdir if gitdir.is_absolute() else Path(skill) / gitdir) / _MARCA_BINARIO


def _marcar_binario(skill: str, sha: str) -> None:
    """Note the HEAD the binary was published from. Best-effort like the lock."""
    ruta = _ruta_marca_binario(skill)
    if ruta is None:
        return
    try:
        ruta.write_text(sha, encoding="utf-8")
    except OSError:
        pass


def _sha_binario(skill: str) -> str | None:
    """HEAD the binary was published from; None without a mark (manual pull)."""
    ruta = _ruta_marca_binario(skill)
    if ruta is None:
        return None
    try:
        return ruta.read_text(encoding="utf-8").strip()
    except OSError:
        return None


def avanzar(git, skill: str, remoto: str, destino: str | None = None) -> str:
    """Advance to the already-fetched ref (or green sha, P2) and publish the binary.

    When the publish fails, roll back to the previous head (`git reset
    --hard`) and raise: never a new skill without a binary. The compile,
    sign and install run in the relay binary (`skill.publish_binary`,
    RUST-FIRMA-ESTABLE); this bridge only gathers the git state.
    """
    viejo = git(skill, "rev-parse", "HEAD")
    git(skill, "merge", "--ff-only", destino or remoto)
    return _publicar(git, skill, viejo)


def _publicar(git, skill: str, viejo: str) -> str:
    """Publish the compiled, signed binary; roll back to `viejo` on failure."""
    import core.config as gestion
    if gestion.en_suite():
        # SUITE-SIN-HIJOS: no real processes under the suite; the mark still
        # moves so the freshness check sees this head as published.
        head = git(skill, "rev-parse", "HEAD")
        _marcar_binario(skill, head)
        return head
    try:
        respuesta = _responder("skill.publish_binary", {"skill": skill})
        aviso = (respuesta.get("notice") or "").strip()
        if aviso:
            print("skill publish: %s" % aviso, file=sys.stderr)
    except Exception:
        git(skill, "reset", "--hard", viejo)
        raise
    head = git(skill, "rev-parse", "HEAD")
    _marcar_binario(skill, head)
    return head


def recompilar(git, skill: str) -> str:
    """Publish the binary of the current HEAD without merging (manual-pull way out).

    Shares `_publicar` with `avanzar`: same rollback and same mark, no second
    advance door.
    """
    return _publicar(git, skill, git(skill, "rev-parse", "HEAD"))


def _ya_avisado(raiz: str, sha: str) -> bool:
    """True when the PO was already warned about this origin/main sha."""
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
    """Warn the PO once per sha (no noisy retry on every pass)."""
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
    try:
        diff = git(skill, "diff", "--name-only", viejo, nuevo)
    except Exception:
        return
    try:
        mds = _responder("skill.mds", {"diff": diff})["mds"]
    except Exception:
        return
    if not mds:
        return
    try:
        texto = _responder("skill.texto", {"sha": nuevo, "mds": mds})["texto"]
    except Exception:
        return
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


# --- check-clock consumer (SKILL-AL-DIA-TRAS-MERGE) -------------------------
# The clone lock is the innermost: taken inside `.merge.lock` and
# `.barrido.lock`; no other lock is taken inside it.


def _ruta_candado(git, skill: str) -> str | None:
    """`<git-dir>/skill_al_dia.lock`; fail-open when the git-dir won't resolve."""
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
    """Clone flock: non-blocking from `relay`, blocking when syncing."""
    ruta = _ruta_candado(git, skill)
    if ruta is None:
        yield True
        return
    try:
        candado = open(ruta, "a+")
    except OSError:
        yield True  # fail-open, like `sweep._exclusivo`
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
    """True when any registered gestion holds its `.merge.lock`."""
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
    """Registered repo authorizing `installation.modo_auto_hospedado` or the same remote."""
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


def _destino(git, skill: str, foto: dict, forzar: bool) -> tuple[str, str | None, str]:
    """(sha to advance to, held sha or None, hold notice). P1 without a readable book."""
    cadena: list[str] = []
    filas: list = []
    project = None
    if not forzar:
        try:
            project = _proyecto_fuente(git, skill)
        except Exception:
            project = None
        if project is not None:
            try:
                cadena = [s.strip() for s in git(skill, "rev-list", "--first-parent",
                                                "%s..%s" % (foto["head"], foto["remoto"]))
                          .splitlines() if s.strip()]
            except Exception:
                cadena = []
            if cadena:
                try:
                    from gate import runner as gate
                    filas = gate._filas_gate(project)
                except Exception:
                    filas = []
    respuesta = _responder("skill.destino", {
        "head": foto["head"], "remoto": foto["remoto"], "forzar": forzar,
        "cadena": cadena, "filas": filas,
    })
    return respuesta["destino"], respuesta.get("retenida"), respuesta.get("mensaje") or ""


def _anotar_costo(raiz: str | None, t0: float | None, resultado: str) -> None:
    """One `tarea: skill` row in `costo_fondo`; best-effort."""
    if raiz is None or t0 is None:
        return
    try:
        import launcher.background_cost as costo_fondo
        costo_fondo.anotar("skill", raiz, t0, resultado)
    except Exception:
        pass


def verificar(git=None, skill: str | None = None, enviar=None, buzones=None,
              raiz_buzon: str | None = None, en_binario: bool | None = None,
              *, forzar: bool = False,
              candado_tenido: bool = False, salida: dict | None = None) -> str | None:
    """Layer-2 gate (+ layer 3 and reconcile on update). None means go.

    Compares the installed skill against refs/remotes/origin/main without net.
    When behind and the advance is a clean fast-forward, it updates itself,
    tells every managed active session (layer 3) and returns None. When it
    cannot advance, it returns the rejection message («skill atrasada en N
    commits y no se puede avanzar: <causa>») and tells the PO. All
    best-effort: what cannot be compared or told never blocks the action.

    From `relay` the clone flock is non-blocking: when another process is
    advancing it returns None without looking at `status` or warning.
    `sincronizar()` already holds the lock and passes `candado_tenido=True`.
    Under P2 the destination is the newest tree with a green gate; `forzar`
    reaches origin/main. `salida` (optional) leaves the result for the
    consumer cost row.

    The parameters are the seam for tests (git and mailbox doubles, no real
    processes): `git(skill, *args) -> output`, `enviar(raiz, to, texto)`,
    `buzones(raiz) -> [names]`. RETIRE-FONDO: nothing is reinstalled after
    an advance; the motor restarts itself on a new binary.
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
        respuesta = _responder("skill.decidir", {"foto": foto, "marca": _sha_binario(skill)})
        decision = respuesta.get("decision")
        if decision == "al_dia":
            if respuesta.get("recompilar"):
                # SKILL-BIN-SUCIO: a manual `pull` leaves the new HEAD with the
                # old binary (or none). The mark detects it and recompiles
                # here, with no second door and no rejection.
                try:
                    recompilar(_git, skill)
                except Exception as exc:
                    # R2: never silence the failure; warn the PO once per head,
                    # without launching: the action goes on, like the rest.
                    detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
                    try:
                        aviso = _responder("skill.binario_viejo",
                                           {"detalle": detalle})["mensaje"]
                    except Exception:
                        aviso = "binario de la skill viejo: %s" % detalle
                    _avisar_bloqueo(enviar, raiz_buzon, aviso, sha=foto["head"])
            return None
        if decision == "silencio":
            return None
        if decision == "rechazo":
            causa = respuesta.get("causa") or ""
            mensaje = respuesta.get("mensaje") or ""
            _avisar_bloqueo(enviar, raiz_buzon, mensaje, sha=foto["remoto"])
            if salida is not None:
                salida["resultado"] = "bloqueado: %s" % causa
            return mensaje
        destino, retenida, mensaje_retenida = _destino(_git, skill, foto, forzar)
        if retenida is not None:
            _avisar_bloqueo(enviar, raiz_buzon, mensaje_retenida, sha=retenida)
            if salida is not None:
                salida["resultado"] = "retenida %s" % retenida[:12]
        if destino == foto["head"]:
            return None
        try:
            nuevo = avanzar(_git, skill, foto["remoto"], destino=destino)
        except Exception as exc:
            detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
            mensaje = _MENSAJE_ATRASADA % (foto["atras"], "no se pudo avanzar: %s" % detalle)
            _avisar_bloqueo(enviar, raiz_buzon, mensaje, sha=foto["remoto"])
            if salida is not None:
                salida["resultado"] = "no se pudo avanzar"
            return mensaje
        if salida is not None and retenida is None:
            salida["resultado"] = "avanzó %s" % nuevo[:12]
        _avisar_actualizada(enviar, buzones, raiz_buzon, _git, skill,
                            foto["head"], nuevo)
        return None


def _checkout_principal(raiz_buzon: str | None) -> str | None:
    """Main checkout owning this inbox (registry match on the gestion), or None.

    The inbox lives in `<gestion>/inbox`; the owning checkout is the
    registered repo whose gestion resolves to the same folder. Best-effort:
    an unresolvable checkout never blocks the skill sync.
    """
    if not raiz_buzon:
        return None
    try:
        import core.projects as proyectos
        inbox = os.path.abspath(raiz_buzon.rstrip(os.sep))
        if os.path.basename(inbox) == "inbox":
            gestion = os.path.realpath(os.path.dirname(inbox))
        else:
            gestion = os.path.realpath(inbox)
        for entry in proyectos.lista():
            repo, declarada = entry.get("repo"), entry.get("gestion")
            if repo and declarada and os.path.realpath(declarada) == gestion:
                return repo
    except Exception:
        pass
    return None


def _avanzar_checkout_principal(project: str) -> str:
    """Bring the main checkout to `origin/main`; returns one line to report.

    Runs the `skill.checkout_avanzar` bridge op (fetch + `merge --ff-only`,
    never touching local changes). Best-effort: any failure is a notice,
    never an exception.
    """
    try:
        respuesta = _responder("skill.checkout_avanzar", {"project": project})
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        return "checkout principal sin sincronizar: %s" % detalle
    aviso = (respuesta.get("notice") or "").strip()
    if aviso:
        return aviso
    avance = (respuesta.get("advance") or "").strip()
    if avance:
        return "checkout principal avanzó a %s" % avance[:12]
    return "checkout principal al día"


def sincronizar(git=None, skill: str | None = None, enviar=None, buzones=None,
                raiz_buzon: str | None = None, en_binario: bool | None = None,
                *, forzar: bool = False,
                consumidor: bool = False, salida: dict | None = None) -> str | None:
    """Single advance point of the installed skill: fetch + `verificar()`.

    Fetches `origin/main` into the skill clone and delegates to `verificar()`
    the clean fast-forward (D-3b), the session notices and the rejection with
    a PO notice (once per sha). Best-effort: when the fetch fails it returns a
    message for the caller log, without raising. In binary mode there is no
    checkout to sync: no-op.

    As a clock consumer (`consumidor=True`) it first looks at the `.merge.lock`
    of the registered gestiones: with a merge running it leaves without fetch
    and notes `omitido: merge en curso`. Under `forzar` it also brings the
    main checkout owning the inbox to `origin/main` (fetch + `merge --ff-only`
    through `skill.checkout_avanzar`, never touching local changes): after a
    manual merge the shared checkout no longer stays behind with a broken
    config. A merge in course still skips everything. The clone lock is held
    during fetch + `verificar()`, blocking and bounded by the `timeout=120`
    of whoever holds `_corre`; the post-merge of `mergear` never loses its
    advance. `forzar` (D3) reaches origin/main without reading the gate book.

    The parameters are the seam for tests (git and mailbox doubles, no real
    processes or net).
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
    if forzar:
        try:
            buzon = raiz_buzon if raiz_buzon is not None else _raiz_buzon()
        except Exception:
            buzon = None
        project = _checkout_principal(buzon)
        if project is not None:
            salida["principal"] = _avanzar_checkout_principal(project)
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
                            forzar=forzar,
                            candado_tenido=True, salida=salida)
    if consumidor:
        _anotar_costo(raiz, t0, salida.get("resultado", "al día"))
    return rechazo


def main(argv: list[str]) -> int:
    """`relay skill_al_dia <inbox> [--forzar]`: sync and print the result."""
    args = [a for a in argv if a != "--forzar"]
    raiz = args[0] if args else _raiz_buzon()
    if raiz is None:
        print("skill_al_dia: falta la ruta del buzón", file=sys.stderr)
        return 2
    salida: dict = {}
    rechazo = sincronizar(raiz_buzon=raiz, forzar="--forzar" in argv,
                          consumidor=True, salida=salida)
    print(rechazo or salida.get("resultado") or "skill al día")
    if salida.get("principal"):
        print(salida["principal"])
    return 0


# --- GATE-PROCESO-ESTABLE -------------------------------------------------
# The gate child runs on an immutable snapshot of the skill: when the skill
# advances mid-run, an old module in `sys.modules` never meets a new one read
# from the checkout (G-907). All best-effort: without SHA, in binary mode or
# when the archive fails, the child runs from the module path and the reason
# is noted. No gate ever stops for this.


def _podar(base, usar):
    """Drop foreign snapshots older than 24 h with no child using them."""
    try:
        _responder("skill.snapshot", {
            "base": str(base), "sha": usar.name, "ahora": time.time()})
    except Exception:
        pass


def instantanea(sha):
    """(path|None, reason, contextmanager) for the gate child.

    `git archive <sha>` is extracted into a sibling temp dir and renamed to
    `<machine root>/skill/<sha12>`; an existing one is reused. The
    contextmanager keeps the use alive while the child runs. Never raises.
    """
    try:
        if not sha:
            raise ValueError("sin HEAD de skill instalada")
        if _es_binario():
            raise ValueError("modo binario (relay.pyz)")
        skill = _skill_dir()
        _corre(skill, "rev-parse", "--git-dir")  # fail-open when not a checkout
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


# CORTE-CAPAS-FONDO R3: only reads /tmp and argv; down to layer 0 with no copy.
huerfano = _fondo.huerfano




if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
