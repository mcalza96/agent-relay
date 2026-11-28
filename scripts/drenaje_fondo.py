"""DRENAR-SOLO-FONDO: un dev se encola; el dreno lo hace su dueño de sesión."""
from __future__ import annotations

import os
import sys

FONDO_ARGV = "--fondo"
FONDO_SCRIPT = "barrido.py"
MENSAJE_SOLO_FONDO = (
    "[drenar] la cola la drena solo el fondo: el job de launchd "
    "`barrido.py --fondo`. Un dev se encola y listo; no corre avanzar ni "
    "drenar desde su sesión (sus gates hijos mueren al cerrarla).")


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


# `encolar` lanza el drenador ya (G-786 esperó 1218 s con 0 gates corriendo).
def _argv_drenar(vacias: int) -> list[str]:
    import gate_cola
    return [sys.executable, os.path.abspath(gate_cola.__file__), "drenar", str(vacias)]


def despertar(gestion: str, popen=None) -> None:
    """El evento de `encolar` y del relevo: una sola primitiva para los dos."""
    import consumidor
    import gate_cola
    import harness
    ses = gate_cola._sesiones(gestion)  # única fuente del path; crea la hoja
    # DRENADOR-SIN-IDENTIDAD: no firmar por quien encola (G-798).
    sesion = harness.sesion_actual()
    env = {k: v for k, v in harness.entorno_sin_sesiones(None).items()
           if k != "AGENT_RELAY_BUZON" and not (sesion and v.strip() == sesion[1])}
    consumidor.asegurar(
        "gate-drenador", ses, _argv_drenar(0),
        log=os.path.join(ses, "gate-drenador.log"), env=env,
        popen=popen, ruta_candado=os.path.join(ses, "gate-drenador.lock"))


# GATE-HIJO-SKILL-AL-DIA: una sola regla para el relevo y el sha del hijo.
def _vigente() -> tuple[str | None, str | None, bool]:
    """(viejo, actual, ajeno): foto del import, HEAD instalado y si el diff es ajeno.

    `cambio_ajeno` solo se consulta si ambos HEAD existen y difieren: sin git
    cuando no hay nada que comparar. Sin memo: el drenador carga módulos después.
    """
    import gate_cola
    import install
    viejo, actual = gate_cola._HEAD_SKILL_IMPORT, gate_cola._head_skill_instalada()
    ajeno = bool(viejo and actual and viejo != actual and install.cambio_ajeno(viejo, actual))
    return viejo, actual, ajeno


def head_hijo() -> str | None:
    """Sha con que corre el hijo: la skill vigente al reclamar (GATE-HIJO-SKILL-AL-DIA).

    Si la foto del import no se puede leer, usa la instalada; si la instalada
    falta o es igual, la del import. Con cambio ajeno a lo que carga el
    drenador usa la instalada (no hubo relevo: el hijo trae el código nuevo);
    si el cambio toca al drenador, mantiene la del import para no correr un
    `gate_cola` más nuevo que quien lo cosecha.
    """
    viejo, actual, ajeno = _vigente()
    if viejo is None:
        return actual
    if actual is None or actual == viejo:
        return viejo
    return actual if ajeno else viejo


# RELEVO-DRENADOR: con skill nueva el viejo suelta y asegura; sigue cosechando.
def relevar(candados, gestiones, popen=None) -> bool:
    """True si la skill cambió en algo cargado: suelta el candado y asegura."""
    viejo, actual, ajeno = _vigente()
    if None in (viejo, actual) or actual == viejo or ajeno:
        return False  # GATE-COSECHA, COSECHA-SIN-HUECO
    candados.close()
    despertar(gestiones[0], popen)
    return True
