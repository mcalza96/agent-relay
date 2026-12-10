"""Contrato del gate: capacidades, su estado en la config y qué se pierde.

F0 del plan núcleo-testing; F3 (ROJO-POR-CONTRATO) lo hace lector único de
`rojo`/`tests_glob` y juez de «qué es un test». El bloqueo de D3 llega en
GATE-NUCLEO. Sin importar gate al cargar: el módulo corre directo por ruta.

Los estados siguen el vocabulario de harness.py: `declarada` (la clave está),
`pendiente` (con ticket) y `no-soporta` (con motivo en `[gate_sin]`).
"""
from __future__ import annotations

import fnmatch
import json
import os
import re
import shlex
import subprocess
import sys
import tomllib

from core import config as _config
from core import paths as _paths
from pathlib import Path

# Capacidad -> clave(s) en la config del proyecto. `rojo` necesita el comando y el glob
# de selección; es la única capacidad con dos claves (plan, sección 2.1).
CAPACIDADES = {
    "completa": ("gate",),
    "resultados": ("junit",),
    "afectados": ("gate_entrega",),
    "compartidos": ("compartidos",),
    "rojo": ("rojo", "tests_glob"),
    "estado": ("estado",),
}

# Ticket que entrega cada capacidad. `pendiente` siempre lleva ticket, igual
# que en harness.estado_pendiente().
PENDIENTES = {
    "completa": "GATE-NUCLEO",
    "resultados": "GATE-RESULTADO-UNICO",
    "afectados": "GATE-FAIL-FAST",
    "compartidos": "GATE-FAIL-FAST",
    "rojo": "ROJO-POR-CONTRATO",
    "estado": "GATE-ESTADO-DECLARADO",
}

# Qué deja de verificarse sin la capacidad (columna «Sin ella» del plan).
SIN = {
    "completa": "no hay veredicto ni fases cronometradas: configuración inválida",
    "resultados": "sin conteo, sin fallos con nombre, sin suite vacía, sin tiempos ni NO-REPITE",
    "afectados": "entrega y regate corren la suite completa",
    "compartidos": "nadie fuerza suite completa ni regate en el merge",
    "rojo": "el rojo sin el fix no corre",
    "estado": "cada worktree arranca sin dependencias ni cachés",
}

TABLA_RENUNCIA = "gate_sin"
TABLA_PROYECTO = "project"  # JUNIT-TABLA: tabla, no clave; sus claves valen como si fueran raíz
# ESTRUCTURA-CONFIG-UNICA: el lector único vive en `core.config`; aquí solo se
# reexponen sus nombres. RUTA_RESERVA es la config vieja: solo se lee como
# reserva; nadie la escribe (CONFIG-RETIRO) y el migrador la retira.
RUTA_CONFIG = _config.RUTA_CONFIG
RUTA_LOCAL = _config.RUTA_LOCAL
RUTA_RESERVA = _config.RUTA_LEGACY
NOMBRES = _config.NOMBRES

# PREVIEW-SOLO-UI R3: la config versionada se lee una sola vez por proceso y
# (proyecto, ref). `ui()` se consulta en cada registración de la PR; releer el
# mismo ref agotaba el presupuesto de git del re-registro. Se memoriza también
# el None de «sin config en el ref» (sigue cayendo al árbol); un TOML roto
# propaga antes de llegar al caché.
_CONFIG_DE_REF: dict[tuple[str, str], dict | None] = {}

# GATE-NUCLEO: los nombres del ecosistema viven en el contrato (frontera con
# el adapter), nunca en los archivos del núcleo del gate.
HARNESS = "harness.py"
# M-1530: única fuente de las dos rutas del cuerpo del puerto, relativas a
# `scripts/`. Derivadas de HARNESS para no escribir el nombre dos veces; el
# paquete gana cuando existe, igual que la resolución de imports.
RUTAS_PUERTO = (HARNESS, HARNESS[:-3] + "/__init__.py")


def fuente_puerto(git, project, ref):
    """Cuerpo del puerto en `ref` por la primitiva única (M-1530).

    Prueba el paquete primero: gana cuando existe; la raíz plana queda como
    puente sin semántica. `git` se pasa porque el contrato no importa la capa
    de git.
    """
    for ruta in reversed(RUTAS_PUERTO):
        try:
            return git(project, "show", f"{ref}:scripts/{ruta}")
        except ValueError:
            continue
    raise ValueError(f"sin puerto en {ref}")


HERRAMIENTA = "dev_worktree.py"
ADAPTER = "python_unittest.py"
CLAVE_RUTA = "PYTHONPATH"
INTERPRETE = "python3"
EXT = ".py"
# VEREDICTO-UN-JUEZ: claves que una capacidad acepta sin exigirlas para quedar declarada.
# `precios` es observabilidad, no capacidad de gate: entra aquí para que CLAVES la conozca.
OPCIONALES = {"resultados": ("fallos_conocidos",), "precios": ("precios",),
              "ui": ("ui",)}

CLAVES = frozenset(c for grupo in (CAPACIDADES, OPCIONALES) for claves in grupo.values() for c in claves)

# ROJO-POR-CONTRATO: un solo valor por defecto para «qué es un test». Cubre los
# patrones que antes estaban repetidos en gate.ES_TEST y candados.TEST_PATH.
TESTS_GLOB_DEFAULT = (
    "*/tests/*,tests/*,*/test/*,test/*,*/__tests__/*,__tests__/*,"
    "*/spec/*,spec/*,*/test_*,test_*,*_test.*,*.test.*,*.spec.*,*Test.java,*_spec.rb"
)
# Proyección del mismo default para lectores que aún no pasan proyecto: no es
# una segunda lista, sale de TESTS_GLOB_DEFAULT (candados y gate la comparten).
ES_TEST = re.compile("|".join(fnmatch.translate(g) for g in TESTS_GLOB_DEFAULT.split(",")))


def ruta(proyecto):
    """Archivo de configuración vigente, o None si no hay ninguno."""
    for nombre in NOMBRES:
        candidato = os.path.join(proyecto, nombre)
        if os.path.isfile(candidato):
            return candidato
    return None


def leer(proyecto):
    """El contrato delega en el lector único de `core.config`."""
    return _config.leer(proyecto)


def precios(proyecto):
    """Tarifas por modelo (USD por millón); tabla opcional, vacía si falta."""
    datos = leer(proyecto)
    tabla = datos.get("precios")
    return tabla if isinstance(tabla, dict) else {}


def _config_de_ref(proyecto, git, ref):
    """Config versionada en `ref`, con la precedencia de `leer`; None si git falla.

    PREVIEW-SOLO-UI: el merge rige por lo que dice origin/main, no por el
    árbol de trabajo de un checkout que nadie sincroniza. Lee las tres rutas
    de NOMBRES por la primitiva de git que ya usa el núcleo; un archivo
    ausente en el ref se salta. TOML roto sí se propaga: no se disfraza de
    «sin configuración» para caer al árbol. R3: el resultado se memoriza por
    (proyecto, ref) en el proceso para que el re-registro no repita los
    `git show` de cada `ui()`.
    """
    clave = (str(proyecto), str(ref))
    if clave in _CONFIG_DE_REF:
        return _CONFIG_DE_REF[clave]
    leidos = {}
    for nombre in NOMBRES:
        try:
            texto = git(proyecto, "show", f"{ref}:{nombre}")
        except (ValueError, OSError):
            continue
        actual = tomllib.loads(texto)
        tabla = actual.get(TABLA_PROYECTO)
        leidos[nombre] = {**tabla, **actual} if isinstance(tabla, dict) else actual
    config = leidos.get(RUTA_CONFIG)
    local = leidos.get(RUTA_LOCAL)
    reserva = leidos.get(_config.RUTA_LEGACY)
    # Misma precedencia que `leer`: el legacy rellena, el local sigue y el
    # versionado manda. Sin ningún archivo el resultado es None (no {}), para
    # que `ui()` caiga al árbol como antes.
    base = _config._fusionar(reserva or {}, local or {})
    if config is None:
        resultado = base or None
    elif not base:
        resultado = config
    else:
        resultado = _config._fusionar(base, config)
    _CONFIG_DE_REF[clave] = resultado
    return resultado


def ui(proyecto):
    """Declaración de UI: True, False, lista de globs o None (fail closed).

    MERGE-PREVIEW-DECLARADO y PREVIEW-SOLO-UI: una sola fuente, leída con el
    mismo parser que el resto de la configuración. Manda la config de
    origin/main (misma precedencia que `leer`); si git no puede leerla (no es
    repo, sin ref) se cae al árbol de trabajo como antes. Sin declaración no
    se asume nada; `ui = false` es sin UI y una lista no vacía de globs pide
    revisar el diff de la PR. Cualquier otro valor se rechaza.

    El git es la primitiva de este contrato (`_git_texto`, sobre `_git`):
    sin arista nueva en capas.txt, sin imports por cadena y sin cambiar la
    firma pública de `ui`.
    """
    from . import main as refmain
    # Mismo guard que `_patch_id`: sin `.git` no hay ref que consultar y se
    # lee el árbol como hoy, sin lanzar un git inútil.
    datos = (_config_de_ref(proyecto, _git_texto, refmain.REF)
             if (Path(proyecto) / ".git").exists() else None)
    if datos is None:
        datos = leer(proyecto)
    valor = datos.get("ui")
    if valor is None:
        return None
    if isinstance(valor, bool):
        return valor
    if isinstance(valor, list) and valor and all(
            isinstance(g, str) and g for g in valor):
        return valor
    raise ValueError(f"ui debe ser true, false o una lista no vacía de globs: {valor!r}")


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


def estado(proyecto):
    """(dependencias, caches, clave) de `[estado]`; vacíos sin tabla, rutas relativas como `junit`."""
    tabla = matriz(proyecto)["estado"].get("valores", {}).get("estado")
    if not isinstance(tabla, dict):
        return (), (), ()
    salida = []
    for nombre in ("dependencias", "caches", "clave"):
        rutas = tabla.get(nombre, [])
        if not isinstance(rutas, list) or any(
                not isinstance(r, str) or os.path.isabs(r) or ".." in r.split("/") for r in rutas):
            raise ValueError(f"estado.{nombre} debe ser una lista de rutas relativas: {rutas!r}")
        salida.append(tuple(rutas))
    return tuple(salida)


def gate_entrega(proyecto):
    """Comando de selección de la entrega (`gate_entrega = "<cmd>"`), o None.

    GATE-FAIL-FAST enmienda 2: única lectura de la clave nueva en el núcleo.
    """
    registro = matriz(proyecto)["afectados"]
    if registro["estado"] != "declarada":
        return None
    return registro["valores"].get("gate_entrega") or None


def compartidos(proyecto):
    """Globs declarados que fuerzan suite completa y regate; sin valor oculto.

    GATE-FAIL-FAST enmienda 2: reemplaza a la constante `COMPARTIDOS` de
    `dw/gate.py`. Un proyecto que no declara la clave no tiene compartidos.
    """
    return set(leer(proyecto).get("compartidos") or ())


def ruta_normal(ruta: str) -> str:
    """Ruta relativa normalizada para comparar Files con la config del proyecto."""
    return os.path.normpath(str(ruta).strip()).replace(os.sep, "/")


def registros_por_linea(proyecto):
    """Rutas declaradas como registros por línea, normalizadas; vacío sin clave.

    REGISTROS-POR-LINEA: se leen por `leer` (lector único); cada ruta es
    relativa al repo. Sin la clave, o con un valor que no es una lista, el
    resultado es vacío y el comportamiento queda como hoy.
    """
    try:
        rutas = leer(proyecto).get("registros_por_linea", ())
    except (OSError, ValueError):
        return set()
    if not isinstance(rutas, (list, tuple)):
        return set()
    return {ruta_normal(r) for r in rutas if isinstance(r, str)}


def rojo(proyecto):
    """Comando `rojo = "<cmd> {tests}"`, o None si no está declarado o se renunció.

    Con renuncia en `[gate_sin]` no se corre el rojo (la fila lleva `sin:
    ["rojo"]`, punto 4). Sin clave rige el default de hoy, que arma el gate.
    """
    if matriz(proyecto)["rojo"]["estado"] == "no-soporta":
        return None
    return leer(proyecto).get("rojo") or None


def tests_glob(proyecto):
    """Patrones de test separados por coma; uno solo por defecto (los de hoy)."""
    return leer(proyecto).get("tests_glob") or TESTS_GLOB_DEFAULT


def es_test(proyecto, ruta):
    """Único juez de «qué es un test»: lo usan gate y candados."""
    return any(fnmatch.fnmatch(ruta, g.strip())
               for g in tests_glob(proyecto).split(",") if g.strip())


def pruebas_en_diff(diff: str, proyecto) -> list:
    """Rutas del diff que el contrato trata como tests (ROJO-POR-CONTRATO).

    Chokepoint único para el escaneo de candados (RUST-41 R6): los cuatro
    llamadores del binario (`batch`, `prefirma`, `watch`, `register` vía
    `runner`) filtran con esto antes de `candado.escanear`.
    """
    rutas = []
    for linea in diff.splitlines():
        if linea.startswith("diff --git "):
            ruta = linea.split(" a/", 1)[-1].split(" b/", 1)[0]
            if ruta not in rutas and es_test(proyecto, ruta):
                rutas.append(ruta)
    return rutas


# REGLAS-COMO-TESTS / TOPES-POR-COHESION: registro único de las reglas. Cada
# `[[regla]]` lleva por qué y arreglo; el rechazo y la receta salen de aquí,
# nunca de un dict en el núcleo. Sin id registrado falla cerrado.
CAMPOS_REGLA = ("id", "porque", "arreglo", "dueno", "ticket", "ruta")


def reglas(proyecto):
    """{id: registro} con los seis campos obligatorios y sin ids duplicados."""
    entradas = leer(proyecto).get("regla", ()) or ()
    if not isinstance(entradas, (list, tuple)):
        raise ValueError("regla debe ser una lista de tablas [[regla]]")
    salida = {}
    for entrada in entradas:
        if not isinstance(entrada, dict):
            raise ValueError(f"regla no es una tabla: {entrada!r}")
        id_regla = entrada.get("id", "?")
        faltan = [c for c in CAMPOS_REGLA if not entrada.get(c)]
        if faltan:
            raise ValueError(f"regla {id_regla}: faltan {', '.join(faltan)}")
        if id_regla in salida:
            raise ValueError(f"regla duplicada: {id_regla}")
        salida[id_regla] = entrada
    return salida


def ensenanza(proyecto, regla):
    """Receta (`arreglo`) de una regla, o '' si no está en el registro."""
    return reglas(proyecto).get(regla, {}).get("arreglo", "")



# CORTE-CAPAS-CORE: `comando_rojo` subió a `gate/red.py`, su único llamador;
# el contrato conserva `rojo` y `es_test`, que deciden los patrones del test.


def _detalle(registro):
    estado = registro["estado"]
    if estado == "pendiente":
        return f"no declarada; ticket {registro['ticket']}"
    if estado == "no-soporta":
        return f"no soportada; motivo: {registro['motivo']}"
    return "declarada; " + ", ".join(f"{k}={v!r}" for k, v in registro["valores"].items())



# --- fusión de registros por línea y driver de git (FRONTERA-SIN-CHOQUES) ---
INICIO = "# BEGIN agent-relay-registros"
FIN = "# END agent-relay-registros"
ATRIBUTO = "merge=agent-relay-registro"
CLAVE_CONFIG = "merge.agent-relay-registro.driver"
SUBCOMANDO = "fusionar-registro"


# --- función pura ----------------------------------------------------------
def _lineas(texto):
    """Lista de líneas, o None si alguna entrada no se puede leer como texto."""
    if isinstance(texto, bytes):
        try:
            texto = texto.decode("utf-8")
        except UnicodeDecodeError:
            return None
    if not isinstance(texto, str):
        return None
    return texto.splitlines()


def _es_cabecera(linea: str) -> bool:
    limpia = linea.strip()
    return not limpia or limpia.startswith("#")


def _clave(linea: str) -> str:
    return linea.split("#", 1)[0].strip()


def fusionar_registro(base, ours, theirs) -> tuple[str, bool]:
    """`(texto, ok)` para un registro con una entrada por línea.

    Conjunto `(A∩B) ∪ (A−base) ∪ (B−base)` sobre líneas completas: así se unen
    borrados de ambos lados y un renombre vale borrado más alta. El orden es el
    de `ours` sin lo borrado; cada alta de `theirs` va tras su vecina anterior
    que haya sobrevivido, o al final. `ok=False` (y el caller cae a texto)
    si cabeceras cambiadas distinto, clave con dos motivos o texto ilegible.
    """
    b, a, c = _lineas(base), _lineas(ours), _lineas(theirs)
    if b is None or a is None or c is None:
        return "", False

    cab_b = [x for x in b if _es_cabecera(x)]
    cab_a = [x for x in a if _es_cabecera(x)]
    cab_c = [x for x in c if _es_cabecera(x)]
    if cab_a != cab_b and cab_c != cab_b and cab_a != cab_c:
        return "", False

    ent_b = [x for x in b if not _es_cabecera(x)]
    ent_a = [x for x in a if not _es_cabecera(x)]
    ent_c = [x for x in c if not _es_cabecera(x)]
    sb, sa, sc = set(ent_b), set(ent_a), set(ent_c)
    resultado = (sa & sc) | (sa - sb) | (sc - sb)

    por_clave: dict[str, str] = {}
    for linea in resultado:
        clave = _clave(linea)
        if clave in por_clave and por_clave[clave] != linea:
            return "", False
        por_clave[clave] = linea

    salida: list[str] = []
    vistos: set[str] = set()
    for linea in ent_a:
        if linea in resultado and linea not in vistos:
            salida.append(linea)
            vistos.add(linea)
    for i, linea in enumerate(ent_c):
        if linea not in resultado or linea in vistos:
            continue
        vecina = next((otra for otra in reversed(ent_c[:i]) if otra in vistos), None)
        if vecina is None:
            salida.append(linea)
        else:
            salida.insert(salida.index(vecina) + 1, linea)
        vistos.add(linea)

    cabecera = cab_a if cab_a != cab_b else cab_c
    texto = "\n".join(cabecera + salida)
    if any((x.endswith(b"\n") if isinstance(x, bytes) else
            isinstance(x, str) and x.endswith("\n"))
           for x in (base, ours, theirs)):
        texto += "\n"
    return texto, True


# --- instalación del driver ------------------------------------------------
def _git(project, *args) -> subprocess.CompletedProcess:
    return subprocess.run(["git", "-C", str(project), *args],
                          capture_output=True, text=True)


def _git_texto(project, *args) -> str:
    """La misma primitiva, con la forma que `_config_de_ref` ya consumía.

    `dw.nucleo.git` devolvía `stdout.strip()` y convertía el código de salida
    en `ValueError`; aquí se obtiene de `_git` sin segunda llamada ni copia.
    """
    resultado = _git(project, *args)
    if resultado.returncode:
        raise ValueError(f"git {' '.join(args)}: {resultado.stderr.strip()}")
    return resultado.stdout.strip()


def argv_relay_puente(*argumentos: str) -> list[str]:
    """El argv de entrada al relay que arranca: intérprete + puente `scripts/relay.py`.

    ANCLA-RELAY-PUENTE (M-2124): único lugar donde se decide la ruta ejecutable
    del relay, compartido por `comando_ancla` y `comando_driver`. El relay real
    vive en `cli/relay.py`, al que el puente delega; invocar el `cli` directo no
    arranca porque no lleva `scripts/` en `sys.path` (medido en este árbol).
    """
    return [sys.executable, str(_paths.ruta_vieja("relay")), *argumentos]


def comando_driver() -> str:
    """`sys.executable` más la entrada fija instalada, igual que `comando_ancla`.

    La entrada ejecutable es el puente `scripts/relay.py` de la skill en uso
    (no una copia dentro del proyecto). Ver `argv_relay_puente`, la fuente única.
    """
    return shlex.join(argv_relay_puente(SUBCOMANDO, "%O", "%A", "%B", "%P"))


# RUST-93B2-HUBS-OPS: production doors over the native subcommands. Every live
# `messaging.routing` / `messaging.store` write-use calls these instead of
# importing the hub: no routing, mailbox or receipt logic stays in Python.
# ValueError carries the last stderr line; best-effort callers keep their own
# try/except, as they did around the hub.

def _llamar(*argumentos: str) -> str:
    """Stdout of a native call; ValueError with the last stderr line.

    Straight to the binary, never through the Python bridge: under
    `RELAY_DESDE_RUST=1` (a Python command the binary fell back to) the bridge
    cannot route to native and `cli/relay.py` has no such subcommand.
    """
    from core import rust_puente
    binario = rust_puente._binario()
    if binario is None:
        raise ValueError("%s: sin binario relay" % argumentos[1])
    entorno = {k: v for k, v in os.environ.items() if k != "RELAY_DESDE_RUST"}
    proc = subprocess.run([str(binario), *argumentos], capture_output=True,
                          text=True, timeout=120, env=entorno)
    if proc.returncode:
        detalle = (proc.stderr or proc.stdout).strip().splitlines()
        raise ValueError("%s: %s" % (argumentos[1], detalle[-1] if detalle else "rc=%d" % proc.returncode))
    return proc.stdout.strip()


def _puerta(fijos: list, pares: tuple) -> str | None:
    """A notice door: fixed argv plus `--flag value` pairs, skipping Nones."""
    argv = list(fijos)
    for flag, valor in pares:
        if valor is not None:
            argv += [flag, str(valor)]
    return _llamar(*argv) or None


def avisar(root: str, clase: str, remitente: str, texto: str, *,
           pm: str | None = None, ticket: str | None = None,
           pr: int | None = None, objeto: str | None = None,
           head: str | None = None, hecho: str | None = None) -> str | None:
    """`relay inbox avisar` (B1): routing, dedup, replacement and wake, native."""
    return _puerta(["inbox", "avisar", root, "--clase", clase, "--remitente", remitente,
                    "--texto", texto],
                   (("--pm", pm), ("--ticket", ticket), ("--pr", pr),
                    ("--objeto", objeto), ("--head", head), ("--hecho", hecho)))


def alarma_infra(root: str, id: str, *, pr: int | None = None,
                 head: str | None = None, sha: str | None = None,
                 tipo: str | None = None, detalle: str = "") -> str | None:
    """`relay alarma infra-interrumpida` (B3): one notice per fact, native."""
    return _puerta(["alarma", "infra-interrumpida", root, "--id", id],
                   (("--pr", pr), ("--head", head), ("--sha", sha),
                    ("--tipo", tipo), ("--detalle", detalle)))


def transicionar(carga: dict) -> dict:
    """`relay request transition --payload-json` (B2): the guarded receipt door."""
    return json.loads(_llamar("request", "transition", "--payload-json", json.dumps(carga)))


def inbox_messages(root: str, buzon: str) -> list:
    """`relay inbox messages` (B4): rows with `epoch`; attribute access, no hub import."""
    import types
    filas = json.loads(_llamar("inbox", "messages", root, buzon))["messages"]
    return [types.SimpleNamespace(**f) for f in filas]


def inbox_mailboxes(root: str) -> list:
    """`relay inbox mailboxes` (B4): every mailbox of an inbox."""
    return json.loads(_llamar("inbox", "mailboxes", root))["mailboxes"]


def inbox_reemplazar(root: str, buzon: str, mid: str, por: str) -> None:
    """`relay inbox reemplazar` (B4): mark the previous row read, note the new one."""
    _llamar("inbox", "reemplazar", root, "--buzon", buzon, "--mid", mid, "--por", por)


def plano(nombre: str | None) -> str:
    """`relay notice identidad.plain` (RUST-31): tildes fuera, mismo buzón."""
    from core import rust_puente as _puente
    return str(_puente.llamar("notice", {"op": "identidad.plain",
                                        "nombre": nombre or ""})["plano"])


def asistente(root: str) -> str:
    """Buzón del asistente: `asistente_dueno`, si no el PO nativo.

    RUST-93B2-HUBS: el asistente sin el módulo de roles; la reserva nace del
    PO que ya resuelve el nativo (`wake_core.po`), que trae el histórico.
    """
    candidatos = []
    d = os.path.abspath(root)
    while True:
        candidatos.append(d)
        padre = os.path.dirname(d)
        if padre == d:
            break
        d = padre
    cwd = os.path.abspath(os.getcwd())
    if cwd not in candidatos:
        candidatos.append(cwd)
    for cand in candidatos:
        try:
            valor = _config.asistente_dueno(cand)
        except Exception:
            continue
        if valor:
            return valor
    import wakeup.wake_core as _nucleo
    return _nucleo.po(root)


def send(root: str, buzon: str, remitente: str, texto: str) -> str | None:
    """`relay inbox send` directo (B4): solo lo usa quien ya resolvió el destino.

    El ruteo por clase va por `avisar`; esto es el escritor único del buzón.
    """
    return _puerta(["inbox", "send", root, "--to", buzon, "--from", remitente,
                    "--msg", texto], ())


def proyectar_recibo(root: str, pid: str, a: str | None = None, **datos) -> dict:
    """`request transition` con la forma vieja: `a` + datos sueltos.

    RUST-93B2-HUBS: los llamadores de `store.proyectar_recibo` pasan aquí sin
    importar el hub; los guardas (terminales, verified, commit) los pone el
    nativo (`recibo_escritor::actualizar`). `_esperado`/`_cambio`/`_commit`/
    `_path`/`_quitar` conservan su sentido; `status` en datos sigue vetado.
    """
    cambio = datos.pop("_cambio", "el recibo cambió durante la transición; reintenta")
    esperado = datos.pop("_esperado", None)
    commit = datos.pop("_commit", None)
    datos.pop("_path", None)
    quitar = datos.pop("_quitar", ())
    if "status" in datos:
        raise ValueError("proyectar_recibo: the state goes in `a`, not in the data")
    carga: dict = {"id": pid, "inbox": str(root), "datos": dict(datos)}
    if a is not None:
        carga["a"] = a
    if esperado is not None:
        carga["esperado"] = esperado
    if commit is not None:
        carga["commit"] = commit
    if cambio is not None:
        carga["cambio"] = cambio
    if quitar:
        carga["quitar"] = list(quitar)
    return transicionar(carga)


def _sin_bloque(texto: str) -> str:
    """Quita el bloque marcado sin tocar ninguna otra línea (bytes intactos)."""
    dentro = False
    conservadas = []
    for linea in texto.splitlines(keepends=True):
        contenido = linea.rstrip("\r\n")
        if contenido.strip() == INICIO:
            dentro = True
            continue
        if contenido.strip() == FIN:
            dentro = False
            continue
        if not dentro:
            conservadas.append(linea)
    return "".join(conservadas)


def asegurar_driver_registros(project) -> None:
    """Declara el driver para las rutas de la config; sin clave, lo retira.

    Idempotente: solo escribe si el contenido cambió. El bloque vive en
    `$(git rev-parse --git-common-dir)/info/attributes`, compartido por todos
    los worktrees; la config se fija en el repo, nunca en el proyecto leído.
    """
    # Sin repo no hay ni attributes ni config donde declarar el driver (p. ej.
    # `relay update --destino` en un dir cualquiera, o un proyecto de test).
    # La comprobación de archivo evita lanzar git en vano en esos casos.
    if not (Path(str(project)) / ".git").exists():
        return
    rutas = sorted(registros_por_linea(project))
    comun = _git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")
    if comun.returncode:
        return
    atributos = Path(comun.stdout.strip()) / "info" / "attributes"
    actual = atributos.read_bytes().decode("utf-8") if atributos.is_file() else ""

    deseado = _sin_bloque(actual)
    if rutas:
        if deseado and not deseado.endswith("\n"):
            deseado += "\n"
        bloque = [INICIO]
        bloque += [f"{ruta} {ATRIBUTO}" for ruta in rutas]
        bloque += [FIN, ""]
        deseado += "\n".join(bloque)
    if deseado != actual:
        atributos.parent.mkdir(parents=True, exist_ok=True)
        atributos.write_bytes(deseado.encode("utf-8"))

    valor = _git(project, "config", "--get", CLAVE_CONFIG)
    actual_config = valor.stdout.strip() if valor.returncode == 0 else None
    querido = comando_driver() if rutas else None
    if actual_config == querido:
        return
    if querido is None:
        _git(project, "config", "--unset", CLAVE_CONFIG)
        return
    fijar = _git(project, "config", CLAVE_CONFIG, querido)
    if fijar.returncode:
        raise ValueError(f"git config {CLAVE_CONFIG}: {fijar.stderr.strip()}")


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
