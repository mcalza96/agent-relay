"""REGISTRO-TRAS-MERGE E: sin servicio del harness, alarma al PO.

Un PM vivo (sesión registrada) cuyo servicio no aparece cae a hook+check;
el motor lo nota y avisa al PO (estado + push), una vez por caída. Módulo
propio: `wake.py` solo lo llama desde `avisar_sin_sesion`.
"""

import wakeup.sessions as pm_sessions  # noqa: E402
import messaging.routing as ruteo  # noqa: E402


def alarmar(root, buzon, harness, sid, msgs):
    """Alarma una vez por caída; True = atendido (no cae al aviso genérico)."""
    if not sid or not pm_sessions.managed(buzon) or not msgs:
        return False
    try:
        from core import rust_puente as puente
        avisados = [f.get("head") for f in ruteo._leer_hechos(root)
                    if (f.get("clase"), f.get("objeto")) == ("harness-caido", harness)]
        r = puente.llamar("motor", {"op": "harness.alarma", "harness": harness,
            "registrado": True, "servicio": "caido", "head": msgs[0].id, "avisados": avisados})
    except Exception:
        return False
    if not r.get("alarmar"):
        return True
    ruteo._escribir_hechos(root, lambda fs: fs + [{"clase": "harness-caido",
        "objeto": harness, "head": r.get("head")}])
    texto = (f"[bloqueo] sin servicio {harness} para {buzon} (sesion {sid}): "
             "cae a hook+check; revisa el servicio")
    ruteo.enviar(root, "estado", "wake", texto, objeto=f"harness-caido:{harness}")
    ruteo.enviar(root, "bloqueo", "wake", texto)
    return True
