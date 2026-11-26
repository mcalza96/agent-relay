"""HARNESS-FRESCO: ningún servicio de harness de vida larga corre código viejo.

Salió de inbox.py (tope R5): el fondo llama `revision_servicio` una vez por
pasada y `check` muestra `alarma_servicio`.
"""
import datetime
import os

import harness
import proyectos
import roles
from inbox import launch_records, send


# Reloj, tabla de procesos y mtime inyectados; la alarma vive en el estado del fondo.
ESTADO_SERVICIO = "servicio_obsoleto"


def lstart_epoch(texto, ahora=None):
    """Arranque de `ps -o lstart=` (locale C) como epoch."""
    if isinstance(texto, (int, float)) and not isinstance(texto, bool): return float(texto)
    if not isinstance(texto, str) or not texto.strip(): return None
    try:
        c = datetime.datetime.strptime(texto.strip(), "%a %b %d %H:%M:%S %Y")
        z = ahora.tzinfo if isinstance(ahora, datetime.datetime) and ahora.tzinfo else None
        return (c.replace(tzinfo=z) if z else c.astimezone()).timestamp()
    except (ValueError, OSError, OverflowError, AttributeError): return None


def servicio_obsoleto(inicio, archivos, mtime=None, ahora=None):
    """True si algún archivo cargado es más nuevo que el arranque del pid."""
    arranque = lstart_epoch(inicio, ahora)
    if arranque is None: return False
    for ruta in archivos or ():
        try: toque = mtime(ruta) if mtime is not None else os.path.getmtime(ruta)
        except (OSError, TypeError, ValueError): continue
        if isinstance(toque, (int, float)) and not isinstance(toque, bool) and toque > arranque: return True
    return False


def _alarma_servicio(casa, nombre, fila=None):
    """Escribe/borra la alarma; True si el episodio es nuevo."""
    datos = proyectos._leer_estado(casa)
    actual = datos.setdefault(ESTADO_SERVICIO, {})
    if fila is None: actual.pop(nombre, None); nuevo = False
    else: nuevo = nombre not in actual; actual[nombre] = dict(fila, avisado=True)
    proyectos._guardar_estado(datos, casa)
    return nuevo


def alarma_servicio(casa=None):
    """Flag de `check`: obsoleto con devs vivos nunca se reinicia solo."""
    datos = proyectos._leer_estado(casa)
    return [f"servicio {n} obsoleto (pid {f.get('pid')}) con {f.get('vivos')} devs vivos: "
            "sin reinicio, se reintenta en la próxima pasada"
            for n, f in sorted((datos.get(ESTADO_SERVICIO) or {}).items())]


def revision_servicio(root, nombre, modulo, h, *, ahora=None, tabla=None, correr=None,
                      mtime=None, entradas=None, enviar=None, registrar=None, casa=None):
    """Una pasada: reinicia el servicio solo con 0 devs vivos."""
    import gestion
    if os.environ.get(gestion.TEST_REPO_ENV, "").strip() and not (tabla or correr or mtime): return []
    declarar = getattr(modulo, "servicio", None) or getattr(h, "servicio", None)
    if not callable(declarar): return []
    declarado = declarar(tabla=tabla)
    if not declarado: _alarma_servicio(casa, nombre); return []
    pid, archivos = declarado
    if not servicio_obsoleto(harness.inicio_proceso(pid, correr=correr), archivos, mtime, ahora):
        _alarma_servicio(casa, nombre); return []
    if entradas is None: entradas = [e for e in launch_records(root) if e.get("harness", nombre) == nombre]
    try: vivos = h.activas(root, entradas)
    except Exception: vivos = entradas or [{"sin-cupo": True}]
    if registrar is None:
        import wake_nucleo
        registrar = lambda r, pm, que: wake_nucleo.log(r, pm, que)
    if vivos:
        fila = {"pid": pid, "vivos": len(vivos),
                "desde": (ahora or datetime.datetime.now(datetime.timezone.utc)).timestamp()}
        if _alarma_servicio(casa, nombre, fila):
            (enviar or send)(root, roles.po(root), "barrido",
                             f"[bloqueo] servicio {nombre} obsoleto (pid {pid}) con {len(vivos)} devs vivos: "
                             "sin reinicio, se reintenta en la próxima pasada")
        return [f"{nombre}: servicio {pid} obsoleto con {len(vivos)} devs vivos: sin reinicio"]
    reiniciar = getattr(modulo, "reiniciar_servicio", None) or getattr(h, "reiniciar_servicio", None)
    try:
        if callable(reiniciar): reiniciar()
    except Exception as exc:
        _alarma_servicio(casa, nombre, {"pid": pid, "vivos": 0, "fallo": str(exc)})
        registrar(root, nombre, f"servicio {nombre}: reinicio falló ({exc})")
        return [f"{nombre}: reinicio falló ({exc})"]
    registrar(root, nombre, f"servicio {nombre}: reiniciado (pid {pid}, obsoleto)")
    _alarma_servicio(casa, nombre)
    return [f"{nombre}: servicio {pid} obsoleto sin devs vivos: reiniciado"]
