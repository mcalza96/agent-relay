"""Contrato del gate: capacidades, su estado en .scrum.toml y qué se pierde.

F0 del plan núcleo-testing. Solo informa: el bloqueo de D3 llega en GATE-NUCLEO
y ningún módulo del núcleo consume esto todavía. Sin imports relativos para que
`python3 scripts/dw/contrato.py <proyecto>` corra directo desde cualquier cwd.

Los estados siguen el vocabulario de harness.py: `declarada` (la clave está),
`pendiente` (con ticket) y `no-soporta` (con motivo en `[gate_sin]`).
"""
from __future__ import annotations

import os
import sys
import tomllib

# Capacidad -> clave(s) en .scrum.toml. `rojo` necesita el comando y el glob
# de selección; es la única capacidad con dos claves (plan, sección 2.1).
CAPACIDADES = {
    "completa": ("gate",),
    "resultados": ("junit",),
    "afectados": ("gate_entrega",),
    "compartidos": ("compartidos",),
    "rojo": ("rojo", "tests_glob"),
}

# Ticket que entrega cada capacidad. `pendiente` siempre lleva ticket, igual
# que en harness.estado_pendiente().
PENDIENTES = {
    "completa": "GATE-NUCLEO",
    "resultados": "GATE-RESULTADO-UNICO",
    "afectados": "GATE-FAIL-FAST",
    "compartidos": "GATE-FAIL-FAST",
    "rojo": "ROJO-POR-CONTRATO",
}

# Qué deja de verificarse sin la capacidad (columna «Sin ella» del plan).
SIN = {
    "completa": "no hay veredicto ni fases cronometradas: configuración inválida",
    "resultados": "sin conteo, sin fallos con nombre, sin suite vacía, sin tiempos ni NO-REPITE",
    "afectados": "entrega y regate corren la suite completa",
    "compartidos": "nadie fuerza suite completa ni regate en el merge",
    "rojo": "el rojo sin el fix no corre",
}

TABLA_RENUNCIA = "gate_sin"
TABLA_PROYECTO = "project"  # JUNIT-TABLA: tabla, no clave; sus claves valen como si fueran raíz
# Enmienda 19:4x: único archivo de configuración y único lugar que lo abre.
RUTA_CONFIG = ".agent-relay/proyecto.toml"
RUTA_RESERVA = ".scrum.toml"
NOMBRES = (RUTA_CONFIG, RUTA_RESERVA)
# VEREDICTO-UN-JUEZ: claves que una capacidad acepta sin exigirlas para quedar declarada.
OPCIONALES = {"resultados": ("fallos_conocidos",)}

CLAVES = frozenset(c for grupo in (CAPACIDADES, OPCIONALES) for claves in grupo.values() for c in claves)


def ruta(proyecto):
    """Archivo de configuración vigente, o None si no hay ninguno.

    El nombre del archivo (y el de la reserva) se decide solo aquí: nadie más
    conoce `.scrum.toml` como fuente de configuración del proyecto.
    """
    for nombre in NOMBRES:
        candidato = os.path.join(proyecto, nombre)
        if os.path.isfile(candidato):
            return candidato
    return None


def leer(proyecto):
    """Único lugar que abre la configuración. Sin archivo o TOML roto: vacío.

    Manda `RUTA_CONFIG`; si no existe se lee la reserva con aviso. `.agent-relay/config.toml`
    ya no se crea ni se lee: solo se nombra en el aviso para orientar la migración.
    Las claves bajo `[project]` valen como raíz (JUNIT-TABLA).
    """
    origen = ruta(proyecto)
    if origen is None:
        return {}
    if not origen.endswith(RUTA_CONFIG):
        print(f"[aviso] {RUTA_CONFIG} (antes .agent-relay/config.toml) no existe; "
              f"leyendo {RUTA_RESERVA} ({origen}).", file=sys.stderr)
    try:
        with open(origen, "rb") as f:
            datos = tomllib.load(f)
    except (OSError, tomllib.TOMLDecodeError):
        return {}
    tabla = datos.get(TABLA_PROYECTO)
    return {**tabla, **datos} if isinstance(tabla, dict) else datos


def estado_declarada(valores):
    return {"estado": "declarada", "valores": valores}


def estado_pendiente(ticket):
    return {"estado": "pendiente", "ticket": ticket}


def estado_no_soporta(motivo):
    return {"estado": "no-soporta", "motivo": motivo}


def matriz(proyecto):
    """Estado de cada capacidad para un proyecto. La renuncia explícita gana."""
    datos = leer(proyecto)
    sin = datos.get(TABLA_RENUNCIA, {}) or {}
    estados = {}
    for capacidad, claves in CAPACIDADES.items():
        if capacidad in sin:
            estados[capacidad] = estado_no_soporta(sin[capacidad])
        elif all(c in datos for c in claves):
            estados[capacidad] = estado_declarada({c: datos[c] for c in claves + OPCIONALES.get(capacidad, ())
                                                   if c in datos})
        else:
            estados[capacidad] = estado_pendiente(PENDIENTES[capacidad])
    return estados


def junit(proyecto):
    """Ruta relativa del JUnit declarado, o None si la capacidad no está declarada.

    Reemplaza al lector de `gestion.py`: una ruta absoluta o con `..` es un
    error de configuración (el reporte debe vivir dentro del árbol del gate).
    """
    registro = matriz(proyecto)["resultados"]
    if registro["estado"] != "declarada":
        return None
    valor = registro["valores"].get("junit")
    if valor and (os.path.isabs(valor) or ".." in valor.split("/")):
        raise ValueError(f"junit debe ser relativo dentro del árbol del gate: {valor!r}")
    return valor or None


def fallos_conocidos(proyecto):
    """Ruta relativa de la lista de fallos conocidos (capacidad `resultados`), o None."""
    registro = matriz(proyecto)["resultados"]
    valor = registro.get("valores", {}).get("fallos_conocidos")
    if valor and (os.path.isabs(valor) or ".." in valor.split("/")):
        raise ValueError(f"fallos_conocidos debe ser relativo dentro del árbol del gate: {valor!r}")
    return valor or None


def _detalle(registro):
    estado = registro["estado"]
    if estado == "pendiente":
        return f"no declarada; ticket {registro['ticket']}"
    if estado == "no-soporta":
        return f"no soportada; motivo: {registro['motivo']}"
    return "declarada; " + ", ".join(f"{k}={v!r}" for k, v in registro["valores"].items())


def main(argv=None):
    proyecto = (list(sys.argv[1:]) if argv is None else list(argv)) or ["."]
    proyecto = proyecto[0]
    print(f"Capacidades del gate · {os.path.abspath(proyecto)}")
    estados = matriz(proyecto)
    for capacidad in CAPACIDADES:
        registro = estados[capacidad]
        print(f"{capacidad:12} {registro['estado']:12} {_detalle(registro)}")
        print(f"{'':12} {'':12} sin ella: {SIN[capacidad]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
