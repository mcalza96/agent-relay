"""Contrato del gate: capacidades, su estado en .scrum.toml y qué se pierde.

F0 del plan núcleo-testing; F3 (ROJO-POR-CONTRATO) lo hace lector único de
`rojo`/`tests_glob` y juez de «qué es un test». El bloqueo de D3 llega en
GATE-NUCLEO. Sin importar gate al cargar: el módulo corre directo por ruta.

Los estados siguen el vocabulario de harness.py: `declarada` (la clave está),
`pendiente` (con ticket) y `no-soporta` (con motivo en `[gate_sin]`).
"""
from __future__ import annotations

import fnmatch
import os
import re
import shlex
import subprocess
import sys
import tomllib

from core import paths as _paths
from pathlib import Path

# Capacidad -> clave(s) en .scrum.toml. `rojo` necesita el comando y el glob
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
# Enmienda 19:4x: único archivo de configuración y único lugar que lo abre.
RUTA_CONFIG = ".agent-relay/proyecto.toml"
RUTA_RESERVA = ".scrum.toml"
NOMBRES = (RUTA_CONFIG, RUTA_RESERVA)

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
# R6: el aviso de reserva sale una vez por proceso, no en cada lectura (el log
# del fondo se llenaba con una línea por llamada a `leer`).
_RESERVA_AVISADA: set[str] = set()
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
    """Archivo de configuración vigente, o None si no hay ninguno.

    El nombre del archivo (y el de la reserva) se decide solo aquí: nadie más
    conoce `.scrum.toml` como fuente de configuración del proyecto.
    """
    for nombre in NOMBRES:
        candidato = os.path.join(proyecto, nombre)
        if os.path.isfile(candidato):
            return candidato
    return None


def _fusionar(base: dict, nuevo: dict) -> dict:
    """`nuevo` manda por clave; donde ambos son tablas, se fusionan en profundidad."""
    salida = dict(base)
    for clave, valor in nuevo.items():
        if isinstance(valor, dict) and isinstance(salida.get(clave), dict):
            salida[clave] = _fusionar(salida[clave], valor)
        else:
            salida[clave] = valor
    return salida


def leer(proyecto):
    """Único lugar que abre la configuración. Sin archivos: vacío; TOML roto: ValueError.

    Se leen AMBOS: `RUTA_CONFIG` manda por clave y `RUTA_RESERVA` rellena las
    que falten (R6, M-4288). `[project]` se aplana en cada uno antes de fusionar
    (JUNIT-TABLA), así una clave de la reserva bajo `[project]` no se pierde
    aunque el otro archivo traiga `[project]`. El aviso de reserva sale solo si
    no hay config y una sola vez por proceso.
    """
    carpeta = os.path.join(proyecto, os.path.dirname(RUTA_CONFIG))
    propio = os.path.basename(RUTA_CONFIG)
    # CONFIG-HUERFANA (2026-11-26): `.agent-relay/config.toml` quedó sin leer tras
    # el cambio de nombre y el buzón PO volvió en silencio al valor por defecto.
    huerfanos = sorted(n for n in (os.listdir(carpeta) if os.path.isdir(carpeta) else ())
                       if n.endswith(".toml") and n != propio)
    if huerfanos:
        raise ValueError(f"{carpeta}: {', '.join(huerfanos)} no se lee; "
                         f"fusiónalo en {propio} y bórralo")
    leidos = {}
    for nombre in NOMBRES:
        camino = os.path.join(proyecto, nombre)
        try:
            with open(camino, "rb") as f:
                actual = tomllib.load(f)
        except OSError:
            continue
        except tomllib.TOMLDecodeError as exc:  # CONFIG-HUERFANA: roto no es vacío
            raise ValueError(f"{camino}: TOML roto ({exc})") from exc
        tabla = actual.get(TABLA_PROYECTO)
        leidos[nombre] = {**tabla, **actual} if isinstance(tabla, dict) else actual
    config = leidos.get(RUTA_CONFIG)
    reserva = leidos.get(RUTA_RESERVA)
    if config is None:
        if reserva is not None:
            clave = os.path.abspath(os.path.join(proyecto, RUTA_RESERVA))
            if clave not in _RESERVA_AVISADA:
                _RESERVA_AVISADA.add(clave)
                print(f"[aviso] {RUTA_CONFIG} (antes .agent-relay/config.toml) no existe; "
                      f"leyendo {RUTA_RESERVA} ({clave}).", file=sys.stderr)
        return reserva or {}
    return _fusionar(reserva or {}, config)


def precios(proyecto):
    """Tarifas por modelo (USD por millón); tabla opcional, vacía si falta."""
    datos = leer(proyecto)
    tabla = datos.get("precios")
    return tabla if isinstance(tabla, dict) else {}


def _config_de_ref(proyecto, git, ref):
    """Config versionada en `ref`, con la precedencia de `leer`; None si git falla.

    PREVIEW-SOLO-UI: el merge rige por lo que dice origin/main, no por el
    árbol de trabajo de un checkout que nadie sincroniza. Lee solo las dos
    rutas de NOMBRES por la primitiva de git que ya usa el núcleo; un archivo
    ausente en el ref se salta. TOML roto sí se propaga: no se disfraza de
    «sin configuración» para caer al árbol. R3: el resultado se memoriza por
    (proyecto, ref) en el proceso para que el re-registro no repita los dos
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
    reserva = leidos.get(RUTA_RESERVA)
    if config is None:
        resultado = reserva
    elif reserva is None:
        resultado = config
    else:
        resultado = _fusionar(reserva, config)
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


# REGLAS-COMO-TESTS F1: catálogo único de reglas. El núcleo valida y arma el
# rechazo; ningún test repite el literal ni decide el formato por su cuenta.
CAMPOS_REGLA = ("id", "porque", "arreglo", "dueno", "ticket", "ruta")


def reglas(proyecto):
    """`{id: campos}` de los `[[regla]]` de la config; ValueError si están rotos.

    Un `porque` o un `arreglo` vacío no es una regla: es un rechazo mudo. Fallar
    aquí (y no más abajo) es lo que mantiene el catálogo al día.
    """
    entradas = leer(proyecto).get("regla", ())
    if not isinstance(entradas, (list, tuple)):
        raise ValueError(f"regla debe ser una lista de [[regla]]: {entradas!r}")
    por_id = {}
    for entrada in entradas:
        if not isinstance(entrada, dict):
            raise ValueError(f"[[regla]] no es una tabla: {entrada!r}")
        faltan = [c for c in CAMPOS_REGLA
                  if not isinstance(entrada.get(c), str) or not entrada[c].strip()]
        if faltan:
            raise ValueError(f"regla {entrada.get('id', '?')!r}: faltan {', '.join(faltan)}")
        id_regla = entrada["id"].strip()
        if id_regla in por_id:
            raise ValueError(f"regla duplicada: {id_regla}")
        por_id[id_regla] = {c: entrada[c].strip() for c in CAMPOS_REGLA}
    return por_id


def ensenanza(proyecto, id_regla):
    """Receta (`arreglo`) de la regla desde el catálogo; '' si no está."""
    return reglas(proyecto).get(id_regla, {}).get("arreglo", "")


def rechazo_regla(proyecto, id_regla, detalle):
    """Formato único del rechazo, armado por el núcleo.

    Un id que no está en el registro no tiene mensaje válido: se rechaza con
    ValueError en vez de soltar un texto sin por qué ni arreglo.
    """
    regla = reglas(proyecto).get(id_regla)
    if regla is None:
        raise ValueError(f"regla {id_regla!r} no está en el registro; no se puede formatear el rechazo")
    return (f"REGLA {id_regla}: {detalle} · por qué: {regla['porque']} "
            f"· arreglo: {regla['arreglo']}")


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
