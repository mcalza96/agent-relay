"""DRENAR-SOLO-FONDO: la cola del gate la drena solo el job de fondo.

Criterio del núcleo, independiente del harness: el fondo es el proceso que
launchd lanza como `barrido.py --fondo` (ETIQUETA_FONDO en `proyectos.py`). Se
reconoce por el argv del job, no por variables de sesión ni por qué agente
abrió el dev. `avanzar`/`drenar` reciben el veredicto del CLI y se niegan cuando
el llamador es ajeno: el dev se encola y listo, no drena desde su sesión.
"""
from __future__ import annotations

import os
import sys

FONDO_ARGV = "--fondo"
FONDO_SCRIPT = "barrido.py"
MENSAJE_SOLO_FONDO = (
    "[drenar] la cola la drena solo el fondo: el job de launchd "
    "`barrido.py --fondo`. Un dev se encola y listo; no corre avanzar ni "
    "drenar desde su sesión (sus gates hijos mueren al cerrarla)."
)


def es_fondo(argv=None) -> bool:
    """True solo para el argv del job de fondo; nunca mira variables de harness."""
    argv = list(sys.argv if argv is None else argv)
    return bool(argv) and os.path.basename(argv[0]) == FONDO_SCRIPT \
        and FONDO_ARGV in argv[1:]


def rechazar(fondo: bool) -> bool:
    """Guard del núcleo: False (con mensaje) si el llamador no es el fondo."""
    if fondo:
        return True
    print(MENSAJE_SOLO_FONDO, file=sys.stderr)
    return False


# DRENADOR-POR-EVENTO (FONDO-A-EVENTOS parte 3): `encolar` lanza el drenador ya,
# sin launchd. Antes despertaba al fondo, que no hacía nada en una pasada larga:
# G-786 esperó 1218 s con 0 gates corriendo (2026-11-26).
TOPE_SIN_AVANCE = 3


def _argv_drenar(vacias: int) -> list[str]:
    import gate_cola
    return [sys.executable, os.path.abspath(gate_cola.__file__), "drenar", str(vacias)]


def _entorno_sin_identidad() -> dict:
    """DRENADOR-SIN-IDENTIDAD: el drenador no firma por quien encola (G-798 heredó
    `AGENT_RELAY_BUZON=claude` y falló al firmar candados_ok). Quita el buzón y
    toda variable cuyo valor sea el id de sesión que reconoce el puerto."""
    import harness
    sesion = harness.sesion_actual()
    return {k: v for k, v in os.environ.items()
            if k != "AGENT_RELAY_BUZON" and not (sesion and v.strip() == sesion[1])}


def lanzar(sesiones: str, popen=None) -> None:
    """Lanza `gate_cola.py drenar` como líder de su propia sesión; la suite nunca."""
    import subprocess
    import gestion
    if os.environ.get(gestion.TEST_REPO_ENV):
        return
    try:
        with open(os.path.join(sesiones, "gate-drenador.log"), "ab") as log:
            (popen or subprocess.Popen)(_argv_drenar(0), stdin=subprocess.DEVNULL, stdout=log,
                                        stderr=log, start_new_session=True,
                                        env=_entorno_sin_identidad())
    except OSError as exc:
        print(f"[drenar] no se pudo lanzar el drenador: {exc}", file=sys.stderr)


def libre(gestion: str) -> bool:
    """True si nadie tiene el candado de drenado de `gestion`."""
    import fcntl
    import gate_cola
    with open(gate_cola._ruta_drenador(gestion), "a") as candado:
        try:
            fcntl.flock(candado, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            return False
        fcntl.flock(candado, fcntl.LOCK_UN)
        return True


def drenar_suelto(args: list[str], *, gestiones=None, lider=None, reejecutar=os.execv) -> int:
    """Drena y, al soltar el candado, relee para no dejar varado lo encolado al salir.

    Solo el líder de su sesión (lo que lanza `lanzar`): un dev no drena desde la
    suya. Con algo encolado y el candado libre se re-ejecuta con código fresco;
    tomado, quien lo tiene hará esta relectura. Tres vueltas sin avance cortan.
    """
    import gate_cola
    if not rechazar(os.getsid(0) == os.getpid() if lider is None else lider):
        return 2
    if gestiones is None:
        import proyectos
        gestiones = proyectos.gestiones()
    hechos = gate_cola.drenar(gestiones)
    for pid, estado in hechos:
        print(f"{pid} {estado}", flush=True)
    vacias = 0 if hechos else int((args or ["0"])[0]) + 1
    pendiente = any(p.get("estado") == "encolado" for g in gestiones for p in gate_cola._leer(g))
    if pendiente and vacias < TOPE_SIN_AVANCE and all(libre(g) for g in gestiones):
        reejecutar(sys.executable, _argv_drenar(vacias))
    return 0


# RELEVO-DRENADOR: tras un fast-forward de la skill el drenador viejo dejaba la
# cola a medio cupo hasta vaciar sus gates (1 de 2 turnos con G-793..G-796
# encolados, 2026-11-26). Ahora suelta el candado y lanza uno con código fresco
# que toma los turnos libres; el viejo solo cosecha a sus hijos. El tope lo siguen
# imponiendo los turnos globales de `con_turno`: un hijo del nuevo sin turno
# queda `corriendo` sin `dueno` ni `inicio` (reclamado, esperando turno).
def relevar(candados, gestiones, popen=None) -> bool:
    """True si la skill cambió en algo cargado: suelta `candados` y lanza el relevo."""
    import gate_cola
    import install
    viejo, actual = gate_cola._HEAD_SKILL_IMPORT, gate_cola._head_skill_instalada()
    if None in (viejo, actual) or actual == viejo or install.cambio_ajeno(viejo, actual):
        return False  # GATE-COSECHA, COSECHA-SIN-HUECO
    candados.close()
    lanzar(gate_cola._sesiones(gestiones[0]), popen)
    return True
