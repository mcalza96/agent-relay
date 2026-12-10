"""HARNESS-FRESCO: ningún servicio de harness de vida larga corre código viejo.

Salió de inbox.py (tope R5): el fondo llama `revision_servicio` una vez por
pasada y `check` muestra `alarma_servicio`.
"""
import datetime
import hashlib
import uuid

import harness
import core.projects as proyectos
import wakeup.wake_core as despertar_nucleo
from core.records import launch_records  # RUST-93B2-HUBS: lector único vivo
from core.lecturas import ESTADO_SERVICIO  # CORTE-CAPAS-MAILBOX: capa 0
from core import rust_puente as _puente  # RUST-93B2-HUBS: envío por puente

_FMT = "%Y-%m-%d %H:%M %z"  # mismo literal que el FMT retirado de store


def _send(root: str, to: str, sender: str, texto: str) -> str | None:
    """Aviso al PO por el puente (par existente: inbox send).

    Diferencia documentada: el viejo `store.send` con remitente de sistema
    y sin marca `{clase:}` levantaba ValueError (verificado en paridad:
    `send barrido RAISE`); el puente escribe y no despierta. El llamador de
    este servicio nunca inyectaba clase, así que el aviso antes moría y
    ahora sale.
    """
    texto = " ".join((texto or "").split()).replace("|", "\\|")
    if not texto:
        raise ValueError("empty message")
    ahora = datetime.datetime.now().astimezone().strftime(_FMT)
    return _puente.llamar("inbox send", {
        "accion": "send", "root": root, "pm": to, "sender": sender,
        "texto": texto, "when": ahora, "pedido": "", "re": None,
        "evento": f"{texto}#{uuid.uuid4().hex}",
    })["id"]


# Tabla de procesos y lector inyectados; huella y alarma viven en el estado del fondo.
ESTADO_HUELLA = "servicio_huella"


def huella(archivos, leer=None):
    """sha256 del contenido de los archivos cargados (uno ilegible cuenta vacío)."""
    h = hashlib.sha256()
    for ruta in sorted(archivos or ()):
        try: h.update(leer(ruta) if leer else open(ruta, "rb").read())
        except (OSError, TypeError): pass
        h.update(b"\0")
    return h.hexdigest()


def servicio_obsoleto(casa, nombre, pid, archivos, leer=None):
    """Dueño 2026-11-26 («sí al hash»): obsoleto si el contenido cambió desde que
    se vio este pid. Un pid nuevo (arranque o reinicio) fija su huella y no es obsoleto."""
    actual, datos = huella(archivos, leer), proyectos._leer_estado(casa)
    previa = datos.setdefault(ESTADO_HUELLA, {}).get(nombre) or {}
    if previa.get("pid") == pid: return previa.get("huella") != actual
    datos[ESTADO_HUELLA][nombre] = {"pid": pid, "huella": actual}
    proyectos._guardar_estado(datos, casa)
    return False


def _alarma_servicio(casa, nombre, fila=None):
    """Escribe/borra la alarma; True si el episodio es nuevo."""
    datos = proyectos._leer_estado(casa)
    actual = datos.setdefault(ESTADO_SERVICIO, {})
    if fila is None: actual.pop(nombre, None); nuevo = False
    else: nuevo = nombre not in actual; actual[nombre] = dict(fila, avisado=True)
    proyectos._guardar_estado(datos, casa)
    return nuevo


def revision_servicio(root, nombre, modulo, h, *, ahora=None, tabla=None, leer=None,
                      entradas=None, enviar=None, registrar=None, casa=None):
    """Una pasada: reinicia el servicio solo con 0 devs vivos."""
    import core.config as gestion
    if gestion.en_suite() and not (tabla or leer): return []
    declarar = getattr(modulo, "servicio", None) or getattr(h, "servicio", None)
    if not callable(declarar): return []
    declarado = declarar(tabla=tabla)
    if not declarado: _alarma_servicio(casa, nombre); return []
    pid, archivos = declarado
    if not servicio_obsoleto(casa, nombre, pid, archivos, leer):
        _alarma_servicio(casa, nombre); return []
    if entradas is None: entradas = [e for e in launch_records(root) if e.get("harness", nombre) == nombre]
    try: vivos = h.activas(root, entradas)
    except Exception: vivos = entradas or [{"sin-cupo": True}]
    if registrar is None:
        import wakeup.wake_loop as wake_nucleo
        registrar = lambda r, pm, que: wake_nucleo.log(r, pm, que)
    if vivos:
        fila = {"pid": pid, "vivos": len(vivos),
                "desde": (ahora or datetime.datetime.now(datetime.timezone.utc)).timestamp()}
        if _alarma_servicio(casa, nombre, fila):
            (enviar or _send)(root, despertar_nucleo.po(root), "barrido",
                             f"[bloqueo] servicio {nombre} obsoleto (pid {pid}) con {len(vivos)} devs vivos: "
                             "sin reinicio, se reintenta en la próxima pasada")
        return [f"{nombre}: servicio {pid} obsoleto con {len(vivos)} devs vivos: sin reinicio"]
    reiniciar = getattr(modulo, "reiniciar_servicio", None) or getattr(h, "reiniciar_servicio", None)
    try:
        if callable(reiniciar): reiniciar(env=harness.entorno_sin_sesiones(nombre))
    except Exception as exc:
        _alarma_servicio(casa, nombre, {"pid": pid, "vivos": 0, "fallo": str(exc)})
        registrar(root, nombre, f"servicio {nombre}: reinicio falló ({exc})")
        return [f"{nombre}: reinicio falló ({exc})"]
    registrar(root, nombre, f"servicio {nombre}: reiniciado (pid {pid}, obsoleto)")
    _alarma_servicio(casa, nombre)
    return [f"{nombre}: servicio {pid} obsoleto sin devs vivos: reiniciado"]
