"""DRENAR-SOLO-FONDO: un dev se encola; el dreno lo hace su dueño de sesión."""
from __future__ import annotations

import concurrent.futures
import os
import sys

FONDO_ARGV = "--fondo"
FONDO_SCRIPT = "barrido.py"
FONDO_RELAY = "relay.py"          # ESTRUCTURA-ENTRADAS-RELAY: entrada fija
FONDO_COMANDO = "barrido"         # el nombre de comando no se traduce
MENSAJE_SOLO_FONDO = (
    "[drenar] la cola la drena solo el fondo: el job de launchd "
    "`relay.py barrido --fondo`. Un dev se encola y listo; no corre avanzar ni "
    "drenar desde su sesión (sus gates hijos mueren al cerrarla).")


def es_fondo(argv=None) -> bool:
    """True solo para el argv del job de fondo; nunca mira variables de harness.

    Acepta el plist viejo (`barrido.py --fondo`) y el nuevo
    (`relay.py barrido --fondo`) para que una instalación sin actualizar no se
    rompa durante la transición.
    """
    argv = list(sys.argv if argv is None else argv)
    if not argv or FONDO_ARGV not in argv[1:]:
        return False
    if os.path.basename(argv[0]) == FONDO_SCRIPT:
        return True
    return (os.path.basename(argv[0]) == FONDO_RELAY
            and len(argv) > 1 and argv[1] == FONDO_COMANDO)


def rechazar(fondo: bool) -> bool:
    """Guard del núcleo: False (con mensaje) si el llamador no es el fondo."""
    if fondo:
        return True
    print(MENSAJE_SOLO_FONDO, file=sys.stderr)
    return False


# `encolar` lanza el drenador ya (G-786 esperó 1218 s con 0 gates corriendo).
def _argv_drenar(vacias: int) -> list[str]:
    import core.paths
    return [sys.executable, str(core.paths.ruta_vieja("relay")), "gate_cola", "drenar", str(vacias)]  # entrada única (incidente 2026-12-01)


def despertar(gestion: str, popen=None) -> None:
    """El evento de `encolar` y del relevo: una sola primitiva para los dos."""
    import core.consumer as consumidor
    import gate.queue as gate_cola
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
    import gate.queue as gate_cola
    from core import installation
    viejo, actual = gate_cola._HEAD_SKILL_IMPORT, gate_cola._head_skill_instalada()
    ajeno = bool(viejo and actual and viejo != actual and installation.cambio_ajeno(viejo, actual))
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


# DRENADOR-SIN-BUCLE-ACTIVO: el drenador espera un evento, no relee la cola cada vuelta.
PLAZO_MIN_S = 0.05


def firmas(rutas) -> dict:
    """(inodo, tamaño, mtime_ns) por ruta, con `stat`: no abre ni parsea."""
    def una(ruta):
        try:
            st = os.stat(ruta)
        except OSError:
            return None
        return (st.st_ino, st.st_size, st.st_mtime_ns)
    return {r: una(r) for r in rutas}


def esperar(futuros, rutas, estado, *, wait=concurrent.futures.wait):
    """Espera un evento con al menos un hijo vivo: (`hijo`|`cola`|`plazo`, listos).

    El plazo parte en PLAZO_MIN_S, se duplica en cada `plazo` seguido hasta
    `umbrales.drenador_espera_max_s` y vuelve al mínimo con `hijo` o `cola`.
    `estado` (dict del llamador) guarda plazo, tope y las firmas vistas.
    """
    import core.thresholds as umbrales
    tope = estado["tope"] = float(umbrales.drenador_espera_max_s)
    plazo = estado.setdefault("plazo", PLAZO_MIN_S)
    listos, _ = wait(futuros, plazo, concurrent.futures.FIRST_COMPLETED)
    vistas = firmas(rutas)
    evento = "hijo" if listos else "cola" if vistas != estado.get("firmas") else "plazo"
    estado["firmas"] = vistas
    estado["plazo"] = min(plazo * 2, tope) if evento == "plazo" else PLAZO_MIN_S
    return evento, listos


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
