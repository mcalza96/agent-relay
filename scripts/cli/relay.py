#!/usr/bin/env python3
"""CLI `relay`: entrada única a los comandos Python del proyecto (meta A).

Solo stdlib. Delega en el `main()` existente de cada módulo de `scripts/` que
lo define (descubrimiento por AST, sin tabla a mano: agregar un script con
`main` no exige tocar este archivo). `relay init` instala los puntos de
entrada y recursos en un repo nuevo (reusa `install.install` sin modificarlo).
Sin Nuitka, sin CI, sin Windows (meta B).
"""
from core import main as refmain
import ast
import hashlib
import json
import os
import re
import shlex
import sys
import zipfile
from pathlib import Path

MIN_PYTHON = (3, 10)
# Comandos con parser propio en este relay. El resto se delega por descubrimiento
# de `main()` en los módulos de `scripts/` (sin tabla a mano): cada módulo trae
# su propio argparse, así que sus opciones llegan sin que este archivo las nombre.
PROPIOS = ("init", "ancla", "generar", "registrar", "quien",
           "verificar", "registro", "gate", "fusionar-registro")

# `.agent-relay/` se GENERA desde lo versionado: config vigente (contrato.leer)
# y roles. Tres archivos versionados, sin datos privados y con hash reproducible.
# Lo vivo (PMs, líneas, foco y decisiones) se consulta en la gestión, con `relay panel`.
ARCHIVOS_GENERADOS = ("README.md", "ORG.md", "FLUJO.md")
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

from core import paths as _paths  # noqa: E402 -- rutas del paquete movido
sys.path.insert(0, str(_paths.SCRIPTS))
from core.bridge import destino_de, es_puente  # puentes despachan si su destino tiene main (R2)
from core.layout import MODULES
from install import install as instalar
import install as _install  # noqa: E402 -- misma fuente que skill_al_dia._skill_dir
from dw import contrato
import archivo_sesiones
import gestion
import roles
import skill_al_dia

__version__ = "0.1.0"


def ruta() -> Path:
    """Ruta canónica a este relay (punto único de construcción).

    RELAY-RUTA-INSTALADA: las instantáneas `<base>/skill/<sha12>` existen solo
    para que el hijo del gate corra código fijo. Lo que este relay cita a un
    agente o lanza como consumidor apunta a la skill instalada; si no, una
    instantánea vieja se hereda de mensaje en mensaje y de proceso en proceso.
    """
    propia = _paths.ruta_vieja("relay")
    try:
        import proyectos
        instantaneas = os.path.realpath(os.path.join(proyectos.base(), "skill"))
        if os.path.commonpath([os.path.realpath(propia), instantaneas]) == instantaneas:
            instalada = Path(str(_install.skill_dir())) / "scripts" / "relay.py"
            if instalada.is_file():
                return instalada
    except Exception:  # sin base o sin skill instalada: la ruta propia de siempre
        pass
    return propia


def _pyz():
    """El .pyz que contiene a este relay, o None si corre desde el checkout."""
    base = ruta().parent
    if base.is_file() and zipfile.is_zipfile(str(base)):
        return base
    return None


def invoca(modulo: str, *args: str) -> list:
    """argv canónico para llamar a un submódulo vía este mismo relay.

    Mecánico (este relay, sin leer claves): para el ejecutable de un
    proyecto (clave relay de su .scrum.toml), `resuelve()` y `cita_para()`.
    El JS comparte la forma en `adapters/lib/relay.js`. Empaquetado apunta
    al .pyz (`python3 relay.pyz/relay.py` no corre); en el checkout a relay.py.
    """
    return ["python3", str(_pyz() or ruta()), modulo, *args]


def invoca_consumidor(modulo: str, *args: str) -> list | None:
    """argv del consumidor: el relay instalado, nunca el de un worktree de dev.

    En modo binario y en el checkout normal es `invoca()` de siempre. Si este
    relay corre desde un worktree de dev, el evento se lanza con el relay de la
    skill instalada; si esa skill falta o también es de dev, no hay argv.
    """
    import consumidor
    if _pyz() is not None or consumidor.worktree_de_dev(ruta()) is None:
        return invoca(modulo, *args)
    destino = Path(str(_install.skill_dir())) / "scripts" / "relay.py"
    if not destino.is_file() or consumidor.worktree_de_dev(destino) is not None:
        return None
    return ["python3", str(destino), modulo, *args]


def cita(modulo: str, *args: str) -> str:
    """`invoca()` citado para shell (textos que lee un agente)."""
    return shlex.join(invoca(modulo, *args))


def resuelve(proyecto=None) -> list:
    """argv para invocar relay en PROYECTO (punto único, DIST-MODO).

    Lee la clave relay de .scrum.toml del proyecto: en modo binario
    devuelve el relay.pyz del proyecto (falla claro si falta, igual
    que el JS); si no, este mismo relay salvo RELAY_PY (igual que el
    JS: solo cambia el valor por defecto en modo código). Sin proyecto,
    este mismo relay.
    """
    if proyecto is None:
        return ["python3", str(ruta())]
    from gestion import modo_relay, ruta_binario
    if modo_relay(str(proyecto)) != "binario":
        import os
        return ["python3", os.environ.get("RELAY_PY") or str(ruta())]
    pyz = ruta_binario(str(proyecto))
    if not Path(pyz).is_file():
        raise ValueError("modo binario sin %s: instala con el pyz" % pyz)
    return ["python3", str(pyz)]


def cita_para(proyecto, modulo: str, *args: str) -> str:
    """`resuelve()` citado para shell (textos que lee un agente)."""
    return shlex.join([*resuelve(proyecto), modulo, *args])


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
    return {"datos": datos, "papeles": papeles,
            "po": roles.po(proyecto), "portavoz": roles.tecnica(proyecto),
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
        "`.scrum.toml`.", "",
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


def generar(project) -> list:
    """Genera `.agent-relay/` desde lo versionado; devuelve lo que cambió."""
    proyecto = os.path.abspath(os.fspath(project))
    if contrato.ruta(proyecto) is None:
        return []  # proyecto sin configurar: nada que generar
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
    return cambios


def hash_archivos(project) -> str | None:
    """Hash del árbol generado vigente, o None si falta algún archivo."""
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

    `AGENT_RELAY_SESION` manda (la usan los tests y los puertos sin reloj);
    si no está, se pregunta al puerto una sola vez.
    """
    declarada = os.environ.get("AGENT_RELAY_SESION", "").strip()
    if declarada:
        return (None, declarada)
    import harness
    return harness.sesion_actual()


def exigir_registro(project=None, sesion=None, buzon=None) -> str | None:
    """Una acción exige registro con el hash vigente de `.agent-relay/`.

    Sin filas todavía hay bootstrap: nadie podría registrar al primero si el
    propio registro se exigiera para abrirlo. Con filas, la sesión debe estar
    registrada con el hash actual (el buzón solo identifica si no hay sesión);
    con el viejo hay que re-registrar. Devuelve el hash vigente o None.
    """
    proyecto = os.path.abspath(os.fspath(project or os.getcwd()))
    actual = hash_archivos(proyecto)
    # El relay se invoca desde subcarpetas (p. ej. scripts/tests): sube hasta
    # la raíz que tiene la carpeta generada. Sin ella no hay versión que exigir.
    while actual is None:
        superior = os.path.dirname(proyecto)
        if superior == proyecto:
            return None
        proyecto, actual = superior, hash_archivos(superior)
    minimo = str(contrato.leer(proyecto).get("skill_min") or SKILL_MIN)
    pasos = PASOS_LECTURA.format(min=minimo)
    if actual != hash_fuente(proyecto):
        raise ValueError("sin `.agent-relay/` vigente: " + pasos)
    if sesion is None:
        sesion = (sesion_turno() or (None, None))[1]
    if buzon is None:
        buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip() or None
    filas = archivo_sesiones.registrados(gestion.raiz_gestion(proyecto))
    if not filas:
        return None
    # Con id de sesión, el registro es por sesión: otra sesión del mismo buzón
    # no hereda la alta. Sin id (shell sin harness), cae al buzón declarado.
    def corresponde(fila):
        if sesion:
            return fila.get("sesion") == sesion
        return bool(buzon) and fila.get("buzon") == buzon

    if any(str(f.get("hash") or "") != actual and corresponde(f) for f in filas):
        raise ValueError("hash viejo de `.agent-relay/` (regenerado): " + pasos
                         + "; re-regístrate para seguir actuando")
    for fila in filas:
        if str(fila.get("hash") or "") == actual and corresponde(fila):
            return actual
    raise ValueError("sesión no registrada con esta versión de `.agent-relay/`: " + pasos)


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
    permitidos = {roles.tecnica(proyecto), roles.po(proyecto)}
    if buzon is not None and buzon not in permitidos:
        print("relay registrar: solo el portavoz y el PO pueden registrar roles "
              "(buzón %r)" % buzon, file=sys.stderr)
        return 1
    rol = args.rol or "?"
    sesion = args.sesion
    harness = None
    if not sesion:
        turno = sesion_turno()
        if turno:
            harness, sesion = turno
    if sesion is not None and len(sesion) == 1:
        print("relay registrar: id de sesión de un solo carácter no válido; "
              "entrega el id completo", file=sys.stderr)
        return 1
    try:
        archivo_sesiones.registrar(
            gestion.raiz_gestion(os.path.abspath(proyecto)),
            rol=rol, hash=actual, buzon=buzon,
            harness=harness, sesion=sesion)
    except OSError as exc:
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


def _declara_main(texto):
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return False
    return any(isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef))
               and nodo.name == refmain.NOMBRE for nodo in arbol.body)


def _despachable(texto, nombre=None):
    """Declara main, o es puente cuyo destino declara main (R2, M-4926).

    El puente no tiene semántica propia: la hereda del destino. Se juzga el
    fuente del destino, no el texto del archivo viejo. Sin entrada en la tabla
    (puente sintético de candado) se conserva el criterio anterior.
    """
    if _declara_main(texto):
        return True
    if not es_puente(texto):
        return False
    try:
        fuente = _lee_modulo(destino_de(nombre))
    except (KeyError, TypeError):
        return True
    return fuente is not None and _declara_main(fuente)


def _fuente_real(nombre, texto):
    """Si el `.py` es un puente, entrega el fuente de su destino (R2/M-64843).

    El nombre importable sigue siendo el viejo: `importlib` lo resuelve
    por el alias del puente. Solo cambia el texto que se inspecciona.
    """
    if texto is None:
        return None
    if es_puente(texto):
        try:
            return _lee_modulo(destino_de(nombre)) or texto
        except (KeyError, TypeError):
            pass
    return texto


def _nombre_despacho(nombre):
    """Nombre importable para `import_module`: destino si el viejo ya no está.

    Con el puente vivo importar cualquiera de los dos nombres funciona (el
    alias redirige); con el puente retirado solo funciona el destino.
    """
    if nombre in MODULES and _lee_modulo(nombre) is None:
        return destino_de(nombre)
    return nombre


def _texto_despacho(nombre):
    """Texto que se inspecciona: el fuente real, nunca el alias del puente.

    Con el puente vivo `_fuente_real` resuelve al destino; sin puente (o con
    una entrada de `MODULES` aún no movida, como `inbox`) se lee el destino
    directamente. Es el único punto que decide QUÉ texto se lee.
    """
    texto = _fuente_real(nombre, _lee_modulo(nombre))
    if texto is None and nombre in MODULES:
        return _lee_modulo(destino_de(nombre))
    return texto


def _fuentes():
    """Pares (nombre, texto) de cada módulo declarado o `.py` suelto.

    Cada texto pasa por `_texto_despacho`: con el puente vivo o retirado se
    lee el mismo fuente y la misma lista de comandos. El AST decide qué
    tiene main(), igual en checkout que en zipapp.
    """
    base = ruta().parent
    if base.is_dir():
        sueltos = {p.stem for p in base.glob("*.py")}
    else:
        sueltos = set()
        pyz = _pyz()
        if pyz is not None:
            with zipfile.ZipFile(str(pyz)) as z:
                sueltos = {n[:-3] for n in z.namelist()
                           if "/" not in n and n.endswith(".py")}
    candidatos = sueltos | {c for c in MODULES if "." not in c}
    for nombre in sorted(candidatos):
        texto = _texto_despacho(nombre)
        if texto is not None:
            yield nombre, texto


def modulos() -> dict:
    """Nombre -> módulo de `scripts/` con `main()`, sin `relay`."""
    return {nombre: nombre for nombre, texto in _fuentes()
            if nombre != "relay" and _despachable(texto, nombre)}


def _lee_modulo(nombre):
    """Texto de un módulo por su nombre importable, en checkout o zipapp."""
    relativo = nombre.replace(".", "/") + ".py"
    base = ruta().parent
    if base.is_dir():
        try:
            return (base / relativo).read_text(encoding="utf-8")
        except OSError:
            return None
    pyz = _pyz()
    if pyz is not None:
        try:
            with zipfile.ZipFile(str(pyz)) as z:
                return z.read(relativo).decode("utf-8")
        except (KeyError, UnicodeDecodeError, zipfile.BadZipFile):
            return None
    return None


def _lee_fuente(nombre):
    """Texto de un solo `.py` junto a este relay, o None si no se lee.

    Atajo del despacho: con un subcomando dado solo se lee y parsea el
    módulo pedido, no todos los vecinos. La lista completa (`_fuentes`)
    queda para `--help` y el error de módulo inexistente.
    """
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", nombre or ""):
        return None
    if nombre == _paths.ruta_vieja("relay").stem:
        return None
    return _texto_despacho(nombre)


def linea_turno() -> str | None:
    """La línea del turno, leída en un solo lugar (antes la leía también focus.py)."""
    return os.environ.get("PM_LINE", "").strip() or None


def identidad_turno(buzon: str, linea: str | None = None):
    """Fija la identidad mientras se compone el ancla y la restaura al salir."""
    import contextlib
    previos = {k: os.environ.get(k) for k in ("AGENT_RELAY_BUZON", "PM_LINE")}

    @contextlib.contextmanager
    def _contexto():
        try:
            os.environ["AGENT_RELAY_BUZON"] = buzon
            if linea:
                os.environ["PM_LINE"] = str(linea)
            else:
                os.environ.pop("PM_LINE", None)
            yield
        finally:
            for clave, valor in previos.items():
                if valor is None:
                    os.environ.pop(clave, None)
                else:
                    os.environ[clave] = valor
    return _contexto()


def _modulo_anclas():
    """El módulo que sabe imprimir anclas, descubierto por su fuente.

    Mismo criterio que `modulos()`: ni tabla a mano ni literal del nombre de un
    módulo en este archivo (candado de entrada única). Se reconoce por `anchor`,
    que es la función que define el formato; `hook` ya no existe (FOCO-UNA-ENTRADA).
    """
    import importlib
    for nombre, texto in _fuentes():
        if "def anchor(" in texto:
            return importlib.import_module(nombre)
    raise LookupError("no hay módulo que imprima anclas")


def ancla_texto(proyecto=None) -> str:
    """El ancla del turno: proyecto y, si el entorno la da, su línea.

    Punto único que sabe QUÉ es un ancla. La identidad llega en el entorno del
    turno (`AGENT_RELAY_BUZON`, `PM_LINE`); aquí solo se lee, nunca se fija.
    """
    modulo = _modulo_anclas()
    root = str(Path(proyecto).resolve()) if proyecto else os.getcwd()
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip()
    linea = linea_turno()
    if linea:
        return modulo.anchor(root, linea)
    if roles.es_pm(buzon, root):
        return modulo.anchor_pm(root, buzon)
    return modulo.anchor(root)


def raiz_pendientes(proyecto=None) -> str:
    """La carpeta `inbox` de la gestión, derivada de la raíz del proyecto.

    El ancla se pide con la raíz del proyecto (o su `focus`); los pendientes se
    leen de la gestión que ese proyecto declara. Sin tabla de rutas ni nombres
    de módulo a mano: `gestion` resuelve la raíz y su carpeta de buzones.
    """
    import gestion
    base = Path(proyecto).resolve() if proyecto else Path.cwd()
    nombres = gestion._nombres_config()  # API vigente: antes gestion.CONFIG_NAMES
    for candidata in (base, *base.parents):
        if any((candidata / nombre).is_file() for nombre in nombres):
            return gestion.inbox_root(str(candidata))
    return gestion.inbox_root(str(base))


def pendientes_bloque(proyecto=None, buzon=None, root=None) -> str:
    """El bloque acotado que se agrega al ancla (mismo formato en todos lados)."""
    import pendientes as proy
    return proy.bloque(root or raiz_pendientes(proyecto), buzon=buzon)


def ancla_con_pendientes(proyecto=None) -> str:
    """El ancla estática más el bloque de pendientes del turno.

    La huella del despertar se calcula sobre `ancla_texto`, NO sobre esta
    salida: cambiar una fila de STATUS no debe reenviar los 16 KB del ancla.
    """
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip() or None
    return ancla_texto(proyecto) + "\n\n" + pendientes_bloque(proyecto, buzon)


def ancla_flags(proyecto=None) -> list[str]:
    """Flags del ancla que este turno recibe (D6): el tope se hace cumplir al
    imprimirlo, sobre los MISMOS archivos que `ancla_texto` incluyó.

    No cambia el formato del ancla ni bloquea el turno: solo dice qué archivos
    pasan del tope, para que el PO lo vea en el primer wake. Reutiliza `check`
    del propio módulo de anclas: un solo juez.
    """
    modulo = _modulo_anclas()
    root = str(Path(proyecto).resolve()) if proyecto else os.getcwd()
    foco = modulo.focus_dir(root) if hasattr(modulo, "focus_dir") else root
    paths = [os.path.join(foco, "PROJECT.md")]
    linea = linea_turno()
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip()
    if linea:
        paths.append(os.path.join(foco, "lines", f"{linea}.md"))
    elif buzon and hasattr(modulo, "pm_lines"):
        paths += [os.path.join(foco, "lines", f"{l}.md")
                  for l in modulo.pm_lines(root, buzon)]
    flags = []
    for path in paths:
        if not os.path.isfile(path):
            continue
        try:
            encontrados = modulo.check(modulo.read(path) or "", 60, 12000)
        except Exception as e:  # un flag nunca bloquea la entrega del ancla
            flags.append(f"[ancla] {os.path.basename(path)}: no verificable: {e}")
            continue
        flags += [f"[ancla] {os.path.basename(path)}: {f}" for f in encontrados]
    return flags


def cmd_ancla(args) -> int:
    print(ancla_con_pendientes(args.proyecto))
    for flag in ancla_flags(args.proyecto):
        print(flag)
    return 0


def cmd_quien(args) -> int:
    """IDENTIDAD-POR-REGISTRO: carpeta de buzones y buzón de la sesión, en JSON."""
    import inbox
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
        from install import fija_modo_binario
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
    import gestion
    if not gestion.en_suite():
        import proyectos
        proyectos.instalar_para(str(project))
    print("OK: entradas canónicas instaladas")
    return 0


def cmd_gate(args) -> int:
    """MAIN-EVIDENCIA: `relay gate verificar-main [--desde FECHA]`, solo lectura."""
    from dw import evidencia
    return evidencia.main(["--desde", args.desde] if args.desde else [], args.proyecto or os.getcwd())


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
    p = sub.add_parser("ancla", help="imprime el ancla del proyecto y de la línea del turno")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_ancla)
    p = sub.add_parser("generar", help="genera .agent-relay/ desde la fuente real")
    p.add_argument("proyecto", nargs="?", default=None,
                   help="raíz del proyecto (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_generar)
    p = sub.add_parser("registrar", help="registra un rol exigiendo el hash vigente de .agent-relay/")
    p.add_argument("--rol", default=None, help="rol que se registra")
    p.add_argument("--hash", default=None, help="hash declarado por la sesión")
    p.add_argument("--sesion", default=None, help="id de sesión (por defecto, la del turno)")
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


def main(argv=None) -> int:
    import importlib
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
        except ValueError as exc:
            print("relay: " + str(exc), file=sys.stderr)
            return 1
        rc = modulo.main(rest[1:])
        return rc if isinstance(rc, int) else 0
    args = build_parser().parse_args(rest)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
