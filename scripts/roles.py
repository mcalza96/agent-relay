"""Punto único de edición de roles, harness, modelo y permisos.

Enmienda 19:4x: `.agent-relay/proyecto.toml` es el archivo único y lo abre solo
`dw/contrato.py`. Aquí no se abre ningún TOML: la sección `[roles]` se lee del
dict que devuelve `contrato.leer` (con la reserva y `[project]` ya resueltas).
Si no hay archivo rige el comportamiento histórico.

Este módulo responde las dos preguntas del ticket:

  * ¿este buzón puede ejecutar X?  -> `puede` / `exigir`
  * ¿qué harness y modelo usa el rol R? -> `harness` / `modelo` / `harness_modelo`

Además concentra el predicado «es PM» (`es_pm`): todos los sitios que antes
hacían `buzon.startswith("PM-")` lo consultan aquí, sin repetir la regla.
Ningún otro módulo del núcleo debe contener un buzón de rol como literal: los
nombres históricos viven aquí (`PO_POR_DEFECTO`, `TECNICA_POR_DEFECTO`).
"""
from __future__ import annotations

import os
import re
import sys

import gestion
from dw import contrato

PO_POR_DEFECTO = "PO"
TECNICA_POR_DEFECTO = "claude"

# Lista cerrada del ticket. Una acción fuera de aquí es error de configuración.
ACCIONES = frozenset({
    "aprobar:tecnica", "aprobar:po", "mergear", "cerrar",
    "asignar", "sin-rojo", "candados-ok",
})
# Un harness es conocido si su puerto existe en el directorio de adapters: la
# lista la descubre el filesystem, no un literal que haya que editar. Sin
# puertos instalados no se valida (comportamiento histórico).
_ADAPTERS = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "adapters")
try:
    HARNESS_CONOCIDOS = frozenset(
        nombre for nombre in os.listdir(_ADAPTERS)
        if os.path.isfile(os.path.join(_ADAPTERS, nombre, "wake.py")))
except OSError:
    HARNESS_CONOCIDOS = frozenset()

_ROLES_BASE = {"po": PO_POR_DEFECTO, "tecnica": TECNICA_POR_DEFECTO}

# Candado 1: excepciones explícitas y justificadas al «ningún buzón de rol como
# literal fuera de roles.py». Rutas relativas al puerto; ninguna es el buzón de
# un rol del [roles]:
EXCEPCIONES_LITERALES = {
    "claude/harness.py": "'claude' es el nombre del harness (binario y puerto), no un buzón de rol.",
    "claude/wake.py": "'claude' es el ejecutable del harness, no un buzón de rol.",
    "scripts/al_dueno.py": "default histórico del asistente del dueño, no el buzón de un rol de [roles].",
    "scripts/dream.py": "'claude' filtra el remitente de un evento, no resuelve un rol.",
    "scripts/inbox.py": "'claude'/'po' son claves de un contador de vistos por ticket, no buzones.",
}


def _es_buzon_valido(nombre: str) -> bool:
    """Nombre de buzón aceptable (misma regla que `inbox.NAME`)."""
    return (isinstance(nombre, str) and len(nombre) >= 1
            and nombre[0].isalnum()
            and all(c.isalnum() or c in "._-" for c in nombre))


def _raiz_por_defecto() -> str:
    """Raíz de la gestión para quien no pasa `base` (PO-RETIRO).

    Se ancla en el repo que contiene este módulo, nunca en el cwd: así la
    resolución no cambia según desde dónde se invoque el script.
    """
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    return gestion.raiz_gestion(repo)


_TOPE_NIVELES = 6


def _raiz(base: str | os.PathLike | None) -> str:
    """Directorio cuya configuración se consulta.

    Sube desde `base` hasta encontrar un directorio con config (los buzones
    viven en `<gestion>/inbox` y la config, un nivel arriba). Los nombres de
    archivo los decide `contrato.ruta`: aquí solo se comprueba existencia.
    """
    if base is None:
        return _raiz_por_defecto()
    orig = os.fspath(base)
    partida = os.path.dirname(os.path.abspath(orig)) if os.path.isfile(orig) else os.path.abspath(orig)
    nivel = partida
    for _ in range(_TOPE_NIVELES):
        if contrato.ruta(nivel) is not None:
            return nivel
        superior = os.path.dirname(nivel)
        if superior == nivel:
            break
        nivel = superior
    return partida


def ruta_config(base: str | os.PathLike | None = None) -> str | None:
    """Ruta de la config vigente; la decide `contrato.py`, no este módulo."""
    return contrato.ruta(_raiz(base))


def _validar(datos: dict, ruta: str | None) -> dict:
    """Valida la sección `[roles]`: acciones y harness cerrados (candado 5)."""
    roles = datos.get("roles") or {}
    if not isinstance(roles, dict):
        raise ValueError(f"{ruta or contrato.RUTA_CONFIG}: [roles] debe ser una tabla")
    origen = ruta or contrato.RUTA_CONFIG
    for rol, entrada in roles.items():
        if not isinstance(entrada, dict):
            raise ValueError(f"{origen}: [roles.{rol}] debe ser una tabla")
        buzon = entrada.get("buzon")
        if buzon is not None and not _es_buzon_valido(buzon):
            raise ValueError(f"{origen}: [roles.{rol}].buzon inválido ({buzon!r})")
        acciones = entrada.get("acciones", [])
        if not isinstance(acciones, (list, tuple)):
            raise ValueError(f"{origen}: [roles.{rol}].acciones debe ser una lista")
        for accion in acciones:
            if accion not in ACCIONES:
                raise ValueError(f"{origen}: [roles.{rol}] acción desconocida {accion!r}")
        harness = entrada.get("harness")
        if harness is not None and HARNESS_CONOCIDOS and harness not in HARNESS_CONOCIDOS:
            raise ValueError(f"{origen}: [roles.{rol}] harness desconocido {harness!r}")
        modelo = entrada.get("modelo")
        if modelo is not None and (not isinstance(modelo, str) or not modelo.strip()):
            raise ValueError(f"{origen}: [roles.{rol}].modelo debe ser una cadena no vacía")
    return roles


def config(base: str | os.PathLike | None = None) -> dict:
    """Configuración vigente y validada (enmienda 19:4x).

    La abre `contrato.leer`, una sola vez y en un solo módulo. `[por_defecto]`
    de la misma config completa lo que `[roles]` no declara; lo declarado gana
    en caso de solape. `datos` es la config completa (la usa `aprobaciones`).
    """
    datos = contrato.leer(_raiz(base))
    origen = ruta_config(base)
    por_defecto = datos.get("por_defecto") or {}
    if not isinstance(por_defecto, dict):
        raise ValueError(f"{origen or contrato.RUTA_CONFIG}: [por_defecto] debe ser una tabla")
    declarados = datos.get("roles") or {}
    if not isinstance(declarados, dict):
        raise ValueError(f"{origen or contrato.RUTA_CONFIG}: [roles] debe ser una tabla")
    roles: dict = {}
    for rol in dict.fromkeys([*por_defecto, *declarados]):
        defecto = por_defecto.get(rol) or {}
        if not isinstance(defecto, dict):
            raise ValueError(f"{origen or contrato.RUTA_CONFIG}: [por_defecto.{rol}] debe ser una tabla")
        declarado = declarados.get(rol) or {}
        if not isinstance(declarado, dict):
            raise ValueError(f"{origen or contrato.RUTA_CONFIG}: [roles.{rol}] debe ser una tabla")
        roles[rol] = {**defecto, **declarado}
    roles = _validar({"roles": roles}, origen)
    return {"roles": roles, "datos": datos, "ruta": origen, "ruta_roles": origen}


def po(base: str | os.PathLike | None = None) -> str:
    """Buzón del rol PO (producto + técnica). Lee la configuración."""
    return (config(base)["roles"].get("po") or {}).get("buzon") or PO_POR_DEFECTO


def tecnica(base: str | os.PathLike | None = None) -> str:
    """Buzón de la firma técnica: la misma identidad que el rol PO."""
    return (config(base)["roles"].get("tecnica") or {}).get("buzon") or TECNICA_POR_DEFECTO


def es_pm(buzon: str | None, base: str | os.PathLike | None = None) -> bool:
    """¿Es un buzón gestionado: el rol PO o una línea `PM-<línea>`?

    Predicado único (origen: `pm_sessions.managed`). Sustituye a los
    `startswith("PM-")` repetidos; `publicar`, `vigilar`, `relay`,
    `archivo_sesiones`, `pm_sessions` y el wake lo consultan aquí.
    """
    return bool(buzon) and (buzon == po(base) or buzon.startswith("PM-"))


def roles_de_buzon(buzon: str, base: str | os.PathLike | None = None) -> frozenset[str]:
    """Roles que ocupa hoy `buzón` (po y técnica pueden coincidir)."""
    declarados = set(config(base)["roles"]) | set(_ROLES_BASE)
    return frozenset(rol for rol in sorted(declarados)
                     if buzon_de_rol(rol, base) == buzon)


def buzones_del_rol(base: str | os.PathLike | None = None) -> list:
    """Buzones del rol sin duplicados (para avisos a quien firma)."""
    return list(dict.fromkeys([po(base), tecnica(base)]))


def buzon_de_rol(rol: str, base: str | os.PathLike | None = None) -> str | None:
    """Buzón declarado para `rol`, o None si el rol no tiene buzón."""
    if rol == "po":
        return po(base)
    if rol == "tecnica":
        return tecnica(base)
    return (config(base)["roles"].get(rol) or {}).get("buzon")


def acciones(rol: str, base: str | os.PathLike | None = None) -> tuple[str, ...]:
    """Lista cerrada de acciones permitidas al `rol`."""
    return tuple((config(base)["roles"].get(rol) or {}).get("acciones", ()))


def puede(buzon: str, accion: str, base: str | os.PathLike | None = None) -> bool:
    """¿Puede este buzón ejecutar `accion`?

    Sin archivo de configuración vale el comportamiento histórico (todo
    permitido) para no romper proyectos consumidores que aún no migraron. Con
    configuración, una acción no listada para el rol del buzón se rechaza.
    """
    cfg = config(base)
    if cfg["ruta_roles"] is None:
        return True
    if accion not in ACCIONES:
        return False
    roles = cfg["roles"]
    if not roles:
        return True
    # Config heredada (p. ej. la que solo declara `[roles.po].buzon`): antes
    # de ROLES-CONFIG no existían `acciones`, así que no puede clausurar todo.
    if not any((entrada.get("acciones") or []) for entrada in roles.values()
               if isinstance(entrada, dict)):
        return True
    for rol, entrada in roles.items():
        if accion not in (entrada.get("acciones") or ()):
            continue
        if buzon_de_rol(rol, base) == buzon:
            return True
    return False


def exigir(buzon: str, accion: str, base: str | os.PathLike | None = None) -> None:
    """Rechaza con mensaje claro si el buzón no puede ejecutar `accion`."""
    if not puede(buzon, accion, base):
        raise ValueError(f"el buzón {buzon!r} no tiene la acción {accion!r} "
                         f"en [roles] ({ruta_config(base) or contrato.RUTA_CONFIG})")


def harness(rol: str, base: str | os.PathLike | None = None) -> str | None:
    """Harness del `rol`, o None si la configuración no lo declara."""
    return (config(base)["roles"].get(rol) or {}).get("harness")


def modelo(rol: str, base: str | os.PathLike | None = None) -> str | None:
    """Modelo del `rol`, o None si la configuración no lo declara."""
    return (config(base)["roles"].get(rol) or {}).get("modelo")


def harness_modelo(rol: str, base: str | os.PathLike | None = None) -> tuple[str | None, str | None]:
    """(harness, modelo) del `rol` para el lanzador y el despertar."""
    return harness(rol, base), modelo(rol, base)


_ID_DECISION = re.compile(r"\b(?:M|D)-\d+\b")


def decision_citada(root: str | os.PathLike | None, accion: str, motivo: str = "") -> bool:
    """¿Hay una decisión del dueño que cite `accion`?

    Se busca en `decisiones/*.md` de la gestión o en una sección
    `[decisión-dueño]` del buzón. El motivo de la CLI puede traer un id
    (`M-NNN`); si lo trae, la decisión debe contener ese id.
    """
    if not (motivo or "").strip():
        return False
    gestion_root = os.fspath(root) if root is not None else _raiz_por_defecto()
    token = accion.replace("--", "")
    ids = set(_ID_DECISION.findall(motivo))
    # El motivo debe citar la decisión (p. ej. "OK del dueño M-NNN: ..."): un
    # motivo sin id no puede acreditarla aunque exista un archivo que hable
    # de la acción.
    if not ids:
        return False
    archivos: list[str] = []
    decisiones = os.path.join(gestion_root, "decisiones")
    if os.path.isdir(decisiones):
        archivos += [os.path.join(decisiones, n) for n in sorted(os.listdir(decisiones))
                     if n.endswith(".md")]
    inbox_dir = os.path.join(gestion_root, "inbox")
    if os.path.isdir(inbox_dir):
        archivos += [os.path.join(inbox_dir, n) for n in sorted(os.listdir(inbox_dir))
                     if n.endswith(".md")]
    for archivo in archivos:
        try:
            texto = open(archivo, encoding="utf-8").read()
        except OSError:
            continue
        if token not in texto and accion not in texto:
            continue
        if ids and not any(i in texto for i in ids):
            continue
        return True
    return False


def exigir_decision_dueno(buzon: str, accion: str, motivo: str = "",
                          root: str | os.PathLike | None = None,
                          base: str | os.PathLike | None = None) -> None:
    """Una acción de `roles.dueno` exige decisión registrada que la cite.

    Solo rige cuando la configuración declara la acción: sin configuración
    (proyectos que aún no migraron) el comportamiento es el histórico.
    """
    cfg = config(base)
    if cfg["ruta_roles"] is None:
        return
    declarada = any(accion in (entrada.get("acciones") or ())
                    for entrada in cfg["roles"].values() if isinstance(entrada, dict))
    if not declarada:  # configuración heredada: la acción aún no está bajo [roles]
        return
    exigir(buzon, accion, base)
    if not decision_citada(root, accion, motivo):
        raise ValueError(f"{accion} exige una decisión del dueño que lo cite "
                         f"(p. ej. 'OK del dueño M-NNN: motivo')")


if __name__ == "__main__":
    # Sin `main()`: no es un módulo despachable, solo imprime el buzón del
    # rol para consumidores fuera de Python (el guard JS lo invoca una vez
    # por proceso y cachea el valor). Uso: `roles.py [base]`.
    base = sys.argv[1] if len(sys.argv) > 1 else None
    print(po(base))
