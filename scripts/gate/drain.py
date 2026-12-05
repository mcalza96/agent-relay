"""DRENAR-POR-EVENTO (RUST-42, puente fino): el despertar vive aquí (puerta única a `asegurar`, con `core.projects`)."""
from __future__ import annotations


def despertar(gestion: str, popen=None) -> None:
    import os

    import core.consumer as consumidor
    import harness
    from gate import queue as gate_cola
    from gate.queue_exec import _argv_drenar
    ses = gate_cola._sesiones(gestion)
    sesion = harness.sesion_actual()
    env = {k: v for k, v in harness.entorno_sin_sesiones(None).items()
           if k != "AGENT_RELAY_BUZON" and not (sesion and v.strip() == sesion[1])}
    consumidor.asegurar(
        "gate-drenador", ses, _argv_drenar(0),
        log=os.path.join(ses, "gate-drenador.log"), env=env,
        popen=popen, ruta_candado=os.path.join(ses, "gate-drenador.lock"))
