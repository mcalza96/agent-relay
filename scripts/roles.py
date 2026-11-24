"""Punto único de edición del rol PO-TECNICO (PO-TECNICO).

El buzón del rol PO (producto + técnica, lo ocupa la sesión de claude) se
resuelve aquí y en ningún otro sitio: ningún otro módulo contiene el literal.
Lee la configuración (`[roles.po]` y `[roles.tecnica]` en
`.agent-relay/config.toml`, y como reserva en `.scrum.toml`); sin
configuración vale el buzón histórico. La configuración es dato de la
instalación: vive en la raíz de la gestión (la misma que resuelve
`gestion.raiz_gestion`), no en el repo ni en el cwd. El repo solo cambia
la resolución de esa raíz. La absorción futura por ROLES-CONFIG mantiene
esta función como fachada: solo cambia de dónde sale el valor.
"""
from __future__ import annotations

import os
import sys
import tomllib

import gestion

PO_POR_DEFECTO = "PO"
TECNICA_POR_DEFECTO = "claude"

# Prioridad de fuentes (ROLES-CONFIG candado 4): si existen los dos, manda
# `.agent-relay/config.toml`; si solo existe `.scrum.toml`, se lee con aviso.
_CONFIG_NOMBRES = (".agent-relay/config.toml", ".scrum.toml")
_TOPE_NIVELES = 6


def _es_buzon_valido(nombre: str) -> bool:
    """Nombre de buzón aceptable (misma regla que `inbox.NAME`)."""
    return (isinstance(nombre, str) and len(nombre) >= 1
            and nombre[0].isalnum()
            and all(c.isalnum() or c in "._-" for c in nombre))


def _tabla_roles(ruta_config: str, rol: str) -> str | None:
    """Buzón de `rol` en el archivo de configuración, o None si no lo declara."""
    try:
        with open(ruta_config, encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return None
    try:
        datos = tomllib.loads(texto)
    except (OSError, tomllib.TOMLDecodeError):
        return None
    seccion = datos.get("roles") or {}
    if not isinstance(seccion, dict):
        return None
    entrada = seccion.get(rol) or {}
    if not isinstance(entrada, dict):
        return None
    buzon = entrada.get("buzon")
    if buzon is None:
        return None
    if not _es_buzon_valido(buzon):
        raise ValueError(f"{ruta_config}: [roles.{rol}].buzon inválido ({buzon!r})")
    return buzon


def _raiz_por_defecto() -> str:
    """Raíz de la gestión para quien no pasa `base` (PO-RETIRO).

    Se ancla en el repo que contiene este módulo, nunca en el cwd: así la
    resolución no cambia según desde dónde se invoque el script. La env var
    `SCRUM_GESTION` y la metadata del worktree ganan aquí igual que en
    `gestion.raiz_gestion`.
    """
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    return gestion.raiz_gestion(repo)


def _localizar(base: str | os.PathLike | None, nombre: str) -> str | None:
    """Archivo `nombre` más cercano subiendo desde `base` (o la gestión)."""
    if base is None:
        partida = _raiz_por_defecto()
    else:
        partida = os.fspath(base)
        if os.path.isfile(partida):
            partida = os.path.dirname(os.path.abspath(partida))
    nivel = os.path.abspath(partida)
    for _ in range(_TOPE_NIVELES):
        candidato = os.path.join(nivel, nombre)
        if os.path.isfile(candidato):
            return candidato
        superior = os.path.dirname(nivel)
        if superior == nivel:
            break
        nivel = superior
    return None


def _buzon(base: str | os.PathLike | None, rol: str, defecto: str) -> str:
    """Buzón del `rol`: primera fuente que lo declare, o el histórico."""
    for nombre in _CONFIG_NOMBRES:
        ruta = _localizar(base, nombre)
        if ruta is None:
            continue
        buzon = _tabla_roles(ruta, rol)
        if buzon is not None:
            return buzon
    return defecto


def po(base: str | os.PathLike | None = None) -> str:
    """Buzón del rol PO (producto + técnica). Lee la configuración."""
    return _buzon(base, "po", PO_POR_DEFECTO)


def tecnica(base: str | os.PathLike | None = None) -> str:
    """Buzón de la firma técnica: la misma identidad que el rol PO."""
    return _buzon(base, "tecnica", TECNICA_POR_DEFECTO)


def buzones_del_rol(base: str | os.PathLike | None = None) -> list:
    """Buzones del rol sin duplicados (para avisos a quien firma)."""
    return list(dict.fromkeys([po(base), tecnica(base)]))


if __name__ == "__main__":
    # Sin `main()`: no es un módulo despachable, solo imprime el buzón del
    # rol para consumidores fuera de Python (el guard JS lo invoca una vez
    # por proceso y cachea el valor). Uso: `roles.py [base]`.
    base = sys.argv[1] if len(sys.argv) > 1 else None
    print(po(base))
