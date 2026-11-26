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
CLAVES = frozenset(c for claves in CAPACIDADES.values() for c in claves)


def leer(proyecto):
    """Único lugar que lee la configuración. Sin archivo o TOML roto: vacío.

    Manda `.agent-relay/proyecto.toml`; si solo existe `.scrum.toml` se lee con
    aviso (ROLES-CONFIG candado 4, enmienda M-1511).
    """
    for nombre in (".agent-relay/proyecto.toml", ".scrum.toml", "scrum.toml"):
        ruta = os.path.join(proyecto, nombre)
        if not os.path.isfile(ruta):
            continue
        if nombre != ".agent-relay/config.toml":
            import sys
            print(f"[aviso] .agent-relay/proyecto.toml no existe; leyendo {nombre} ({ruta}).",
                  file=sys.stderr)
        try:
            with open(ruta, "rb") as f:
                return tomllib.load(f)
        except (OSError, tomllib.TOMLDecodeError):
            return {}
    return {}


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
            estados[capacidad] = estado_declarada({c: datos[c] for c in claves})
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
