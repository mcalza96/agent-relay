"""HARNESS-FRESCO: ningún servicio de harness de vida larga corre código viejo.

Salió de inbox.py (tope R5): el fondo llama `revision_servicio` una vez por
pasada y `check` muestra `alarma_servicio`.
"""
import datetime
import hashlib
import os

import harness
import proyectos
import roles
from inbox import launch_records, send


# Tabla de procesos y lector inyectados; huella y alarma viven en el estado del fondo.
ESTADO_SERVICIO = "servicio_obsoleto"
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


def alarma_servicio(casa=None):
    """Flag de `check`: obsoleto con devs vivos nunca se reinicia solo."""
    datos = proyectos._leer_estado(casa)
    return [f"servicio {n} obsoleto (pid {f.get('pid')}) con {f.get('vivos')} devs vivos: "
            "sin reinicio, se reintenta en la próxima pasada"
            for n, f in sorted((datos.get(ESTADO_SERVICIO) or {}).items())]


def revision_servicio(root, nombre, modulo, h, *, ahora=None, tabla=None, leer=None,
                      entradas=None, enviar=None, registrar=None, casa=None):
    """Una pasada: reinicia el servicio solo con 0 devs vivos."""
    import gestion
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
        if callable(reiniciar): reiniciar(env=harness.entorno_sin_sesiones(nombre))
    except Exception as exc:
        _alarma_servicio(casa, nombre, {"pid": pid, "vivos": 0, "fallo": str(exc)})
        registrar(root, nombre, f"servicio {nombre}: reinicio falló ({exc})")
        return [f"{nombre}: reinicio falló ({exc})"]
    registrar(root, nombre, f"servicio {nombre}: reiniciado (pid {pid}, obsoleto)")
    _alarma_servicio(casa, nombre)
    return [f"{nombre}: servicio {pid} obsoleto sin devs vivos: reiniciado"]
