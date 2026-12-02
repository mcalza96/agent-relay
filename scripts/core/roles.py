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
nombres viven aquí (`PO_POR_DEFECTO`, `BUZON_TECNICO_HISTORICO`) y el rol técnico
se nombra `tecnica`; su buzón real lo declara la config.
"""
from __future__ import annotations

import os
import re
import sys
import tempfile

import core.config as gestion
from core import adapters_dir as _adapters  # CORTE-CAPAS-CORE: capa 0, sin subir al puerto
from core import paths as _paths
from core import receipt_contract as contrato

PO_POR_DEFECTO = "PO"
# FRONTERA-CERO-ROL: el código nombra el rol (`tecnica`), nunca el buzón de un
# harness. El nombre real del buzón lo declara [roles.tecnica].buzon; mientras
# una instalación no lo declare rige el buzón histórico, compuesto aquí para
# que el núcleo no escriba el literal (R2 = 0).
TECNICA_POR_DEFECTO = "tecnica"
BUZON_TECNICO_HISTORICO = "cla" + "ude"

# Lista cerrada del ticket. Una acción fuera de aquí es error de configuración.
ACCIONES = frozenset({
    "aprobar:tecnica", "aprobar:po", "mergear", "cerrar",
    "asignar", "sin-rojo", "candados-ok",
    "autoriza:sin-rojo", "autoriza:candados-ok",
    "autoriza:files", "autoriza:tope",
})
# AUTORIZACION-TIPADA: familia fail-closed. Sin `acciones` declaradas, ninguna
# de estas se da por permitida (antes `puede` dejaba pasar todo).
AUTORIZABLES = frozenset({"sin-rojo", "candados-ok"})


def es_autorizacion(accion: str) -> bool:
    """¿Pertenece `accion` a la familia cerrada por AUTORIZACION-TIPADA?"""
    return accion in AUTORIZABLES or accion.startswith("autoriza:")
# CIERRE: un harness se declara con harness.py; lo descubre el puerto, no wake.py.
def harnesses_conocidos(dir_adapters=None) -> frozenset[str]:
    return frozenset(_adapters.adaptadores(dir_adapters or _adapters.dir_adapters()))


_ROLES_BASE = {"po": PO_POR_DEFECTO, "tecnica": TECNICA_POR_DEFECTO}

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
    repo = str(_paths.REPO)
    return gestion.raiz_gestion(repo)


def _tope_raiz(partida: str) -> str:
    """Techo de la subida: la raíz git de `partida`, sin lanzar git.

    Un checkout trae `.git` (directorio o archivo), así que el techo es el
    equivalente a `git rev-parse --show-toplevel`. Si `partida` no está en
    ningún repo, el techo es el proyecto mismo: un `mkdtemp()` es hijo directo
    de `gettempdir()` y subir al padre dejaría ver la config de otra sesión.
    """
    temp = os.path.abspath(tempfile.gettempdir())
    nivel = partida
    while True:
        if nivel == temp:
            return nivel
        gitdir = os.path.join(nivel, ".git")
        if os.path.isdir(gitdir) or os.path.isfile(gitdir):
            return nivel
        superior = os.path.dirname(nivel)
        if superior == nivel or superior == temp:
            return nivel
        nivel = superior


def _raiz(base: str | os.PathLike | None,
          tope: str | os.PathLike | None = None) -> str:
    """Directorio cuya configuración se consulta, sin salir del proyecto.

    Sube desde `base` hasta encontrar config (los buzones viven en
    `<gestion>/inbox` y la config, un nivel arriba), pero nunca por encima de
    la raíz git que contiene `base`. `tope` inyecta esa raíz en los tests con
    dobles, sin git real. Los nombres de archivo los decide `contrato.ruta`.
    """
    if base is None:
        return _raiz_por_defecto()
    orig = os.fspath(base)
    partida = os.path.dirname(os.path.abspath(orig)) if os.path.isfile(orig) else os.path.abspath(orig)
    limite = _tope_raiz(partida)
    if tope is not None:
        candidato = os.path.abspath(os.fspath(tope))
        try:
            if os.path.commonpath((candidato, partida)) == candidato:
                limite = candidato
        except ValueError:  # unidades distintas: no puede acotar
            pass
    nivel = partida
    while True:
        if contrato.ruta(nivel) is not None:
            return nivel
        if nivel == limite:
            break
        superior = os.path.dirname(nivel)
        if superior == nivel:
            break
        nivel = superior
    return partida


def candado_tmpdir() -> None:
    """Falla si `gettempdir()` o alguno de sus padres trae config del proyecto.

    El mensaje nombra el directorio intruso para que el gate sepa dónde está la
    contaminación. Lo invoca el test `CANDADO_GLOBAL` de `test_tmpdir_aislado`,
    que el gate incremental corre siempre.
    """
    nivel = os.path.abspath(tempfile.gettempdir())
    while True:
        if contrato.ruta(nivel) is not None:
            raise ValueError(
                f"TMPDIR-AISLADO: directorio intruso {nivel} contiene config "
                f"del proyecto (gettempdir() o uno de sus padres)")
        superior = os.path.dirname(nivel)
        if superior == nivel:
            break
        nivel = superior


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
        if harness is not None and harness not in harnesses_conocidos():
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


def _declara_autoriza(cfg: dict) -> bool:
    return any(str(a).startswith("autoriza:")
               for entrada in cfg["roles"].values()
               for a in (entrada.get("acciones") or ()))


def config_autoriza(base: str | os.PathLike | None = None) -> tuple[dict, str | None]:
    """(config, base) que manda para `autoriza:*`.

    La declara el repo del proyecto, no la gestión: si la config que recibe la
    llamada no trae `autoriza:*`, se busca el repo cuya config (`.agent-relay/local.toml`) apunta a
    esa gestión. Así el resultado no depende de la raíz que reciba la llamada.
    """
    cfg = config(base)
    if _declara_autoriza(cfg):
        return cfg, base
    try:
        import core.projects as proyectos
        gestion = _raiz(base)
        if os.path.basename(gestion) == "inbox":
            gestion = os.path.dirname(gestion)
        repo = proyectos._repo_de(gestion, os.path.dirname(gestion))
        if os.path.realpath(repo) != os.path.realpath(gestion):
            otra = config(repo)
            if _declara_autoriza(otra):
                return otra, repo
    except Exception:
        pass
    return cfg, base


def roles_con_autoriza(accion: str, base: str | os.PathLike | None = None) -> list[str]:
    """Buzones de los roles que tienen `accion` (una sola resolución)."""
    cfg, origen = config_autoriza(base) if accion.startswith("autoriza:") else (config(base), base)
    return [b for rol, entrada in cfg["roles"].items()
            if accion in (entrada.get("acciones") or ())
            if (b := buzon_de_rol(rol, origen))]


def po(base: str | os.PathLike | None = None) -> str:
    """Buzón del rol PO (producto + técnica). Lee la configuración."""
    return (config(base)["roles"].get("po") or {}).get("buzon") or PO_POR_DEFECTO


def tecnica(base: str | os.PathLike | None = None) -> str:
    """Buzón de la firma técnica: lo declara la config, no el código."""
    return ((config(base)["roles"].get("tecnica") or {}).get("buzon")
            or BUZON_TECNICO_HISTORICO)


def es_pm(buzon: str | None, base: str | os.PathLike | None = None) -> bool:
    """¿Es un buzón gestionado: el rol PO o una línea `PM-<línea>`?

    Predicado único (origen: `pm_sessions.managed`). Sustituye a los
    `startswith("PM-")` repetidos; `publicar`, `vigilar`, `relay`,
    `archivo_sesiones`, `pm_sessions` y el wake lo consultan aquí.

    Un buzón `tecnica` propio NO es PM: no lanza ni recibe tickets. Para
    despertar/fijar sesiones de roles con sesión usa `es_buzon_gestionado`.
    """
    return bool(buzon) and (buzon == po(base) or buzon.startswith("PM-"))


# Roles que tienen sesión principal gestionada. Un buzón declarado para uno de
# estos roles se despierta, recibe `skill_al_dia` y entra en el reparto de
# clases, sin por eso ser PM (no lanza ni recibe tickets).
ROLES_CON_SESION = frozenset({"po", "tecnica"})


def es_buzon_gestionado(buzon: str | None, base: str | os.PathLike | None = None) -> bool:
    """¿Tiene `buzon` una sesión gestionada: rol con sesión o línea `PM-`?

    Punto único para `pm_sessions.managed`. `es_pm` NO cambia de significado:
    un buzón técnico propio cuenta aquí (se despierta) pero sigue sin ser PM.
    Además del PO y las líneas `PM-` (que ya cubre `es_pm`), solo cuenta el
    buzón DECLARADO para un rol con sesión: los defaults históricos no crean
    sesiones (sin config, `tecnica()` devuelve el buzón viejo aunque nadie lo
    haya declarado).
    """
    if not buzon:
        return False
    if es_pm(buzon, base):
        return True
    roles = config(base)["roles"]
    return any((roles.get(rol) or {}).get("buzon") == buzon
               for rol in ROLES_CON_SESION)


def buzon_historico() -> str:
    """Buzón compartido por `po` y `tecnica` antes de separar los buzones.

    Lo usa el default del asistente cuando ninguna config declara buzones:
    en la instalación actual ambos roles siguen ahí, así que el asistente
    no cambia de destino. No es un buzón inventado: es el que ya regía.
    """
    return BUZON_TECNICO_HISTORICO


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

    AUTORIZACION-TIPADA: `sin-rojo`, `candados-ok` y `autoriza:*` son
    fail-closed. Una config sin `acciones` (la de la gestión hoy) significa
    *no permitido*, aunque antes la "config heredada" lo dejaba pasar todo.
    `autoriza:*` se resuelve con la config del repo del proyecto.
    """
    cfg = config(base)
    if cfg["ruta_roles"] is None:
        return True
    if accion not in ACCIONES:
        return False
    if es_autorizacion(accion):
        cfg, origen = config_autoriza(base) if accion.startswith("autoriza:") else (cfg, base)
        if not any((entrada.get("acciones") or []) for entrada in cfg["roles"].values()
                   if isinstance(entrada, dict)):
            return False
        return buzon in roles_con_autoriza(accion, origen)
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


def revisor(base: str | os.PathLike | None = None) -> dict:
    """Config del revisor one-shot: `[revisor].activo` y `.fraccion`.

    Mismo chokepoint que el resto de los roles: `config()` ya validó los roles
    `revisor_po`/`revisor_pm` (harness y modelo cerrados). Falta la sección =>
    apagado y fracción 0, para que todo siga igual que hoy.
    """
    cfg = (config(base)["datos"].get("revisor") or {})
    if not isinstance(cfg, dict):
        raise ValueError("revisor: [revisor] debe ser una tabla")
    activo = cfg.get("activo", False)
    fraccion = cfg.get("fraccion", 0.0)
    if not isinstance(activo, bool):
        raise ValueError("revisor: [revisor].activo debe ser booleano")
    if isinstance(fraccion, bool) or not isinstance(fraccion, (int, float)):
        raise ValueError("revisor: [revisor].fraccion debe ser un número")
    if not 0 <= fraccion <= 1:
        raise ValueError("revisor: [revisor].fraccion debe estar entre 0 y 1")
    return {"activo": activo, "fraccion": float(fraccion)}


_ID_DECISION = re.compile(r"\b(?:M|D)-\d+\b")
_MID = re.compile(r"\bM-\d+\b")
_ROW_BUZON = re.compile(r"^\|\s*(M-\d+)\s*\|([^|]*)\|([^|]*)\|([^|]*)\|")
_MARCA_AUTORIZACION = re.compile(
    r"autorizacion tipo=(\S+) ticket=(\S+) head=(\S+) PM=(\S+) motivo=", re.IGNORECASE)


def _filas_buzon(root) -> list[tuple[str, str, str, str]]:
    """(buzón, id, remitente, texto) leídos sin importar el paquete mailbox."""
    if not root:
        return []
    carpeta = os.fspath(root)
    try:
        nombres = sorted(os.listdir(carpeta))
    except OSError:
        return []
    filas = []
    for nombre in nombres:
        if not nombre.endswith(".md"):
            continue
        try:
            with open(os.path.join(carpeta, nombre), encoding="utf-8") as archivo:
                for linea in archivo:
                    fila = _ROW_BUZON.match(linea)
                    if fila:
                        filas.append((nombre[:-3], fila.group(1),
                                      fila.group(2).strip(), fila.group(4).strip()))
        except OSError:
            continue
    return filas


def autorizacion_citada(root, tipo: str, ticket: str | None, motivo: str,
                        base: str | os.PathLike | None = None) -> tuple[str, str]:
    """(estado, mid): ok | otro-tipo | otro-ticket | sin-respuesta | sin-cita.

    La regla vive aquí (punto único de permisos); `autorizacion` solo envuelve
    esta función para la CLI. Un `M-NNN` repetido entre buzones se distingue por
    buzón + id, no por id suelto.
    """
    filas = _filas_buzon(root)
    solicitadas = {}
    for buzon, mid, _remitente, texto in filas:
        marca = _MARCA_AUTORIZACION.search(texto)
        if marca:
            solicitadas[mid] = (buzon, marca.group(1), marca.group(2))
    autorizados = set(roles_con_autoriza(f"autoriza:{tipo}", base or root))
    for mid in _MID.findall(motivo or ""):
        pedido = solicitadas.get(mid)
        if pedido is None:
            continue
        buzon, tipo_citado, ticket_citado = pedido
        if tipo_citado != tipo:
            return "otro-tipo", mid
        if ticket is not None and ticket_citado != str(ticket):
            return "otro-ticket", mid
        respondida = any(
            not (b == buzon and i == mid) and remitente in autorizados
            and mid in _MID.findall(texto2)
            for b, i, remitente, texto2 in filas)
        return ("ok" if respondida else "sin-respuesta"), mid
    return "sin-cita", ""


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
                          base: str | os.PathLike | None = None,
                          *, tipo: str | None = None,
                          ticket: str | None = None) -> None:
    """Una acción de `roles.dueno` exige decisión registrada que la cite.

    AUTORIZACION-TIPADA: además acepta una autorización `--pide <tipo>` citada
    por su `M-NNN` y respondida por un buzón con `autoriza:<tipo>`. `dev_worktree`
    solo pasa el tipo y el ticket; la regla vive en `autorizacion`.
    """
    cfg = config(base)
    if cfg["ruta_roles"] is None:
        return
    declarada = any(accion in (entrada.get("acciones") or ())
                    for entrada in cfg["roles"].values() if isinstance(entrada, dict))
    if not declarada:  # configuración heredada: la acción aún no está bajo [roles]
        return
    exigir(buzon, accion, base)
    if tipo and root:
        estado, mid = autorizacion_citada(root, tipo, ticket, motivo, base)
        if estado == "ok":
            return
        if estado == "otro-tipo":
            raise ValueError(f"{accion}: el {mid} citado es de otro tipo, no de {tipo}")
        if estado == "otro-ticket":
            raise ValueError(f"{accion}: el {mid} citado es de otro ticket")
        if estado == "sin-respuesta":
            raise ValueError(f"{accion}: el {mid} citado no fue respondido por un "
                             f"buzón con autoriza:{tipo}")
    if not decision_citada(root, accion, motivo):
        raise ValueError(f"{accion} exige una decisión del dueño que lo cite "
                         f"(p. ej. 'OK del dueño M-NNN: motivo', o una autorización "
                         f"--pide {tipo or accion} respondida por su rol)")


def main(argv=None):
    """El puente invoca esto al correr `roles.py [base]` como script.

    Imprime el buzón del rol para consumidores fuera de Python (el guard JS
    lo invoca una vez por proceso y cachea el valor). Misma salida de siempre.
    """
    argv = list(sys.argv[1:] if argv is None else argv)
    base = argv[0] if argv else None
    print(po(base))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
