"""Tabla única módulo → paquete → nombre nuevo (ESTRUCTURA-BASE).

Esta es la ÚNICA fuente de la estructura objetivo: la leen el puente
(`core.bridge`), el cálculo de capas (`capas.py`), `relay`, `build`,
`frontera` y los candados (`tests/test_estructura.py`).

Claves: nombre importable de hoy (`dw.*` con el prefijo del paquete `dw`).
Valores: `(paquete, nuevo)`; `paquete` es el directorio bajo `scripts/` y
`nuevo` el stem del archivo (`__init__` para el puerto de `harness/`).
Los nombres de comando (`relay <cmd>`) siguen siendo las claves de hoy.
"""
from __future__ import annotations

# Capa 0 es la base; un módulo solo importa de su capa o de una menor.
LAYERS: dict[str, int] = {
    "core": 0,
    "board": 1,
    "messaging": 1,
    "harness": 1,
    "worktree": 2,
    "gate": 2,
    "wakeup": 2,
    "launcher": 2,
    "sweep": 3,
    "observe": 3,
    "cli": 4,
    "dist": 4,
}

# ESTRUCTURA-ENTRADA-UNICA: `relay.py` es el único `.py` en la raíz de `scripts/`.
# `install` sigue siendo un nombre vivo (`relay install`) pero ya no tiene
# archivo en la raíz: su fuente es `dist/install.py`.
LAUNCHERS: tuple[str, ...] = ("relay", "install")

# Los cuatro nombres siguen siendo los stubs que `install` escribe en los
# proyectos de usuario (la skill instalada se actualiza aparte, tras el merge).
# En el repo de la skill ya NO hay archivos de raíz con esos nombres: son
# subcomandos de `relay`, declarados en MODULES como cualquier otro módulo.
ENTRADAS: tuple[str, ...] = ("inbox", "focus", "archivar", "gestion")

MODULES: dict[str, tuple[str, str]] = {
    # core (0)
    "gestion": ("core", "config"),
    "umbrales": ("core", "thresholds"),
    "roles": ("core", "roles"),
    "build_cache": ("core", "build_cache"),  # BUILD-COMPARTIDO (#1034): nace con nombre en inglés
    "proyectos": ("core", "projects"),
    "registros": ("core", "records"),
    "firmas": ("core", "signatures"),
    "pid_vivo": ("core", "pid"),
    "consumidor": ("core", "consumer"),
    "dw.contrato": ("core", "receipt_contract"),
    "dw.fases": ("core", "phases"),
    # board (1)
    "status": ("board", "status"),
    "cierra_trailer": ("board", "closes_trailer"),
    "cierre_auto": ("board", "auto_close"),
    "lanzables": ("board", "launchable"),
    "cola_tickets": ("board", "ticket_queue"),
    "pendientes": ("board", "pending"),
    "focus": ("board", "focus"),
    "archivar": ("board", "archive"),
    "archivar_foco": ("board", "focus_mantener"),  # FOCO-COHERENTE R2: mantenimiento del ancla
    "cierre_pr": ("board", "pr_close"),
    # messaging (1) — enmienda PAQUETE-MESSAGING: mailbox/ tapaba a la stdlib.
    "inbox": ("messaging", "mailbox"),
    "al_dueno": ("messaging", "to_owner"),
    "destino_valido": ("messaging", "recipient"),
    "ruteo": ("messaging", "routing"),
    "estado_avisos": ("messaging", "state_notices"),
    # AUTORIZACION-TIPADA: mismo nivel que sus imports (inbox, ruteo, roles):
    # no agrega aristas a capas.txt, que solo puede bajar.
    "autorizacion": ("messaging", "authorization"),
    # harness (1) — el puerto vive en harness/__init__.py (DUDA 2a)
    "harness": ("harness", "__init__"),
    "harness_evidencia": ("harness", "evidence"),
    "procesos": ("harness", "processes"),
    # worktree (2)
    "dw.nucleo": ("worktree", "state"),
    "dw.entrega": ("worktree", "delivery"),
    "dw.registro": ("worktree", "register"),
    "dw.lineas": ("worktree", "lines"),
    "dw.aprobaciones": ("worktree", "approvals"),
    "dw.cierre": ("worktree", "close"),
    "dw.transicion": ("worktree", "transition"),
    "dw.rojo_base": ("worktree", "base_red"),
    "dw.congela": ("worktree", "freeze"),
    "dw.origen": ("worktree", "origin"),
    "dw.pr_mergeada": ("worktree", "merged_pr"),
    "dw.preview": ("worktree", "preview"),
    "dw.frontera_pr": ("worktree", "pr_boundary"),
    "dw.merge_previo": ("worktree", "merge_precheck"),
    "dw.motor_integrar": ("worktree", "engine_integrate"),
    "dw.motor_reconciliar": ("worktree", "engine_reconcile"),
    "dw.motor_registrar": ("worktree", "engine_register"),
    "dw.motor_resume": ("worktree", "engine_resume"),  # DEV-DETENIDO-DESPIERTA
    "dw.abrir_pr": ("worktree", "open_pr"),
    "dw.integrable": ("worktree", "integrable"),
    "dw.revision": ("worktree", "review"),
    "motor": ("worktree", "engine"),
    "batch": ("worktree", "batch"),  # LOTE-CHICOS: módulo nuevo, nombre en inglés (M-2167)
    "pr_watch": ("worktree", "pr_watch"),
    "despliegue": ("worktree", "deploy"),
    "preview_process": ("worktree", "preview_process"),
    "reviewer": ("worktree", "reviewer"),  # REVISOR-UNA-VUELTA: módulo nuevo declarado (M-2286)
    # gate (2)
    "dw.gate": ("gate", "runner"),
    "dw.rojo": ("gate", "red"),
    "dw.repite": ("gate", "rerun"),
    "dw.fallos": ("gate", "failures"),
    "dw.gate_estado": ("gate", "gate_status"),
    "gate_cola": ("gate", "queue"),
    "drenaje_fondo": ("gate", "drain"),
    "candados": ("gate", "locks"),
    "trinquete": ("gate", "ratchet_bridge"),
    "frontera": ("gate", "boundary"),
    # wakeup (2) — el paquete se llama wakeup/ (DUDA 2b)
    "despertar": ("wakeup", "wake"),
    "despertar_nucleo": ("wakeup", "wake_core"),
    "wake_nucleo": ("wakeup", "wake_loop"),
    "pm_sessions": ("wakeup", "sessions"),
    "muestreo_tokens": ("wakeup", "token_samples"),
    "servicio_fresco": ("wakeup", "fresh_service"),
    # launcher (2)
    "lanzar": ("launcher", "launch"),
    "drenador_dev": ("launcher", "dev_drainer"),
    "carga": ("launcher", "load"),
    "costo_fondo": ("launcher", "background_cost"),
    "tick_plazo": ("launcher", "deadline_tick"),
    # sweep (3)
    "barrido": ("sweep", "sweep"),
    "barrido_maquina": ("sweep", "machine_sweep"),
    "vigilar": ("sweep", "watch"),
    "stale_worktrees": ("sweep", "stale_worktrees"),
    "archivo_sesiones": ("core", "session_archive"),  # CORTE-CAPAS-FONDO R3: primitiva baja (solo archivos de sesión)
    "skill_al_dia": ("sweep", "skill_sync"),
    "log_fondo_rota": ("sweep", "log_rotate"),
    "foco_juez": ("sweep", "foco"),  # FOCO-COHERENTE R2: el juez del ancla en el barrido
    # observe (3)
    "pulso": ("observe", "pulse"),
    "panel": ("observe", "panel"),
    "refresh_bg": ("observe", "refresh_bg"),
    "teclado": ("observe", "keys"),
    "observa": ("observe", "observe"),
    "observa_devs": ("observe", "observe_devs"),
    "dream": ("observe", "dream"),
    "tablero_dream": ("observe", "dream_board"),
    "auditoria": ("observe", "audit"),
    "mejora": ("observe", "improve"),
    "comparar_harness": ("observe", "compare_harness"),
    "check_report": ("observe", "check_report"),
    "medir": ("observe", "measure"),
    "estilo": ("observe", "style"),
    "patrones": ("observe", "patrones"),
    "estado": ("observe", "role_status"),
    "pulso_roles": ("observe", "pulse_roles"),
    # cli (4)
    "relay": ("cli", "relay"),
    "dev_worktree": ("cli", "dev_worktree"),
    "wake": ("cli", "wake"),
    # dist (4)
    "build": ("dist", "build"),
    "publicar": ("dist", "publish"),
    "update": ("dist", "update"),
    "install": ("dist", "install"),
}


def nombre(viejo: str) -> str:
    """Identificador canónico `<paquete>/<nuevo>` de un módulo de la tabla."""
    paquete, nuevo = MODULES[viejo]
    return f"{paquete}/{nuevo}"


def capa(viejo: str) -> int:
    """Capa del paquete al que pertenece un módulo de la tabla."""
    return LAYERS[MODULES[viejo][0]]


def nombres_nuevos(paquete: str) -> set[str]:
    """Stems nuevos declarados para un paquete en la tabla."""
    return {nuevo for p, nuevo in MODULES.values() if p == paquete}
