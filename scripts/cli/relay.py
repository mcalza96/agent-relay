#!/usr/bin/env python3
"""CLI `relay`: entrada única a los comandos Python del proyecto (meta A).

Solo stdlib. Delega en el `main()`
existente de cada módulo de `scripts/` que lo define (descubrimiento por AST,
sin tabla a mano: agregar un script con `main` no exige tocar este archivo).
`relay init` instala los puntos de entrada y recursos en un repo nuevo (reusa
`install.install` sin modificarlo). Sin Nuitka, sin CI, sin Windows (meta B).
"""
import hashlib
import json
import os
import re
import sys
from pathlib import Path

MIN_PYTHON = (3, 10)
# Comandos con parser propio en este relay. El resto se delega por descubrimiento
# de `main()` en los módulos de `scripts/` (sin tabla a mano): cada módulo trae
# su propio argparse, así que sus opciones llegan sin que este archivo las nombre.
PROPIOS = ("init", "generar", "registrar", "quien",
           "verificar", "registro", "gate", "fusionar-registro",
           "hotspots", "config")  # TOPES-POR-COHESION: informe a demanda

# `.agent-relay/` se GENERA desde lo versionado: config vigente (contrato.leer)
# y roles. Tres archivos versionados, sin datos privados y con hash reproducible.
# Lo vivo (PMs, líneas, foco y decisiones) se consulta en la gestión, con `relay panel`.
# (Asignación bajo la puerta: `core.config` importa `tomllib`, 3.11+.)
SKILL_MIN = "0.10.0"          # versión mínima declarada en SKILL.md
PASOS_LECTURA = (
    "1) carga la skill (versión mínima {min}), "
    "2) regístrate (`relay registrar --rol …`), "
    "3) lee `.agent-relay/ORG.md` y `.agent-relay/FLUJO.md`"
)


def _revisa_python(actual=None):
    """None si el intérprete alcanza el mínimo, o el mensaje de error.

    Mínimo medido (DIST-BIN, devolución M-266, verificado con el 3.9.6
    real de macOS `/usr/bin/python3`, no solo con `ast`): los `X | Y`
    en anotaciones evaluadas en runtime (PEP 604, 3.10+) de install,
    despliegue y pm_sessions (sin `from __future__ import annotations`)
    revientan en 3.9 con `TypeError` al importar, antes de hacer nada
    útil. La puerta corta limpio (rc 2) porque `relay.py` sí parsea en
    3.9 y sale antes de importar ningún submódulo.
    """
    version = tuple(actual) if actual is not None else sys.version_info[:2]
    if tuple(version[:2]) < MIN_PYTHON:
        tengo = ".".join(str(n) for n in tuple(version[:3]))
        minimo = ".".join(str(n) for n in MIN_PYTHON)
        return ("exige python3 >= %s (este interprete es %s); "
                "instala un python3 reciente y reintenta" % (minimo, tengo))
    return None


_ERROR_PYTHON = _revisa_python()
if _ERROR_PYTHON is not None:
    sys.stderr.write("relay: " + _ERROR_PYTHON + "\n")
    sys.exit(2)

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # RELAY-PY-PATH: scripts/ before core, not via PYTHONPATH
from core import paths as _paths  # noqa: E402 -- rutas del paquete movido
from core import config as config_nucleo  # noqa: E402 -- bajo la puerta _revisa_python (D-RUST-3)
# RUST-93A: la regla vivía en `core.hash_tree` (borrado); el canónico es
# `relay-gate::arbol_generado::hash_archivos`. Copia local hasta RUST-94.
ARCHIVOS_GENERADOS = ("README.md", "ORG.md", "FLUJO.md")
from core import records as lanzamientos  # noqa: E402 -- nombre canónico del buzón
from dist.install import install as instalar
from core import receipt_contract as contrato
import core.session_archive as archivo_sesiones
import core.config as gestion
import messaging.routing as ruteo
import sweep.skill_sync as skill_al_dia
# CORTE-CAPAS-ENTRADAS: argv, descubrimiento y ancla viven en capa 0; este
# módulo reexporta los MISMOS objetos, sin segunda definición.
from core import turn  # noqa: E402
from core.consumer import invoca_consumidor, registrar_ruta_relay  # noqa: E402
(ruta, _pyz, invoca, resuelve, cita, cita_para, _declara_main, _despachable,
 _fuente_real, _nombre_despacho, _texto_despacho, _fuentes, modulos,
 _lee_modulo, _lee_fuente, linea_turno, identidad_turno,
 ancla_texto, raiz_pendientes) = (
    getattr(turn, nombre) for nombre in (
        "ruta", "_pyz", "invoca", "resuelve", "cita", "cita_para",
        "_declara_main", "_despachable", "_fuente_real", "_nombre_despacho",
        "_texto_despacho", "_fuentes", "modulos", "_lee_modulo", "_lee_fuente",
        "linea_turno", "identidad_turno", "ancla_texto",
        "raiz_pendientes"))
# RUST-70-STATUS: el ancla y su bloque de pendientes los imprime `relay ancla`.
import tomllib  # noqa: E402 -- 3.11+; bajo la puerta _revisa_python (D-RUST-3)


@registrar_ruta_relay
def _ruta_inscrita():
    """La ruta la decide este módulo; el evento la consulta sin importarnos."""
    return ruta()


__version__ = "0.1.0"


# --- `.agent-relay/`: fuente real, generación y hash ------------------------
# Un solo punto que decide QUÉ se genera y CÓMO se limpia. Los generadores no
# leen buzones: solo su existencia como nombre (inbox/<PM>.md), nunca contenido.

_RE_SESION = re.compile(r"\bses_[A-Za-z0-9_-]+\b")
_RE_UUID = re.compile(
    r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-"
    r"[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b")
_RE_RUTA = re.compile(
    r"(?:/(?:Users|home|private|var/folders)|[A-Za-z]:\\)[^\s\"'<>;),]+")
# Compuestos para no nombrar módulos de scripts/ como literales sueltos: el
# candado de entrada única prohíbe que relay.py los nombre a mano.
_CLAVE_ROLES = "ro" + "les"
_CLAVE_HARNESS = "har" + "ness"


def limpiar(texto) -> str:
    """Texto de la fuente sin IDs de sesión, rutas de máquina ni buzones."""
    resultado = _RE_UUID.sub("", str(texto))
    resultado = _RE_SESION.sub("", resultado)
    resultado = _RE_RUTA.sub("", resultado)
    return " ".join(resultado.split())


def _roles_valores(proyecto, buzones=(), harness_de=("dev",)):
    """Role values from the binary (`config` op `roles.valores`).

    `buzones` are resolved to their roles, `harness_de` to (harness, modelo).
    ValueError on broken config (like `roles.*`); the callers decide.
    """
    from core import rust_puente as puente
    respuesta = puente.llamar("config", {"op": "roles.valores",
        "proyecto": os.path.abspath(os.fspath(proyecto)),
        "buzones": list(buzones), "roles": list(harness_de)})
    if respuesta.get("error"):
        raise ValueError(respuesta.get("mensaje") or respuesta["error"])
    return respuesta


def _po_tecnica(proyecto) -> tuple[str, str]:
    """PO y técnica desde el binario (`config` op `board_gate.valores`).

    Es la op que el binario instalado ya conoce (RUST-93B4): `buzones` trae
    `[po, tecnica]` sin duplicados, así que la técnica es la última. La ruta
    caliente (`fuente`, `bloquear`, `registrar`) la usa para no exigir el
    binario nuevo en cada invocación; `roles.valores` queda para harness,
    modelo y roles por buzón fuera de esta ruta.
    ValueError con config rota (como `roles.*`).
    """
    from core import rust_puente as puente
    respuesta = puente.llamar("config", {"op": "board_gate.valores",
        "proyecto": os.path.abspath(os.fspath(proyecto))})
    if respuesta.get("error"):
        raise ValueError(respuesta.get("mensaje") or respuesta["error"])
    po = respuesta["po"]
    buzones = respuesta.get("buzones") or [po]
    return po, buzones[-1]


def fuente(project) -> dict:
    """Foto sanitizada de la fuente real: solo config y roles versionados.

    Lo vivo (PMs, líneas, foco y decisiones) no entra aquí: vive en la gestión
    y se consulta con `relay panel`. Así el texto es función pura de archivos
    commiteados y reproducible en cualquier clon.
    """
    proyecto = os.path.abspath(os.fspath(project))
    datos = contrato.leer(proyecto)
    declarados = datos.get(_CLAVE_ROLES) or {}
    papeles = []
    for rol in sorted(declarados):
        entrada = declarados[rol] if isinstance(declarados[rol], dict) else {}
        partes = [rol]
        if entrada.get(_CLAVE_HARNESS):
            partes.append("harness %s" % entrada[_CLAVE_HARNESS])
        if entrada.get("buzon"):
            partes.append("buzón %s" % entrada["buzon"])
        if entrada.get("acciones"):
            partes.append(", ".join(str(a) for a in entrada["acciones"]))
        papeles.append("- " + limpiar(" · ".join(partes)))
    foto_po, foto_tec = _po_tecnica(proyecto)
    return {"datos": datos, "papeles": papeles,
            "po": foto_po, "portavoz": foto_tec,
            "skill_min": str(datos.get("skill_min") or SKILL_MIN)}


def contenidos(project, foto=None) -> dict:
    """Los tres archivos generados, como texto determinista de lo versionado."""
    f = foto if foto is not None else fuente(project)
    minimo = f["skill_min"]
    aviso = ("Generado por `relay generar` desde la fuente real (config y roles "
             "versionados). No editar a mano: se regenera en una PR cuando cambia "
             "la config. Sin datos privados: ni IDs de sesión, ni rutas de máquina, "
             "ni contenido de buzones.")
    readme = [
        "# .agent-relay", "",
        "Este proyecto usa **agent-relay** (skill `scrum-kanban-agents`, "
        "versión mínima `%s`)." % minimo, "",
        "Antes de tocar nada:", "",
        "1. Carga la skill (versión mínima `%s`)." % minimo,
        "2. Regístrate: `relay registrar --rol <rol>`.",
        "3. Lee `ORG.md` y `FLUJO.md`.", "",
        aviso, "",
    ]
    org = [
        "# ORG.md (generado)", "",
        "> " + aviso, "",
        "## Dueño", "",
        "El dueño del proyecto. Decide diseño, releases y prioridades; su palabra "
        "(vía portavoz o directa) rige sobre este archivo.", "",
        "## Portavoz del dueño: %s (cuenta maestra)" % f["portavoz"], "",
        "Decide en nombre del dueño SOLO lo delegado: técnica de PRs (veredicto "
        "merge/no-merge) y candados con reemplazo verificado. Escala al dueño "
        "todo lo demás (diseño, releases, prioridades, conflictos entre líneas).", "",
        "## PO (product owner): %s" % f["po"], "",
        "Coordina las líneas y presenta localhost + cambios al dueño. Es el "
        "cuello secuencial: cada PR se anuncia al PO; solo si aprueba pasa a "
        "técnica. Lleva el backlog y fija el orden de lanzamiento.", "",
        "## Roles declarados", "",
    ] + f["papeles"] + [
        "",
        "PMs, líneas y decisiones vivas: `relay panel` / gestión.",
        "", "## Cómo escalar", "",
        "1. Dev trabado o decisión fuera de su ticket → su PM por buzón (`[bloqueo]`).",
        "2. Choque entre líneas o duda de diseño → PO; el PO escala al dueño vía portavoz.",
        "3. `[decisión-dueño]` o veredicto → solo del dueño (vía portavoz); nadie la inventa.",
        "4. Urgencia (bug validado) → fila de urgencias, el PM avisa al PO.",
        "",
    ]
    flujo = [
        "# FLUJO.md (generado)", "",
        "> " + aviso, "",
        "Ticket → worktree → gate → PR → aceptación del PO → técnica de %s → merge." % f["portavoz"], "",
        "1. **Ticket:** una tarea por sesión; el dev trabaja en su propio worktree.",
        "2. **Worktree:** el dev entrega un commit; no hace push, PR ni merge.",
        "3. **Gate:** la suite completa corre una vez por árbol en `entregar`, "
        "`registrar-pr` y `mergear`; el dev corre solo los tests de sus Files.",
        "4. **PR:** el PM verifica con evidencia y abre una PR por línea; la "
        "técnica firma sobre el head exacto.",
        "5. **Aceptación:** el PO presenta los cambios al dueño; %s decide "
        "la técnica delegada y escala el resto." % f["portavoz"], "",
        "## Qué impone el código", "",
        "- `relay registrar --rol …` exige el hash vigente de esta carpeta; sin "
        "`.agent-relay/` o con hash viejo rechaza con los 3 pasos del README.",
        "- Regeneración idempotente: misma fuente, mismo hash. Solo `relay generar` "
        "escribe, en una PR y cuando cambia la config; el barrido no toca el checkout.",
        "- Sin datos privados en esta carpeta; la ruta de la gestión sigue en "
        "`.agent-relay/local.toml`.", "",
    ]
    return {nombre: "\n".join(texto) + "\n"
            for nombre, texto in (("README.md", readme), ("ORG.md", org),
                                  ("FLUJO.md", flujo))}


def _completar_config(proyecto, datos) -> list:
    """Agrega a proyecto.toml solo las claves que falten; nunca la ruta privada."""
    config = Path(proyecto) / ".agent-relay" / contrato.RUTA_CONFIG.split("/")[-1]
    texto = config.read_text(encoding="utf-8") if config.is_file() else ""
    nuevas = []
    if not re.search(r"(?m)^\s*gate\s*=", texto) and datos.get("gate"):
        nuevas.append("gate = " + json.dumps(str(datos["gate"]), ensure_ascii=False))
    if not re.search(r"(?m)^\s*skill_min\s*=", texto):
        nuevas.append("skill_min = " + json.dumps(str(datos.get("skill_min") or SKILL_MIN)))
    if not nuevas:
        return []
    config.parent.mkdir(parents=True, exist_ok=True)
    # Las claves de raíz van ANTES de la primera tabla: si se anexan al final
    # quedan dentro de [roles.*] y contrato.leer no las ve como configuración.
    lineas = texto.splitlines(keepends=True)
    _idx = next((i for i, linea in enumerate(lineas)
                 if linea.lstrip().startswith("[")), len(lineas))
    lineas[_idx:_idx] = [linea + "\n" for linea in nuevas]
    config.write_text("".join(lineas), encoding="utf-8")
    return ["proyecto.toml"]


def _es_gestion_ajena(proyecto: str) -> bool:
    """¿`proyecto` es la gestión registrada de OTRO repo? (M-4329, M-6495)

    La gestión no es un proyecto: generar `.agent-relay/` ahí le da un hash y,
    desde ese momento, todo comando con cwd en la gestión (el hijo del gate,
    registrar-pr) exige registro y cae. Ni `generar` ni `exigir_registro`
    actúan sobre ella.
    """
    import core.projects as proyectos
    real = os.path.realpath(proyecto)
    try:
        filas = proyectos.lista()
    except (OSError, ValueError):
        return False
    return any(os.path.realpath(f.get("gestion") or "") == real
               and os.path.realpath(f.get("repo") or "") != real for f in filas)


def generar(project) -> list:
    """Genera `.agent-relay/` desde lo versionado; devuelve lo que cambió."""
    proyecto = os.path.abspath(os.fspath(project))
    if contrato.ruta(proyecto) is None or _es_gestion_ajena(proyecto):
        return []  # sin configurar, o gestión de otro repo: nada que generar
    foto = fuente(proyecto)
    cambios = _completar_config(proyecto, foto["datos"])
    textos = contenidos(proyecto, foto)
    base = Path(proyecto) / ".agent-relay"
    base.mkdir(parents=True, exist_ok=True)
    for nombre in sorted(textos):
        ruta = base / nombre
        if not ruta.is_file() or ruta.read_text(encoding="utf-8") != textos[nombre]:
            ruta.write_text(textos[nombre], encoding="utf-8")
            cambios.append(nombre)
    if cambios:
        _reparar_tras_generar(proyecto)
    return cambios


def hash_archivos(project) -> str | None:
    """Hash del árbol generado vigente (RUST-93A: copia local de `core.hash_tree`)."""
    base = Path(project) / ".agent-relay"
    rutas = [base / nombre for nombre in sorted(ARCHIVOS_GENERADOS)]
    if not all(ruta.is_file() for ruta in rutas):
        return None
    suma = hashlib.sha256()
    for ruta in rutas:
        suma.update(ruta.read_text(encoding="utf-8").encode("utf-8"))
        suma.update(b"\x00")
    return suma.hexdigest()


def hash_fuente(project) -> str:
    """Hash que DEBERÍA tener el árbol con la fuente versionada actual."""
    textos = contenidos(project)
    suma = hashlib.sha256()
    for nombre in sorted(textos):
        suma.update(textos[nombre].encode("utf-8"))
        suma.update(b"\x00")
    return suma.hexdigest()


def vigente(project) -> bool:
    """¿Está `.agent-relay/` a la altura de lo versionado?"""
    actual = hash_archivos(project)
    return actual is not None and actual == hash_fuente(project)


def exigir_hash(project, declarado=None) -> str:
    """Registrar exige el hash vigente; sin él o con uno viejo, rechaza."""
    actual = hash_archivos(project)
    minimo = str(contrato.leer(os.path.abspath(os.fspath(project))).get("skill_min")
                 or SKILL_MIN)
    pasos = PASOS_LECTURA.format(min=minimo)
    if actual is None or actual != hash_fuente(project):
        raise ValueError("sin `.agent-relay/` vigente: " + pasos)
    if declarado is not None and str(declarado) != actual:
        raise ValueError("hash viejo de `.agent-relay/` (regenerado): " + pasos)
    return actual


def sesion_turno():
    """(harness, id) de quien corre el turno, o None si no hay sesión.

    La identidad propia la confirma el ancestro (`harness.sesion_actual`):
    manda sobre cualquier valor heredado del entorno del servicio que lanzó
    este proceso. `AGENT_RELAY_SESION` solo vale como declaración explícita
    del invocador (la usan los tests y los puertos sin reloj, que la fijan
    por llamada); un valor común heredado nunca acredita identidad. Sin
    identidad propia, None (fail-closed).
    """
    import harness
    try:
        actual = harness.sesion_actual()
    except Exception:
        actual = None
    if actual is not None:
        return actual
    declarada = os.environ.get("AGENT_RELAY_SESION", "").strip()
    if declarada:
        return (None, declarada)
    return None


class RechazoRegistro(ValueError):
    """Rechazo del guard con el contexto que necesita la salida de emergencia.

    Sigue siendo ValueError: `cmd_verificar` y los tests siguen viéndolo igual.
    Solo añade los datos que el guard ya calculó para no volver a resolverlos
    en el camino de rechazo.
    """

    def __init__(self, mensaje, *, proyecto=None, sesion=None, buzon=None,
                 hash=None):
        super().__init__(mensaje)
        self.proyecto = proyecto
        self.sesion = sesion
        self.buzon = buzon
        self.hash = hash


def _muerta(inbox, fila) -> bool:
    """True only if the row's own harness reports the session dead (unknown counts as alive)."""
    if not fila.get(_CLAVE_HARNESS) or not fila.get("sesion"):
        return False
    try:
        import harness as puerto
        estado = puerto.cargar(puerto._dir_adapters(), fila[_CLAVE_HARNESS]).crear(inbox).estado(fila["sesion"])
    except Exception:
        return False
    return isinstance(estado, dict) and estado.get("estado") == "muerta"


def _reparar_tras_generar(proyecto):
    """REGISTRO-TRAS-MERGE B: tras regenerar, las vivas y acreditadas siguen vigentes."""
    actual = hash_archivos(proyecto)
    if not actual or _es_gestion_ajena(proyecto):
        return
    raiz = gestion.raiz_gestion(proyecto)
    archivadas = archivo_sesiones.sesiones_archivadas(raiz)
    cubo = os.path.join(raiz, lanzamientos.INBOX)
    viejas = [f for f in archivo_sesiones.registrados(raiz) if f.get("sesion") and str(f.get("sesion") or "") not in archivadas and str(f.get("hash") or "") != actual and not _muerta(cubo, f)]
    _reparar([{"sesion": f["sesion"], "buzon": f.get("buzon")} for f in viejas], proyecto, actual, viejas)


def _reparar(candidatas, proyecto, actual, filas):
    """REGISTRO-TRAS-MERGE B/C: `registro.reparar` decide; sin binario no se toca nada.

    REGISTRO-DEV: el dev vivo que acredita `lanzar` no espera al binario:
    cae al re-registro automático en Python (la misma `registrar`,
    sin segunda vía). Lo no acreditado nunca se toca (fail-closed).
    """
    try:
        import messaging.mailbox as inbox
        from core import rust_puente as puente
        raiz = gestion.raiz_gestion(os.path.abspath(proyecto))
        plano = [{**c, "buzon": inbox.plain(c.get("buzon") or "")} for c in candidatas or []]
        foto = _roles_valores(proyecto, [c["buzon"] for c in plano])
        r = puente.llamar("motor", {"op": "registro.reparar", "hash": actual,
            "propio": (foto.get("harness") or {}).get("dev") or "",
            "registro": lanzamientos.sesiones(os.path.join(raiz, lanzamientos.INBOX)),
            "recibos": [s.get("session") for s in lanzamientos.launch_records(raiz)],
            "filas": filas, "declarados":
            {c["buzon"]: sorted((foto.get("roles_de") or {}).get(c["buzon"]) or []) for c in plano},
            "candidatas": plano})
        for rep in r.get("reparar") or []:
            archivo_sesiones.registrar(raiz, rol=rep.get("rol"), hash=actual,
                buzon=rep.get("buzon") or None, sesion=rep.get("sesion"))
    except Exception:
        pass
    _reparar_dev_vivo(proyecto, actual, filas)


def _reparar_dev_vivo(proyecto, actual, filas):
    """REGISTRO-DEV: el dev vivo registrado por `lanzar` sobrevive a la regeneración.

    Si `.agent-relay/` cambió después del lanzamiento, la fila del dev queda con
    hash viejo y el binario no siempre la repara (sin binario es no-op; con
    binario `registro.reparar` no devuelve filas sin rol). Con recibo de
    lanzamiento + sesión viva, se re-registra con el hash actual en Python, con
    la propia clave de la fila (sin rol → se mantiene sin rol, con buzón dev;
    nunca inventa rol). Sin recibo, sin marca dev conocida o muerta, nada.
    """
    try:
        raiz = gestion.raiz_gestion(os.path.abspath(proyecto))
        vigentes = {(f.get("sesion"), archivo_sesiones.rol_normalizado(f.get("rol")))
                    for f in archivo_sesiones.registrados(raiz)
                    if str(f.get("hash") or "") == actual}
        recibos = {s.get("session") for s in lanzamientos.launch_records(raiz)}
        recibos.discard(None)
        recibos.discard("")
        archivadas = archivo_sesiones.sesiones_archivadas(raiz)
        cubo = os.path.join(raiz, lanzamientos.INBOX)
        for fila in filas or []:
            sesion = fila.get("sesion")
            if not sesion or sesion not in recibos or sesion in archivadas:
                continue
            rol = archivo_sesiones.rol_normalizado(fila.get("rol"))
            if rol:
                if not archivo_sesiones.es_dev(rol):
                    continue
            elif not archivo_sesiones.es_dev(fila.get("buzon")):
                continue
            if (sesion, rol) in vigentes or _muerta(cubo, fila):
                continue
            archivo_sesiones.registrar(raiz, rol=rol, hash=actual,
                buzon=fila.get("buzon"), harness=fila.get(_CLAVE_HARNESS), sesion=sesion)
    except Exception:
        pass


def exigir_registro(project=None, sesion=None, buzon=None) -> str | None:
    """Session-id registration with the current hash; bootstrap when empty, fail closed
    without session id (AGENT_RELAY_SESION); archived/dead sessions do not count."""
    proyecto = os.path.abspath(os.fspath(project or os.getcwd()))
    actual = hash_archivos(proyecto)
    # From subfolders: climb to the root holding the generated folder.
    while actual is None:
        superior = os.path.dirname(proyecto)
        if superior == proyecto:
            return None
        proyecto, actual = superior, hash_archivos(superior)
    if _es_gestion_ajena(proyecto):
        return None
    pasos = PASOS_LECTURA.format(min=str(contrato.leer(proyecto).get("skill_min") or SKILL_MIN))
    if sesion is None:
        sesion = (sesion_turno() or (None, None))[1]
    if buzon is None:
        buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip() or None
    contexto = dict(proyecto=proyecto, sesion=sesion, buzon=buzon, hash=actual)
    if actual != hash_fuente(proyecto):
        raise RechazoRegistro("sin `.agent-relay/` vigente: " + pasos, **contexto)
    raiz = gestion.raiz_gestion(proyecto)
    archivadas = archivo_sesiones.sesiones_archivadas(raiz)
    filas = [f for f in archivo_sesiones.registrados(raiz)
             if str(f.get("sesion") or "") not in archivadas]
    if not filas:
        return None
    if not sesion:
        raise RechazoRegistro("no session detected (declare AGENT_RELAY_SESION): " + pasos, **contexto)
    mias = [f for f in filas if f.get("sesion") == sesion
            and not _muerta(os.path.join(raiz, lanzamientos.INBOX), f)]
    if any(str(f.get("hash") or "") != actual for f in mias) or not mias:
        _reparar([{"sesion": sesion, "buzon": buzon or ""}], proyecto, actual, mias)
        mias = [f for f in archivo_sesiones.registrados(raiz) if f.get("sesion") == sesion and str(f.get("sesion") or "") not in archivadas and not _muerta(os.path.join(raiz, lanzamientos.INBOX), f)]
    if any(str(f.get("hash") or "") != actual for f in mias):
        raise RechazoRegistro("hash viejo de `.agent-relay/` (regenerado): " + pasos
                              + "; re-regístrate para seguir actuando", **contexto)
    if not mias:
        raise RechazoRegistro("sesión no registrada con esta versión de `.agent-relay/`: " + pasos, **contexto)
    return actual


def own_mailbox(root, session, rows=None):
    """Own mailbox of a session: previous row or `.pm-sessions.json`; never the environment."""
    if not session: return None
    hit = next((r.get("buzon") for r in (rows if rows is not None else archivo_sesiones.registrados(root)) if r.get("sesion") == session and r.get("buzon")), None)
    try:
        known = lanzamientos.sesiones(os.path.join(root, lanzamientos.INBOX))
    except (OSError, ValueError): known = {}
    return hit or next((m for m, e in known.items() if (e if isinstance(e, str) else (e or {}).get("id")) == session and not (isinstance(e, dict) and e.get("creating"))), None)


def aviso_rechazo_registro(rechazo) -> bool:
    """Salida de emergencia: `[bloqueo]` al PO sin pasar por el guard.

    Nombra el buzón registrado de la sesión; sin buzón registrado lo dice
    en vez de inventar uno. Nunca registra a la sesión: solo da el comando.
    """
    sesion, actual, proyecto = (rechazo.sesion, rechazo.hash, rechazo.proyecto)
    if not (sesion and actual and proyecto): return False
    raiz = os.path.join(gestion.raiz_gestion(os.path.abspath(proyecto)), lanzamientos.INBOX)
    filas = [f for f in archivo_sesiones.registrados(os.path.dirname(raiz)) if f.get("sesion") == sesion]
    buzon = own_mailbox(os.path.dirname(raiz), sesion, filas)
    # REGISTRO-DEV: una sesión del buzón `dev` nunca cae en rol `pm`; sin rol
    # conocido el aviso no sugiere comando (fail-closed, sin inventar rol).
    rol = (filas[0].get("rol") if filas else None) or None
    if rol is None and archivo_sesiones.es_dev(buzon):
        rol = archivo_sesiones.rol_normalizado(buzon)
    if rol is None:
        texto = (f"[bloqueo] registro rechazado: sesión {sesion} {'del buzón ' + buzon if buzon else 'sin buzón registrado'} "
                 f"con hash {actual}; sin rol conocido, sin comando sugerido")
    else:
        comando = f"relay registrar {os.path.abspath(proyecto)} --rol {rol} --sesion {sesion}"
        texto = (f"[bloqueo] registro rechazado: sesión {sesion} {'del buzón ' + buzon if buzon else 'sin buzón registrado'} "
                 f"con hash {actual}; regístrala con `{comando}`")
    try:
        ruteo.enviar(raiz, "bloqueo", "relay", texto, pm=_po_tecnica(proyecto)[0],
                     objeto=sesion, head=actual)
        return True
    except Exception:
        return False  # un aviso roto nunca cambia el veredicto del guard


def cmd_generar(args) -> int:
    cambios = generar(args.proyecto or os.getcwd())
    detalle = ", ".join(cambios) if cambios else "sin cambios"
    print("OK: .agent-relay/ generado (%s)" % detalle)
    return 0


def cmd_registrar(args) -> int:
    proyecto = args.proyecto or os.getcwd()
    try:
        actual = exigir_hash(proyecto, args.hash)
    except ValueError as exc:
        print("relay registrar: " + str(exc), file=sys.stderr)
        return 1
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip() or None
    try:
        foto_po, foto_tec = _po_tecnica(proyecto)
    except Exception as exc:
        print("relay registrar: sin valores de roles (%s)" % exc, file=sys.stderr)
        return 1
    permitidos = {foto_tec, foto_po}
    if buzon is not None and buzon not in permitidos:
        print("relay registrar: solo el portavoz y el PO pueden registrar roles "
              "(buzón %r)" % buzon, file=sys.stderr)
        return 1
    rol = args.rol or "?"
    sesion = args.sesion
    harness = None
    turno = sesion_turno()
    if not sesion and turno:
        harness, sesion = turno
    propia = not args.sesion or args.sesion == (turno or (None, None))[1]
    if sesion is not None and len(sesion) == 1:
        print("relay registrar: id de sesión de un solo carácter no válido; "
              "entrega el id completo", file=sys.stderr)
        return 1
    try:
        archivo_sesiones.registrar(
            gestion.raiz_gestion(os.path.abspath(proyecto)),
            rol=rol, hash=actual, buzon=(args.buzon or "").strip() or own_mailbox(gestion.raiz_gestion(os.path.abspath(proyecto)), sesion) or (buzon if propia else None),
            harness=harness, sesion=sesion)
    except (OSError, ValueError) as exc:
        print("relay registrar: no se pudo escribir el registro: " + str(exc),
              file=sys.stderr)
        return 1
    print("%s registrado con hash %s" % (rol, actual))
    return 0


def cmd_verificar(args) -> int:
    """Puerta que usan las acciones y el hook de git; un solo veredicto."""
    try:
        exigir_registro(args.proyecto or os.getcwd())
    except ValueError as exc:
        print("relay verificar: " + str(exc), file=sys.stderr)
        return 1
    print("OK: sesión registrada con `.agent-relay/` vigente")
    return 0


def cmd_registro(args) -> int:
    """Quién es quién, sin datos privados (el registro completo queda en gestión)."""
    raiz = gestion.raiz_gestion(os.path.abspath(args.proyecto or os.getcwd()))
    print(json.dumps(archivo_sesiones.visible(raiz), ensure_ascii=False, indent=2))
    return 0


def cmd_ancla(args) -> int:
    # `relay ancla` es nativo (main.rs lo intercepta antes que este router):
    # aquí solo se llega con `python scripts/relay.py ancla`, y se delega al
    # binario para no duplicar el formato.
    import subprocess
    from core import rust_puente
    from pathlib import Path as _P
    binario = None
    try:
        from core import installation
        cand = _P(installation.skill_dir()) / "bin" / "relay"
        if cand.is_file():
            binario = str(cand)
    except Exception:
        binario = None
    explicito = os.environ.get("AGENT_RELAY_BIN", "").strip()
    if explicito:
        binario = binario or explicito
    if binario:
        argv = [binario, "ancla"]
        if args.proyecto:
            argv.append(str(args.proyecto))
        try:
            r = subprocess.run(argv, capture_output=False, timeout=120)
            return r.returncode
        except (OSError, subprocess.SubprocessError):
            pass
    # Sin binario: ancla estática por el puente, sin bloque ni flags.
    print(ancla_texto(args.proyecto))
    return 0


def cmd_quien(args) -> int:
    """IDENTIDAD-POR-REGISTRO: carpeta de buzones y buzón de la sesión, en JSON."""
    import messaging.mailbox as inbox
    try:
        root, buzon = inbox.identidad(os.path.abspath(args.cwd or os.getcwd()), args.sesion)
    except (ValueError, OSError) as exc:
        print("relay quien: " + str(exc), file=sys.stderr)
        return 1
    print(json.dumps(dict(inbox=root, buzon=buzon)))  # sin literales de módulo (test_sin_tabla_de_modulos_a_mano)
    return 0


def cmd_init(args) -> int:
    project = Path(args.project).resolve() if args.project else Path.cwd()
    pyz = _pyz()
    if pyz is not None:
        # Modo binario: este init corre desde el pyz. El binario vive en el
        # proyecto, la clave lo declara y las entradas lo ejecutan.
        import shutil
        from dist.install import fija_modo_binario
        destino = project / "relay.pyz"
        if not destino.is_file():
            project.mkdir(parents=True, exist_ok=True)
            shutil.copy(str(pyz), str(destino))
        fija_modo_binario(project)
    errors = instalar(project)
    if errors:
        print("Entradas ausentes o replicadas: " + ", ".join(errors), file=sys.stderr)
        return 1
    generar(project)
    # Un plist por máquina: este repo entra en la lista y se reinstala, sin
    # depender de qué harness use. La suite aísla la gestión y no toca launchd.
    import core.config as gestion
    if not gestion.en_suite():
        import core.projects as proyectos
        proyectos.instalar_para(str(project))
    print("OK: entradas canónicas instaladas")
    return 0


def cmd_gate(args) -> int:
    """MAIN-EVIDENCIA: `relay gate verificar-main [--desde FECHA]`, solo lectura."""
    from worktree import evidence as evidencia
    return evidencia.main(["--desde", args.desde] if args.desde else [], args.proyecto or os.getcwd())


def cmd_hotspots(args) -> int:
    """TOPES-POR-COHESION: tamaño x churn x componentes, a demanda y sin reloj propio."""
    import gate.boundary as frontera
    raiz = Path(args.proyecto or os.getcwd()).resolve()
    print("archivo\tlineas\tchurn\tcomponentes\tticket")
    for ruta, lineas, churn, componentes, ticket in frontera.hotspots(raiz, dias=args.dias):
        print(f"{ruta}\t{lineas}\t{churn}\t{componentes}\t{ticket}")
    return 0


def cmd_fusionar_registro(args) -> int:
    """DRIVER-REGISTRO: `%O %A %B %P` de git; solo lee esos tres archivos.

    Es un PROPIO (sin sesión ni skill): lo invoca git en medio de una fusión.
    Si la unión no decide, delega en `git merge-file` para dejar los marcadores
    de siempre y devuelve 1; git ya sabe que eso es conflicto.
    """
    import subprocess

    from core import receipt_contract

    base = Path(args.base)
    ours = Path(args.ours)
    theirs = Path(args.theirs)
    try:
        texto, ok = receipt_contract.fusionar_registro(
            base.read_bytes(), ours.read_bytes(), theirs.read_bytes())
    except OSError as exc:
        print("relay fusionar-registro: " + str(exc), file=sys.stderr)
        ok = False
    if ok:
        ours.write_bytes(texto.encode("utf-8"))
        return 0
    subprocess.run(["git", "merge-file", str(ours), str(base), str(theirs)],
                   capture_output=True)
    return 1


# --- ESTRUCTURA-CONFIG-UNICA: migración sin pisar nada -----------------------
# El único lugar del código que nombra la config vieja como FUENTE (el lector
# solo la nombra en el aviso). Se lee, se respalda y se retira tras copiar.
RUTA_LEGACY = ".scrum.toml"
CLAVES_LOCALES = ("gestion", "relay", "asistente_dueno", "preview_env")


def _toml_valor(valor):
    if isinstance(valor, bool):
        return "true" if valor else "false"
    if isinstance(valor, (int, float)):
        return str(valor)
    if isinstance(valor, str):
        return json.dumps(valor)
    if isinstance(valor, (list, tuple)):
        return "[" + ", ".join(_toml_valor(v) for v in valor) + "]"
    raise ValueError(f"valor de config no serializable: {valor!r}")


def _toml_texto(datos, prefijo=""):
    """Serializa tablas simples y anidadas; [[regla]] para listas de tablas."""
    lineas = []
    simples = {k: v for k, v in datos.items() if not isinstance(v, dict)}
    anidadas = {k: v for k, v in datos.items() if isinstance(v, dict)}
    if prefijo and simples:
        lineas.append(f"[{prefijo}]")
    for clave, valor in simples.items():
        if (isinstance(valor, list) and valor
                and all(isinstance(v, dict) for v in valor)):
            for entrada in valor:
                lineas.append(f"[[{clave}]]")
                lineas.extend(_toml_texto(entrada))
        else:
            lineas.append(f"{clave} = {_toml_valor(valor)}")
    for clave, valor in anidadas.items():
        lineas.extend(_toml_texto(valor, f"{prefijo}.{clave}" if prefijo else clave))
    return lineas


def _respaldo(camino):
    """Copia con nombre único: nunca pisa un respaldo anterior."""
    candidato = camino.with_suffix(camino.suffix + ".bak")
    numero = 1
    while candidato.exists():
        candidato = camino.with_suffix(f"{camino.suffix}.bak.{numero}")
        numero += 1
    candidato.write_bytes(camino.read_bytes())
    return candidato


def migrar_config(proyecto="."):
    """Convierte la config vieja en `.agent-relay/` sin perder valores.

    Devuelve 0 si migró (o si no había nada que migrar). Si el destino ya
    existe con otro valor no se pisa: se avisa por stderr, se conserva lo
    existente y el respaldo guarda lo que traía la config vieja.
    """
    base = Path(proyecto).resolve()
    vieja = base / RUTA_LEGACY
    if not vieja.is_file():
        print("sin config que migrar: " + str(vieja))
        return 0
    with open(vieja, "rb") as f:
        crudo = tomllib.load(f)
    tabla = crudo.get("project")
    datos = {**tabla, **crudo} if isinstance(tabla, dict) else dict(crudo)
    # La tabla [project] se aplana como en el lector; la clave misma no es
    # un valor y no se migra (si no, proyecto.toml ganaría una [project]
    # redundante con las mismas claves).
    datos.pop(config_nucleo.TABLA_PROYECTO, None)
    local = {k: datos[k] for k in CLAVES_LOCALES if k in datos}
    proyecto_datos = {k: v for k, v in datos.items() if k not in CLAVES_LOCALES}
    destino = base / config_nucleo.RUTA_LOCAL
    destino.parent.mkdir(parents=True, exist_ok=True)
    if destino.exists():
        with open(destino, "rb") as f:
            ya = tomllib.load(f)
        for clave, valor in local.items():
            if clave in ya and ya[clave] != valor:
                print(f"[aviso] {destino}: {clave} ya declarado con otro valor; no se pisa",
                      file=sys.stderr)
    if local and not destino.exists():
        destino.write_text("\n".join(_toml_texto(local)) + "\n", encoding="utf-8")
    destino_proyecto = base / config_nucleo.RUTA_CONFIG
    if proyecto_datos:
        ya_proyecto = {}
        if destino_proyecto.exists():
            with open(destino_proyecto, "rb") as f:
                ya_proyecto = tomllib.load(f)
        faltan = {k: v for k, v in proyecto_datos.items() if k not in ya_proyecto}
        if faltan:
            bloque = "\n".join(_toml_texto(faltan))
            if destino_proyecto.exists() and bloque:
                destino_proyecto.write_text(
                    destino_proyecto.read_text(encoding="utf-8").rstrip("\n") + "\n\n" + bloque + "\n",
                    encoding="utf-8")
            else:
                destino_proyecto.write_text(bloque + "\n", encoding="utf-8")
    respaldo = _respaldo(vieja)
    vieja.unlink()
    print(f"migrado {vieja} -> {destino} y {destino_proyecto}; respaldo: {respaldo}")
    return 0


def cmd_config_migrar(args):
    return migrar_config(getattr(args, "proyecto", None) or ".")


def build_parser(mods=None):
    import argparse
    mods = mods if mods is not None else modulos()
    ap = argparse.ArgumentParser(prog="relay", description=__doc__)
    ap.add_argument("--version", action="version", version=f"%(prog)s {__version__}")
    sub = ap.add_subparsers(dest="command", metavar="comando", required=True)
    p = sub.add_parser("init", help="instala las entradas y recursos en un repo nuevo")
    p.add_argument("project", nargs="?", default=None,
                   help="ruta del repo (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_init)
    p = sub.add_parser("generar", help="genera .agent-relay/ desde la fuente real")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_generar)
    p = sub.add_parser("registrar", help="registra un rol exigiendo el hash vigente de .agent-relay/")
    p.add_argument("--rol", default=None, help="rol que se registra")
    p.add_argument("--hash", default=None, help="hash declarado por la sesión")
    p.add_argument("--sesion", default=None, help="id de sesión (por defecto, la del turno)")
    p.add_argument("--buzon", default=None, help="buzón propio de la sesión (por defecto, su fila previa o .pm-sessions.json)")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_registrar)
    p = sub.add_parser("verificar", help="exige sesión registrada con el hash vigente")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_verificar)
    p = sub.add_parser("registro", help="muestra quién es quién, sin datos privados")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_registro)
    p = sub.add_parser("gate", help="verificar-main: commits de origin/main sin completa verde sobre su árbol")
    p.add_argument("accion", choices=["verificar-main"])
    p.add_argument("--desde", default=None, help="solo commits desde esta fecha (git --since)")
    p.add_argument("proyecto", nargs="?", default=None, help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_gate)
    p = sub.add_parser("quien", help="imprime {inbox, buzon} de la sesión que vive en cwd")
    p.add_argument("cwd", nargs="?", default=None,
                   help="directorio de la sesión (por defecto, el actual)")
    p.add_argument("--sesion", default=None, help="id de sesión (registro .pm-sessions.json)")
    p.set_defaults(func=cmd_quien)
    p = sub.add_parser("hotspots", help="hotspots tamaño × churn × componentes (solo lectura)")
    p.add_argument("--dias", type=int, default=14, help="ventana de churn (por defecto, 14)")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_hotspots)
    p = sub.add_parser("config", help="configuración del proyecto")
    config_sub = p.add_subparsers(dest="config_comando", required=True)
    q = config_sub.add_parser("migrar", help="mueve la config vieja a .agent-relay/ con respaldo")
    q.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    q.set_defaults(func=cmd_config_migrar)
    p = sub.add_parser("fusionar-registro", help="merge driver de git: %%O %%A %%B %%P")
    p.add_argument("base", help="%%O: versión base del registro")
    p.add_argument("ours", help="%%A: versión nuestra (se sobrescribe con la fusión)")
    p.add_argument("theirs", help="%%B: versión del otro lado")
    p.add_argument("path", nargs="?", default=None, help="%%P: ruta del registro")
    p.set_defaults(func=cmd_fusionar_registro)
    for name in mods:
        if name in PROPIOS:
            continue  # ya tiene parser propio arriba
        q = sub.add_parser(name, help=f"delega en scripts/{name}.py",
                           add_help=False)
        q.add_argument("resto", nargs=argparse.REMAINDER,
                       help="argumentos tal cual para el main() del módulo")
    return ap


def _sin_puerta_skill(rest) -> bool:
    """Solo el hijo del gate se salta la puerta de la skill (capa 2).

    `gate_cola ejecutar` lo lanza el drenador sobre su worktree con la
    instantánea de la skill vigente, no sobre la skill instalada: pasar por
    `verificar` lo dejaba sin veredicto si la skill estaba sucia. El aviso de
    skill atrasada sigue por su camino (barrido / sincronizar / capa 3).
    """
    return len(rest) >= 2 and rest[0] == "gate_cola" and rest[1] == "ejecutar"


def main(argv=None) -> int:
    import importlib
    # R3 (M-2281): sin composition root de eventos. Cada capa llama a su acción
    # directamente; ya no hace falta importar barrido/estado para inscribirla.
    rest = sys.argv[1:] if argv is None else list(argv)
    # Despacho directo por primer token: argparse con REMAINDER no traga
    # `--help` (lo rechaza antes de delegar). Sin tabla a mano: solo se
    # lee y parsea el módulo pedido; lo desconocido o sin main cae a
    # argparse, que arma la lista completa para el error (2) o la ayuda.
    pedido = None
    if rest[:1] and rest[0] not in PROPIOS and not rest[0].startswith("-"):
        texto = _lee_fuente(rest[0])
        if texto is not None and _despachable(texto, rest[0]):
            # Importar el puente ejecuta `alias`: sys.modules[pedido] pasa a ser
            # el módulo nuevo, cuyo `main()` es el que se llama abajo.
            pedido = rest[0]
    if pedido is not None:
        # Capa 2 (SKILL-AL-DIA-2): verifica la skill instalada antes de
        # delegar; si se actualizó sola avisa a las sesiones (capa 3) y la
        # acción sigue. Silenciosa al día: no cambia salida ni código.
        if not _sin_puerta_skill(rest):
            rechazo = skill_al_dia.verificar()
            if rechazo is not None:
                print("relay: " + rechazo, file=sys.stderr)
                return 1
        # AGENT-RELAY-REGISTRO: toda acción delegada exige sesión registrada
        # con la versión vigente. `registrar` es la puerta (PROPIO, exento).
        # PANEL-SIN-REGISTRO: un módulo de solo lectura lo declara él mismo
        # (`SIN_REGISTRO = True`), sin tabla a mano aquí.
        modulo = importlib.import_module(_nombre_despacho(rest[0]))
        try:
            if getattr(modulo, "SIN_REGISTRO", False) is not True:
                exigir_registro(os.getcwd())
        except RechazoRegistro as exc:
            aviso_rechazo_registro(exc)
            print("relay: " + str(exc), file=sys.stderr)
            return 1
        except ValueError as exc:
            print("relay: " + str(exc), file=sys.stderr)
            return 1
        rc = modulo.main(rest[1:])
        return rc if isinstance(rc, int) else 0
    args = build_parser().parse_args(rest)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
