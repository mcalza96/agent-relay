"""Vigilancia del nucleo contra el puerto (paso 3 WAKE-PUERTO).

Toda la politica de vigilancia vive aqui y corre contra un harness del
puerto (`scripts/harness.py`): el nucleo decide que es un turno trabado,
cuando cancelar una pregunta, cuando borrar y a quien avisar; el adapter
solo ejecuta primitivas. Los numeros salen de `umbrales.json`
(`umbrales.leer`); el adapter nunca recibe un umbral ni decide uno.

Cobertura (misma politica que el driver anterior, adaptada al puerto):

- `vigilar_turnos`: turno dev busy sin actividad mas alla de
  `dp_turno_sin_tokens_s`: primer cuelgue se corta con `interrumpir` y se
  reintenta con `enviar`; el segundo avisa `[bloqueo]` al PM sin reintentar.
- `avisar_busy_largo`: busy con herramienta en curso mas alla de
  `busy_largo_min`: solo avisa a PO y al asistente, nunca corta.
- `barrer_forms_colgados`: forms con mas de `FORM_TOPE_MIN` min se cancelan
  con `cancelar_pregunta` sin cortar el turno; despues se entrega y se avisa.
- `avisar_terminados`: el dev terminado (muerte o idle/inactiva informada
  por el adapter) sin `.delivery` ni entrega propia a su PM avisa `[encargo]`
  al PM una vez (`.aviso-dev`) con su evidencia: commits que hizo, fila en
  reported o artefacto, candados que tocó y motivo colgado con el id del job.
- `reap_borrados`: archiva y borra devs procesados e inactivos y PMs
  reemplazados, solo sin actividad en la ventana (`inactividad_min`).

Lo no soportado se declara: cada funcion devuelve una linea que lo dice y
no finge la capacidad ausente (`NoSoportado`). Sin reloj que medir (ultimo
turno sin `cuando`) no se prueba nada: ante la duda no se toca.

Solo stdlib mas el nucleo (`inbox`, `pm_sessions`, `umbrales`,
`wake_nucleo`). No nombra ningun harness.

La evidencia de entrega que el puerto trae: comandos de shell del ultimo
turno (un `inbox send --to <su PM>` hecho por la sesion), commits que hizo
la sesion, fila en reported o artefacto esperado. El aviso los cita, con los
candados que tocaron esos commits y el motivo colgado si un job en segundo
plano quedo sin cierre mas alla del tope.
"""
from __future__ import annotations

import datetime
import fcntl
import glob
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import al_dueno  # noqa: E402
import candados  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import roles  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402
import barrido  # noqa: E402

VIGILANTE_CONTINUA = ("Vigilante de turnos: tu turno llevaba {min} min sin tokens nuevos "
                      "y fue interrumpido para no quemar el ticket. Continúa exactamente "
                      "desde donde quedaste, sin repetir trabajo ya hecho.")

FORM_TOPE_MIN = 5

BUSY_LARGO_MARCA = ".busy-largo-avisado"
FORM_MARCA = ".form-colgado-avisado"
BORRADOS_LOCK = ".borrados.lock"


def _iso_a_ms(iso) -> int | None:
    """ms de epoch desde un iso del puerto, o None sin reloj que medir."""
    if not iso or not isinstance(iso, str):
        return None
    try:
        return int(datetime.datetime.fromisoformat(
            iso[:-1] + "+00:00" if iso.endswith("Z") else iso).timestamp() * 1000)
    except ValueError:
        return None


def _ahora(ahora_ms: int | None) -> int:
    return ahora_ms if ahora_ms is not None else umbrales.ahora_ms()


def _gestion(root: str) -> str:
    """La gestion a la que pertenece el buzon (por defecto, su carpeta padre)."""
    return os.path.dirname(os.path.abspath(root)) if os.path.basename(
        os.path.abspath(root)) == "inbox" else os.path.abspath(root)


def _lanzar_pm(root: str) -> dict:
    """{sid: pm} del log de lanzamientos de este buzon (sin el, nada es de aqui)."""
    out: dict = {}
    try:
        with open(os.path.join(root, ".lanzar", "log"), encoding="utf-8") as f:
            for line in f:
                try:
                    e = json.loads(line.strip())
                except ValueError:
                    continue
                if isinstance(e, dict) and e.get("session"):
                    out[e["session"]] = e.get("pm")
    except FileNotFoundError:
        pass
    return out


def _buzones(h, root: str, sesiones=None) -> dict:
    """{sid: buzon} de las sesiones relay del puerto."""
    if sesiones is None:
        sesiones = h.sesiones(root)
    return {s["id"]: s.get("buzon") for s in sesiones if s.get("id")}


def _registradas(root: str) -> dict:
    """{sid: buzon} de las sesiones principales registradas (nunca se tocan)."""
    return {e["id"]: pm for pm, e in pm_sessions.registry(root).items()
            if isinstance(e, dict) and e.get("id")}


def _reportado(ticket: str | None, gr: str) -> bool:
    """Fila en reported para el ticket (solo lectura, gestion-aware)."""
    if not ticket or ticket == "?":
        return False
    for pat in (os.path.join(gr, "epic-*", "STATUS.md"),
                os.path.join(gr, "epic-*", "STATUS-*.md")):
        for path in glob.glob(pat):
            try:
                with open(path, encoding="utf-8") as f:
                    for line in f:
                        if ticket in line and "reported" in line.lower():
                            return True
            except OSError:
                continue
    return False


def _artefacto(ticket: str | None, sid: str, root: str, gr: str) -> bool:
    """Artefacto esperado del log o reporte canonico por ticket."""
    if ticket and ticket != "?":
        for pat in (os.path.join(gr, "epic-*", "reports", f"{ticket}.md"),
                    os.path.join(gr, "epic-*", "reports", f"{ticket}.*")):
            if glob.glob(pat):
                return True
    for sid_, exp in wake_nucleo._load_log_expected(root).items():
        if sid_ != sid or not exp:
            continue
        if "*" in exp:
            if glob.glob(os.path.join(gr, exp)):
                return True
        else:
            p = exp if os.path.isabs(exp) else os.path.join(gr, exp)
            if os.path.exists(p) or glob.glob(os.path.join(gr, exp)):
                return True
    return False


def vigilar_turnos(h, root: str, en_seco: bool = False,
                   ahora_ms: int | None = None, sesiones=None) -> list[str]:
    """Corta turnos dev colgados: busy sin actividad mas alla del umbral.

    Primer cuelgue: `interrumpir` + 1 reintento con `enviar`; segundo:
    `[bloqueo]` al PM sin reintentar. Solo devs lanzados en este buzon
    (nunca sesiones registradas) y nunca con una herramienta en curso. Cada
    corte queda en `.vigilante-turnos.log`, igual que antes.
    """
    umbral = umbrales.leer(root)["dp_turno_sin_tokens_s"]
    ahora = _ahora(ahora_ms)
    protegidas = set(_registradas(root))
    _lanzar = _lanzar_pm(root)
    lanzados = set(wake_nucleo._load_log_sids(root)) | set(_lanzar)
    if not lanzados:
        return []
    try:
        buzones = _buzones(h, root, sesiones)
    except puerto.NoSoportado as e:
        return [f"vigilar_turnos omitido: sin soporte ({e})"]
    cands: list[tuple[str, str, float]] = []
    for sid in sorted(lanzados):
        if sid in protegidas:
            continue  # sesion registrada de PM/PO: nunca se toca
        try:
            est = h.estado(sid)
        except KeyError:
            continue  # desaparecida: nada que cortar
        if not isinstance(est, dict) or est.get("estado") != "ocupada":
            continue  # idle o muerta: nada colgado
        marca = _iso_a_ms(est.get("desde"))
        if marca is None or (ahora - marca) / umbrales.MS_POR_SEG <= umbral:
            continue
        try:
            turno = h.ultimo_turno(sid)
        except puerto.NoSoportado as e:
            return [f"vigilar_turnos omitido: sin soporte historial ({e})"]
        except KeyError:
            continue
        if (turno.get("herramientas") or []) if isinstance(turno, dict) else []:
            continue  # una herramienta legitima sigue en curso
        cuando = _iso_a_ms(turno.get("cuando")) if isinstance(turno, dict) else None
        if cuando is None:
            continue  # sin reloj que medir
        sin_s = (ahora - cuando) / umbrales.MS_POR_SEG
        if sin_s <= umbral:
            continue  # actividad fluyendo
        cands.append((sid, buzones.get(sid) or _lanzar_pm(root).get(sid) or roles.po(root), sin_s))
    lines: list[str] = []
    for sid, pm, sin_s in cands:
        minutos = round(sin_s / umbrales.SEG_POR_MIN)
        previa = wake_nucleo._accion_previa(root, sid)
        if previa == "bloqueo":
            continue  # ya avisado: sin spam de [bloqueo]
        if previa is None:
            if en_seco:
                try:
                    puerto.exigir(h.capacidades, puerto.INTERRUMPIR, "interrumpir")
                    lines.append(f"cortaría {sid} ({pm}): turno dev sin tokens {minutos} min, primer cuelgue")
                except puerto.NoSoportado:
                    lines.append(f"bloquearía {sid} ({pm}): sin tokens {minutos} min, sin soporte interrumpir")
                continue
            try:
                res = h.interrumpir(sid)
            except puerto.NoSoportado:
                if en_seco:
                    lines.append(f"bloquearía {sid} ({pm}): sin tokens {minutos} min, sin soporte interrumpir")
                    continue
                lines.append(f"corte omitido {sid}: sin soporte interrumpir, se avisa al PM")
                try:
                    inbox.send(root, pm, "vigilante",
                               f"[bloqueo] {sid}: turno dev sin tokens nuevos ({minutos} min) "
                               f"y este harness no soporta interrumpir. Revisa la sesión o reasígnala.")
                except Exception as e:
                    lines.append(f"bloqueo falló {sid}: {e}")
                    continue
                wake_nucleo._registrar_vigilante(root, sid, sin_s, "bloqueo",
                                                 "sin soporte interrumpir, avisado")
                lines.append(f"{pm} {sid}: sin tokens {minutos} min, [bloqueo] sin corte (sin soporte)")
                continue
            except puerto.SesionMuerta:
                continue
            except Exception as e:
                lines.append(f"corte falló {sid}: {e}")
                continue
            try:
                h.enviar(sid, VIGILANTE_CONTINUA.format(min=minutos))
                detalle = f"corte ok ({res}), reintento enviado"
            except (puerto.SesionOcupada, puerto.SesionMuerta):
                detalle = f"corte ok ({res}), reintento omitido (turno en curso o sesion muerta)"
            except puerto.NoSoportado:
                detalle = f"corte ok ({res}), reintento sin soporte enviar"
            except Exception as e:
                detalle = f"corte ok ({res}), reintento falló: {e}"
            wake_nucleo._registrar_vigilante(root, sid, sin_s, "corte", detalle)
            lines.append(f"{pm} {sid}: turno dev cortado sin tokens {minutos} min, reintento enviado")
        else:  # previa == "corte": el reintento tambien se colgo
            if en_seco:
                lines.append(f"bloquearía {sid} ({pm}): segundo cuelgue sin tokens {minutos} min")
                continue
            try:
                inbox.send(root, pm, "vigilante",
                           f"[bloqueo] {sid}: turno dev colgado otra vez sin tokens nuevos "
                           f"({minutos} min desde la última actualización, tras 1 corte y 1 reintento). "
                           f"Revisa la sesión o reasígnala; no hay tercer intento.")
            except Exception as e:
                lines.append(f"bloqueo falló {sid}: {e}")
                continue
            wake_nucleo._registrar_vigilante(root, sid, sin_s, "bloqueo", "segundo cuelgue, sin reintento")
            lines.append(f"{pm} {sid}: segundo cuelgue sin tokens {minutos} min, [bloqueo] sin reintento")
    return lines


def avisar_busy_largo(h, root: str, en_seco: bool = False,
                      ahora_ms: int | None = None, sesiones=None) -> list[str]:
    """Avisa a PO y al asistente de cada busy con herramienta en curso mas alla de
    `busy_largo_min`, sin abortar ni cortar nada. Un aviso por sesion/tool/
    inicio; la marca se poda cuando la sesion deja busy."""
    ahora = _ahora(ahora_ms)
    tope = umbrales.leer(root)["busy_largo_min"]
    try:
        if sesiones is None:
            sesiones = h.sesiones(root)
    except puerto.NoSoportado as e:
        return [f"busy largo omitido: sin soporte ({e})"]
    cands: list[tuple] = []
    busy: set[str] = set()
    for s in sesiones:
        sid = s.get("id")
        if not sid:
            continue
        try:
            est = h.estado(sid)
        except KeyError:
            continue
        if not isinstance(est, dict) or est.get("estado") != "ocupada":
            continue  # idle o muerta: nada trabado
        busy.add(sid)
        try:
            turno = h.ultimo_turno(sid)
        except puerto.NoSoportado as e:
            return [f"busy largo omitido: sin soporte historial ({e})"]
        except KeyError:
            continue
        for herr in (turno.get("herramientas") or []) if isinstance(turno, dict) else []:
            if not isinstance(herr, dict):
                continue
            inicio = _iso_a_ms(herr.get("inicio"))
            if inicio is None:
                continue
            mins = (ahora - inicio) / umbrales.MS_POR_MIN
            if mins < tope:
                continue
            cands.append((sid, s.get("buzon") or roles.po(root), herr.get("tool") or "desconocida",
                          inicio, mins))
    asis = al_dueno.asistente(root)
    try:
        with open(os.path.join(root, BUSY_LARGO_MARCA), encoding="utf-8") as f:
            vistas = {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        vistas = set()
    podadas = {k for k in vistas if k.split(" ", 1)[0] not in busy}
    if podadas and not en_seco:
        vistas -= podadas
    lines: list[str] = []
    nuevas: list[str] = []
    for sid, pm, tool, inicio, mins in sorted(cands):
        clave = f"{sid} {tool} {inicio}"
        if clave in vistas:
            continue
        if en_seco:
            lines.append(f"avisaría {sid} ({pm}): tool {tool} en running"
                         f" hace {mins:.0f} min, sin abortar")
            continue
        texto = (f"[bloqueo] {sid} ({pm}): tool {tool} en running hace {mins:.0f} min"
                 f" (>{tope} min), el turno sigue busy. No se aborta:"
                 " revisa la sesión.")
        try:
            inbox.send(root, roles.po(root), "barrido", texto)
        except Exception as e:
            lines.append(f"aviso falló {sid} (PO): {e}")
            continue
        try:
            inbox.send(root, asis, "barrido", texto)
        except Exception as e:
            lines.append(f"aviso falló {sid} ({asis}): {e}")
            continue
        nuevas.append(clave)
        vistas.add(clave)
        lines.append(f"{sid} ({pm}): tool {tool} en running hace {mins:.0f} min,"
                     f" avisado a PO y {asis} sin abortar")
    if not en_seco and (nuevas or podadas):
        try:
            with open(os.path.join(root, BUSY_LARGO_MARCA), "w", encoding="utf-8") as f:
                for clave in sorted(vistas):
                    f.write(clave + "\n")
        except OSError:
            pass
    return lines


def barrer_forms_colgados(h, root: str, en_seco: bool = False,
                          ahora_ms: int | None = None,
                          entregar=None, sesiones=None) -> list[str]:
    """Cancela forms con mas de `FORM_TOPE_MIN` min sin cortar el turno,
    entrega los no leidos y avisa a PO y al asistente.

    Solo devs y sesiones PM registradas; otro rol no se cancela y se avisa.
    `entregar(sid, buzon)` la pone el adapter (por defecto no hay entrega: el
    turno sigue en curso y el puerto prohibe interferirlo).
    """
    ahora = _ahora(ahora_ms)
    registradas = _registradas(root)
    try:
        if sesiones is None:
            sesiones = h.sesiones(root)
    except puerto.NoSoportado as e:
        return [f"forms omitidos: sin soporte ({e})"]
    candidatas: list[tuple] = []
    for s in sesiones:
        sid = s.get("id")
        if not sid:
            continue
        try:
            est = h.estado(sid)
        except KeyError:
            continue
        if not isinstance(est, dict) or est.get("estado") != "ocupada":
            continue  # idle o muerta: nada colgado
        try:
            forms = h.preguntas(sid)
        except puerto.NoSoportado as e:
            return [f"forms omitidos: sin soporte preguntas ({e})"]
        except KeyError:
            continue
        except Exception as e:
            candidatas.append((sid, s, None, f"listar falló: {e}"))
            continue
        for form in forms or []:
            if not isinstance(form, dict):
                continue
            fid = form.get("id")
            mins_desde = _iso_a_ms(form.get("desde"))
            if not fid or mins_desde is None:
                continue  # sin reloj no se prueba el tope
            mins = (ahora - mins_desde) / umbrales.MS_POR_MIN
            if mins < FORM_TOPE_MIN:
                continue
            candidatas.append((sid, s, (fid, mins), None))
    if not candidatas:
        return []
    try:
        with open(os.path.join(root, FORM_MARCA), encoding="utf-8") as f:
            vistas = {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        vistas = set()
    lines: list[str] = []
    nuevas: list[str] = []
    asis = al_dueno.asistente(root)
    for sid, s, hallazgo, error in candidatas:
        if error is not None:
            lines.append(f"{sid}: {error}")
            continue
        fid, mins = hallazgo
        buzon = s.get("buzon") or "?"
        gestionada = sid in registradas or s.get("rol") == "dev"
        if not gestionada:
            clave = f"sin-rol {sid} {fid}"
            if clave in vistas:
                continue
            texto = (f"[bloqueo] {sid} ({buzon}): form {fid} hace"
                     f" {mins:.0f} min sin rol dev/PM resoluble, no se cancela: revisa la sesión.")
            if en_seco:
                lines.append(f"avisaría {sid} ({buzon}): form hace {mins:.0f} min sin rol, sin cancelar")
                continue
            try:
                inbox.send(root, roles.po(root), "barrido", texto)
                inbox.send(root, asis, "barrido", texto)
            except Exception as e:
                lines.append(f"aviso falló {sid}: {e}")
                continue
            nuevas.append(clave)
            vistas.add(clave)
            lines.append(f"{sid} ({buzon}): form hace {mins:.0f} min sin rol, avisado a PO y {asis} sin cancelar")
            continue
        clave = f"cancelado {sid} {fid}"
        if clave in vistas:
            continue
        if en_seco:
            lines.append(f"cancelaría {sid} ({buzon}): form {fid} hace {mins:.0f} min, sin interrumpir")
            continue
        try:
            h.cancelar_pregunta(sid, fid)
        except puerto.NoSoportado as e:
            lines.append(f"cancelar omitido {sid} {fid}: sin soporte ({e})")
            continue
        except Exception as e:
            lines.append(f"cancelar falló {sid} {fid}: {e}")
            continue
        if entregar is not None:
            try:
                entregar(sid, buzon)
                entregado = ", no leídos entregados"
            except Exception as e:
                lines.append(f"entrega falló {sid} ({buzon}): {e}")
                continue
        else:
            entregado = ", no leídos en buzón (turno en curso)"
        texto = (f"[bloqueo] {sid} ({buzon}): form {fid} hace"
                 f" {mins:.0f} min cancelado sin interrumpir el turno{entregado}.")
        try:
            inbox.send(root, roles.po(root), "barrido", texto)
            inbox.send(root, asis, "barrido", texto)
        except Exception as e:
            lines.append(f"aviso falló {sid} (PO/{asis}): {e}")
            continue
        nuevas.append(clave)
        vistas.add(clave)
        lines.append(f"{sid} ({buzon}): form {fid} hace {mins:.0f} min cancelado,"
                     f" avisado a PO y {asis}{entregado}")
    if nuevas and not en_seco:
        try:
            with open(os.path.join(root, FORM_MARCA), "a", encoding="utf-8") as f:
                for clave in nuevas:
                    f.write(clave + "\n")
        except OSError:
            pass
    return lines


def _ultimo_mensaje(turno: dict) -> str:
    """Resumen del ultimo turno que el puerto trae, para el aviso al PM."""
    if not isinstance(turno, dict):
        return "(sin mensaje)"
    prompt = turno.get("prompt")
    if isinstance(prompt, str) and prompt.strip():
        return " ".join(prompt.split())[:400]
    shell = [c for c in (turno.get("shell") or []) if isinstance(c, str)]
    if shell:
        return " ".join(shell)[:400]
    return "(sin mensaje)"


def avisar_terminados(h, root: str, en_seco: bool = False,
                      ahora_ms: int | None = None, sesiones=None) -> list[str]:
    """Avisa al PM cuando un dev suyo termino sin escribirle: sesion muerta o
    idle/inactiva (lo que informe el adapter, sin codigo por harness), salvo
    que el dev ya le haya escrito a SU PM (`inbox send --to <su PM>`).

    El aviso dice «terminó y entregó sin avisarte» cuando hay entrega
    verificable (commits de la sesion, fila en reported o artefacto) y
    «terminó sin entregar» cuando no, con los commits, reported, candados
    tocados y motivo colgado con el id del job. Un solo aviso por sesion
    (`.aviso-dev` con flock). No edita STATUS."""
    lanzar = _lanzar_pm(root)
    if not lanzar:
        return []
    try:
        if sesiones is None:
            sesiones = h.sesiones(root)
        info = {s["id"]: s for s in sesiones if s.get("id")}
    except puerto.NoSoportado as e:
        return [f"terminados omitidos: sin soporte ({e})"]
    gr = _gestion(root)
    procesados = inbox.devs_procesados(root)
    candidatas_filtro = barrido.CANDIDATAS_REAP.get(root)
    pendientes = _pendientes(root) if candidatas_filtro is not None else set()
    u = umbrales.leer(root)
    ahora = _ahora(ahora_ms)
    # pedido id por sid, para mirar el recibo `.delivery` de cada dev
    _registros = inbox.launch_records(root)
    ids = {e.get("session"): e.get("id") for e in _registros
           if e.get("session") and e.get("id")}
    # repo de la app por sid, para buscar los commits donde viven (no en gr
    # hermano; 89c69be4). Sin project en el registro, sin alarma, como hoy.
    _repos = {e.get("session"): e.get("project") for e in _registros
              if e.get("session") and e.get("project")}
    # worktree del dev por sid: la regla por cwd lo necesita y el adapter no
    # siempre trae `directorio` (una sesion archivada ya no sale en sesiones).
    _dirs = {e.get("session"): e.get("directory") for e in _registros
             if e.get("session") and e.get("directory")}
    lines: list[str] = []
    for sid in sorted(lanzar):
        if sid in procesados:
            continue
        try:
            est = h.estado(sid)
        except KeyError:
            continue  # desaparecida sin aviso previo: igual que antes, se omite
        estado = est.get("estado") if isinstance(est, dict) else None
        inactiva = estado in ("inactiva", "idle")
        if estado != "muerta" and not inactiva:
            continue  # ocupada: sigue trabajando
        candidatas = barrido.CANDIDATAS_REAP.get(root)
        if candidatas is not None and sid not in candidatas and sid not in pendientes:
            continue  # sin cambio ni reintento pendiente desde la pasada previa
        s = info.get(sid, {})
        buzon = s.get("buzon") or lanzar.get(sid) or roles.po(root)
        ticket = s.get("ticket") or "?"
        try:
            turno = h.ultimo_turno(sid)
        except (puerto.NoSoportado, KeyError):
            turno = {}
        vivo_turno = isinstance(turno, dict) and bool(turno.get("cuando"))
        shell = (turno.get("shell") or []) if isinstance(turno, dict) else []
        # Solo cuenta el send dirigido a SU PM: `--to PO` o mencionar el
        # comando no es avisar (paridad con el reap antiguo).
        _quiere = re.compile(rf"--to[ =]['\"]?{re.escape(buzon)}\b")
        dijo = any(isinstance(c, str) and ("inbox.py send" in c or "inbox send" in c)
                   and _quiere.search(c) for c in shell)
        _commits = getattr(h, "commits", None)
        try:
            shas = list(_commits(sid)) if callable(_commits) else []
        except Exception:
            shas = []
        shas = [c for c in shas if isinstance(c, str)]
        reportado = _reportado(ticket if ticket != "?" else None, gr)
        entregado = dijo or bool(shas) or reportado or _artefacto(ticket, sid, root, gr)
        pedido = ids.get(sid)
        con_recibo = bool(pedido and os.path.exists(
            os.path.join(root, ".lanzar", pedido + ".delivery")))
        gate = ""
        if shas:
            repo = _repos.get(sid)
            try:
                touched = candados.removed(repo, shas) if repo else []
            except Exception:
                touched = []
            if touched:
                gate = (f" Candados tocados: {candados.summary(touched)} "
                        f"({' '.join(sorted({c for c, _, _ in touched}))});"
                        " justifícalo en el reporte o pide el OK del dueño antes de cerrar (regla 4).")
        pend = None
        _tp = getattr(h, "trabajo_pendiente", None)
        if callable(_tp):
            try:
                pend = _tp(sid)
            except Exception:
                pend = None
        colgado = ""
        if pend is not None:
            try:
                ultima = pend[1] or 0
            except (TypeError, IndexError):
                ultima = 0
            if ahora - ultima <= u["job_tope_ms"]:
                continue  # job fresco: espera su suite sin avisar ni marcar
            colgado = (f" Job {pend[0]} sin cierre hace {(ahora - ultima) / umbrales.MS_POR_MIN:.0f} min"
                       f" (tope {u['job_tope_ms'] // umbrales.MS_POR_MIN} min): se da por colgado.")
        if en_seco:
            if estado == "muerta" or (vivo_turno and not (entregado or con_recibo)):
                lines.append(f"avisaría {buzon} {sid} {ticket}: dev terminado "
                             f"({'entregó' if entregado else 'sin entregar'})")
            continue
        if dijo:
            # El dev ya le escribió a su PM: solo se marca, sin duplicar el
            # aviso; si tocó candados igual le llega el candado al PM.
            if gate:
                try:
                    inbox.send(root, buzon, "lanzador",
                               f"[encargo] {ticket}: session {sid}.{gate}")
                except Exception:
                    _marcar_pendiente(root, sid)
                    continue
            _procesar_dev(h, root, sid, buzon, s.get("directorio") or _dirs.get(sid))
            continue
        if inactiva and (not vivo_turno or con_recibo):
            # idle sin turno (recien lanzado) o con recibo: no abandono
            continue
        que = "terminó y entregó sin avisarte" if entregado else "terminó sin entregar"
        texto = (f"[encargo] {ticket} {que}: commits {' '.join(shas) or '—'} | session {sid} | "
                 f"reported: {'sí' if reportado else 'no'} | "
                 f"último mensaje: {_ultimo_mensaje(turno)}. "
                 f"Verifica y cierra o devuelve.{gate}")
        if colgado:
            texto += colgado
        try:
            inbox.send(root, buzon, "lanzador", texto)
        except Exception:
            _marcar_pendiente(root, sid)
            continue  # un envio fallido sigue pendiente: se reintenta la proxima pasada
        _procesar_dev(h, root, sid, buzon, s.get("directorio") or _dirs.get(sid))
        lines.append(f"{buzon} {sid} {ticket}: aviso lanzador")
    return lines


def _limpiar_dev(h, root: str, sid: str, buzon: str, directorio: str | None) -> None:
    """Regla común por cwd + `liberar` del puerto, una vez por dev terminado.

    Best-effort total: un fallo se anota en el log y nunca impide el aviso ni
    el cierre. Lo que pasó queda en `.wakes.log`, no en las líneas del aviso.
    """
    if directorio:
        try:
            res = wake_nucleo.terminar_procesos_worktree(directorio)
        except Exception as e:
            wake_nucleo.log(root, buzon, f"limpieza falló {sid} (dev terminado): {e}")
        else:
            for pid in res.get("terminados", []):
                wake_nucleo.log(root, buzon,
                                 f"limpieza {sid}: terminado {pid} (cwd en worktree)")
            for pid in res.get("siguen", []):
                wake_nucleo.log(root, buzon, f"limpieza falló {sid}: {pid} sigue vivo")
            for detalle in res.get("fallos", []):
                wake_nucleo.log(root, buzon, f"limpieza falló {sid}: {detalle}")
    try:
        soporta = puerto.LIBERAR in (h.capacidades or frozenset())
    except Exception:
        soporta = False
    if not soporta:
        return
    try:
        hecho = h.liberar(sid, directorio or "")
    except puerto.NoSoportado as e:
        wake_nucleo.log(root, buzon, f"liberación omitida {sid}: sin soporte ({e})")
    except Exception as e:
        wake_nucleo.log(root, buzon,
                         f"liberación falló {sid}: {e} (se avisa y se cierra igual)")
    else:
        wake_nucleo.log(root, buzon, f"liberado {sid}: {hecho if hecho else 'sin efecto'}")


def _procesar_dev(h, root: str, sid: str, buzon: str, directorio: str | None) -> None:
    """Limpieza y marca, una vez por dev: la regla por cwd y `liberar` corren
    en el mismo punto donde la sesión queda procesada."""
    _limpiar_dev(h, root, sid, buzon, directorio)
    _marcar_procesado(root, sid)


def _marcar_procesado(root: str, sid: str) -> None:
    """Anota el sid en `.aviso-dev` bajo lock (un aviso por sesion)."""
    path = os.path.join(root, ".lanzar", ".aviso-dev")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        vistos = {line.strip() for line in f if line.strip()}
        if sid not in vistos:
            f.write(sid + "\n")
    _desmarcar_pendiente(root, sid)


PENDIENTE_AVISO = ".aviso-pendiente"


def _pendientes(root: str) -> set[str]:
    """Sids cuyo aviso se intentó pero el `send` falló: siguen pendientes."""
    try:
        with open(os.path.join(root, ".lanzar", PENDIENTE_AVISO), encoding="utf-8") as f:
            return {line.strip() for line in f if line.strip()}
    except OSError:
        return set()


def _marcar_pendiente(root: str, sid: str) -> None:
    """Anota el sid como pendiente de reintento (un `send` falló)."""
    path = os.path.join(root, ".lanzar", PENDIENTE_AVISO)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        vistos = {line.strip() for line in f if line.strip()}
        if sid not in vistos:
            f.write(sid + "\n")


def _desmarcar_pendiente(root: str, sid: str) -> None:
    """Saca el sid de pendientes (su aviso ya salió o quedó procesado)."""
    path = os.path.join(root, ".lanzar", PENDIENTE_AVISO)
    try:
        with open(path, encoding="utf-8") as f:
            quedan = [line for line in f if line.strip() and line.strip() != sid]
    except OSError:
        return
    try:
        with open(path, "w", encoding="utf-8") as f:
            f.writelines(quedan)
    except OSError:
        pass


def reap_borrados(h, root: str, en_seco: bool = False,
                  ahora_ms: int | None = None, sesiones=None) -> list[str]:
    """Archiva y borra sesiones que ya cumplieron su funcion.

    Devs procesados por `avisar_terminados` (estan en `.aviso-dev`), sin
    turno en curso y sin actividad en la ventana (`inactividad_min`); y PMs
    reemplazados: leyeron un buzon pero ya no son su vigente, sin devs hijos
    vivos y sin ser vigentes de otro buzon. Nada con actividad reciente se
    toca. Cada borrado deja su linea en `.wakes.log`."""
    ahora = _ahora(ahora_ms)
    inactividad = umbrales.leer(root)["inactividad_min"]
    gr = _gestion(root)
    destino = os.path.join(gr, ".sesiones")
    lanzar = _lanzar_pm(root)
    try:
        if sesiones is None:
            sesiones = h.sesiones(root)
    except puerto.NoSoportado as e:
        return [f"reap omitido: sin soporte ({e})"]
    estados: dict = {}
    for s in sesiones:
        try:
            estados[s["id"]] = h.estado(s["id"])
        except KeyError:
            continue
    vigentes: dict = {}
    for buzon in sorted({s.get("buzon") for s in sesiones if s.get("buzon")}):
        if buzon != roles.po(root) and not buzon.startswith("PM-"):
            continue
        try:
            vigentes[buzon] = h.encontrar(root, buzon)
        except puerto.NoSoportado:
            return [f"reap omitido: sin soporte ({buzon})"]
        except KeyError:
            vigentes[buzon] = None
    protegidas = {v for v in vigentes.values() if v}
    info = {s["id"]: s for s in sesiones if s.get("id")}

    def _reciente(sid: str) -> bool:
        cuando = _iso_a_ms((estados.get(sid) or {}).get("desde"))
        return cuando is not None and ahora - cuando < inactividad * umbrales.MS_POR_MIN

    def _ocupada(sid: str) -> bool:
        return isinstance(estados.get(sid), dict) and estados[sid].get("estado") == "ocupada"

    def _hija_viva(sid: str) -> bool:
        for s in sesiones:
            if s.get("padre") != sid or not s.get("id"):
                continue
            if _ocupada(s["id"]) or _reciente(s["id"]):
                return True
            if (s["id"] not in inbox.devs_procesados(root)
                    and (s.get("rol") == "dev" or s["id"] in lanzar)):
                return True
        return False

    devs: list[tuple[str, str]] = []
    for sid in sorted(inbox.devs_procesados(root)):
        if sid not in info and sid not in lanzar:
            continue  # en .aviso-dev sin lanzamiento ni sesion en este buzon:
            # el puerto lo informa como muerta pero no hay nada que archivar
        try:
            est = h.estado(sid)
        except KeyError:
            continue  # ya borrada o de otro lado: nada que hacer
        estados[sid] = est
        if isinstance(est, dict) and est.get("estado") == "ocupada":
            continue  # alguien trabaja en ella
        if _reciente(sid):
            continue  # termino y se proceso, pero lleva trabajo actualmente
        devs.append((sid, (info.get(sid) or {}).get("buzon") or lanzar.get(sid) or roles.po(root)))
    pms: list[tuple[str, str, str]] = []
    for buzon in sorted(vigentes):
        nueva = vigentes[buzon]
        if not nueva:
            continue
        for s in sesiones:
            vieja = s.get("id")
            if (not vieja or s.get("buzon") != buzon or vieja == nueva
                    or vieja in protegidas):
                continue
            if _ocupada(vieja):
                continue
            if _reciente(vieja):
                continue  # reemplazada, pero lleva trabajo actualmente
            if _hija_viva(vieja):
                continue
            pms.append((buzon, vieja, nueva))
            protegidas.add(vieja)
    lines: list[str] = []
    if en_seco:
        for sid, pm in devs:
            lines.append(f"borraría dev {sid} ({pm}): dev terminado y procesado")
        for buzon, vieja, nueva in pms:
            lines.append(f"borraría PM {vieja} (buzón {buzon}): PM reemplazado por {nueva}")
        return lines
    candado = None
    try:  # el reap corre cada minuto: un borrado largo no se encadena con el siguiente
        candado = open(os.path.join(root, BORRADOS_LOCK), "w")
        fcntl.flock(candado, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        if candado is not None:
            candado.close()
        return ["otro borrado en curso, se omite este reap"]
    except OSError:
        candado = None
    try:
        for sid, pm in devs:
            try:
                h.archivar(sid, destino)
                h.borrar(sid)
            except puerto.NoSoportado as e:
                lines.append(f"borrado omitido {sid}: sin soporte ({e})")
                continue
            except KeyError:
                continue  # se fue entre el estado y el archivo: ya nada que borrar
            except Exception as e:
                wake_nucleo.log(root, pm, f"borrado falló {sid} (dev terminado): {e}")
                lines.append(f"borrado falló {sid}: {e}")
                continue
            wake_nucleo.log(root, pm, f"borrada sesión {sid} (dev terminado)")
            lines.append(f"borrada {sid} (dev terminado)")
        for buzon, vieja, nueva in pms:
            try:
                h.archivar(vieja, destino)
                h.borrar(vieja)
            except puerto.NoSoportado as e:
                lines.append(f"borrado omitido {vieja}: sin soporte ({e})")
                continue
            except Exception as e:
                wake_nucleo.log(root, buzon, f"borrado falló {vieja} (PM reemplazado por {nueva}): {e}")
                lines.append(f"borrado falló {vieja}: {e}")
                continue
            wake_nucleo.log(root, buzon, f"borrada sesión {vieja} (PM reemplazado por {nueva})")
            lines.append(f"borrada {vieja} (PM reemplazado por {nueva})")
    finally:
        if candado is not None:
            candado.close()
    return lines


def ciclo(h, root: str, en_seco: bool = False, entregar=None,
          propios=()) -> None:
    """Un `--reap` completo contra el puerto: los pasos comunes, en orden, cada
    linea al log con su etiqueta (salvo en seco) y a stdout.

    Es el unico lugar que encadena los pasos: los adapters llaman `ciclo` y no
    repiten la secuencia. `propios` son los pasos que solo existen en un
    harness, como pares `(etiqueta, fn() -> lineas)` que corren al final."""
    class EstadoPasada:
        """Comparte lecturas caras entre los pasos de una misma pasada."""
        def __init__(self, harness):
            self._harness = harness
            self._estados = {}
            self._turnos = {}

        def __getattr__(self, nombre):
            return getattr(self._harness, nombre)

        def estado(self, sid):
            if sid not in self._estados:
                self._estados[sid] = self._harness.estado(sid)
            return self._estados[sid]

        def ultimo_turno(self, sid):
            if sid not in self._turnos:
                self._turnos[sid] = self._harness.ultimo_turno(sid)
            return self._turnos[sid]

    pasada = EstadoPasada(h)
    try:
        sesiones = pasada.sesiones(root)
    except puerto.NoSoportado:
        sesiones = None
    pasos = [
        ("aviso-dev", lambda: avisar_terminados(pasada, root, en_seco=en_seco, sesiones=sesiones)),
        (None, lambda: reap_borrados(pasada, root, en_seco=en_seco, sesiones=sesiones)),
        ("vigilante", lambda: vigilar_turnos(pasada, root, en_seco=en_seco, sesiones=sesiones)),
        ("form-colgado", lambda: barrer_forms_colgados(pasada, root, en_seco=en_seco,
                                                       entregar=entregar, sesiones=sesiones)),
        ("busy-largo", lambda: avisar_busy_largo(pasada, root, en_seco=en_seco, sesiones=sesiones)),
        *propios,
    ]
    for etiqueta, paso in pasos:
        for line in paso():
            if etiqueta and not en_seco:
                wake_nucleo.log(root, etiqueta, line)
            print(line)
