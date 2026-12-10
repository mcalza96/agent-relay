"""Vigilancia del nucleo contra el puerto (paso 3 WAKE-PUERTO).

Toda la politica de vigilancia vive aqui y corre contra un harness del
puerto (`scripts/harness.py`): el nucleo decide que es un turno trabado,
cuando cancelar una pregunta, cuando borrar y a quien avisar; el adapter
solo ejecuta primitivas. Los numeros salen del binario (`relay`, topes
efectivos); el adapter nunca recibe un umbral ni decide uno.

Cobertura (misma politica que el driver anterior, adaptada al puerto):

- El turno dev sin actividad y la herramienta larga los vigila el drenador
  de cada dev (`drenador_dev`, FONDO-A-EVENTOS parte 5), no esta pasada.
- `barrer_forms_colgados`: forms con mas de `FORM_TOPE_MIN` min se cancelan
  con `cancelar_pregunta` sin cortar el turno; despues se entrega y se avisa.
  (RUST-95: el dev terminado avisa en Rust, `relay avisos pasar`.)
- `reap_borrados`: archiva y borra devs procesados e inactivos y PMs
  reemplazados, solo sin actividad en la ventana (`inactividad_min`).

Lo no soportado se declara: cada funcion devuelve una linea que lo dice y
no finge la capacidad ausente (`NoSoportado`). Sin reloj que medir (ultimo
turno sin `cuando`) no se prueba nada: ante la duda no se toca.

Solo stdlib mas el nucleo (`launch_records`, `pm_sessions`, `wake_core`,
`wake_nucleo`). No nombra ningun harness.
"""
from __future__ import annotations

import fcntl
import os
import sys
import time

from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: primitivas bajas (capa 0)
from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento
from core.records import launch_records  # RUST-93B2-HUBS: el lector unico vivo (inbox lo reexportaba)

sys.path.insert(0, str(_paths.SCRIPTS))
import messaging.to_owner as al_dueno  # noqa: E402
import harness as puerto  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import wakeup.wake_core as wake_core  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

FORM_TOPE_MIN = 5
_iso_a_ms = _fondo.iso_a_ms  # el ayudante bajó a capa 0; mismo nombre para lectores

FORM_MARCA = ".form-colgado-avisado"
BORRADOS_LOCK = ".borrados.lock"


def _ahora(ahora_ms: int | None) -> int:
    return ahora_ms if ahora_ms is not None else int(time.time() * 1000.0)  # thresholds.ahora_ms


def _gestion(root: str) -> str:
    """La gestion a la que pertenece el buzon (por defecto, su carpeta padre)."""
    return os.path.dirname(os.path.abspath(root)) if os.path.basename(
        os.path.abspath(root)) == "inbox" else os.path.abspath(root)


def _registradas(root: str) -> dict:
    """{sid: buzon} de las sesiones principales registradas (nunca se tocan)."""
    return {e["id"]: pm for pm, e in pm_sessions.registry(root).items()
            if isinstance(e, dict) and e.get("id")}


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
            mins = (ahora - mins_desde) / 60_000  # thresholds.MS_POR_MIN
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
                ruteo.enviar(root, "decision", "barrido", texto)
                ruteo.enviar(root, "al-dueno", "barrido", texto)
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
            ruteo.enviar(root, "decision", "barrido", texto)
            ruteo.enviar(root, "al-dueno", "barrido", texto)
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


def _devs_procesados(root: str) -> set[str]:
    """Devs que reap ya proceso (`.aviso-dev` de la cola): stdlib puro.

    RUST-93B2-HUBS: misma lectura que `launch_queue.devs_procesados`
    (abrir, lineas no vacias, ausente = vacio); `launch_queue` sigue
    importando `messaging.store`, asi que no se puede usar como puente.
    """
    try:
        with open(os.path.join(_paths.queue_dir(root), ".aviso-dev"), encoding="utf-8") as f:
            return {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        return set()


def reap_borrados(h, root: str, en_seco: bool = False,
                  ahora_ms: int | None = None, sesiones=None) -> list[str]:
    """Archiva y borra sesiones que ya cumplieron su funcion.

    Devs procesados por el aviso de terminado en Rust (`relay avisos pasar`,
    estan en `.aviso-dev`), sin turno en curso y sin actividad en la ventana (`inactividad_min`); y PMs
    reemplazados: leyeron un buzon pero ya no son su vigente, sin devs hijos
    vivos y sin ser vigentes de otro buzon. Nada con actividad reciente se
    toca. Cada borrado deja su linea en `.wakes.log`."""
    ahora = _ahora(ahora_ms)
    inactividad = wake_core.topes(root)["inactividad_min"]
    gr = _gestion(root)
    destino = os.path.join(gr, ".sesiones")
    lanzar = {e.get("session"): e.get("pm") for e in launch_records(root)
              if e.get("session")}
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
        if not wake_core.ficha(buzon, root)["es_pm"]:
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
        return cuando is not None and ahora - cuando < inactividad * 60_000  # thresholds.MS_POR_MIN

    def _ocupada(sid: str) -> bool:
        return isinstance(estados.get(sid), dict) and estados[sid].get("estado") == "ocupada"

    def _hija_viva(sid: str) -> bool:
        for s in sesiones:
            if s.get("padre") != sid or not s.get("id"):
                continue
            if _ocupada(s["id"]) or _reciente(s["id"]):
                return True
            if (s["id"] not in _devs_procesados(root)
                    and (s.get("rol") == "dev" or s["id"] in lanzar)):
                return True
        return False

    devs: list[tuple[str, str]] = []
    for sid in sorted(_devs_procesados(root)):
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
        devs.append((sid, (info.get(sid) or {}).get("buzon") or lanzar.get(sid) or wake_core.po(root)))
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
        (None, lambda: reap_borrados(pasada, root, en_seco=en_seco, sesiones=sesiones)),
        ("form-colgado", lambda: barrer_forms_colgados(pasada, root, en_seco=en_seco,
                                                       entregar=entregar, sesiones=sesiones)),
        *propios,
    ]
    for etiqueta, paso in pasos:
        for line in paso():
            if etiqueta and not en_seco:
                wake_nucleo.log(root, etiqueta, line)
            print(line)


