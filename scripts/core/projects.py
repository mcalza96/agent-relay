#!/usr/bin/env python3
"""Registro único de proyectos para el fondo único (FONDO-UNICO fase 1).

Un job de launchd por máquina (`cl.jitdata.relay.fondo`) barre todos los
proyectos registrados, en vez de un job por proyecto. El registro vive en
`~/.agent-relay/proyectos.toml` (repo y gestión por proyecto); `relay init`
registra en vez de instalar y `instala_barrido` pasó a «registrar el
proyecto» (puerto opencode: D-42, reusa este módulo sin duplicarlo).

Solo stdlib. Todo lo que toca la máquina real (`agentes`, `ejecuta`,
`ahora`) es doble para los candados.
"""
from __future__ import annotations

import atexit
import contextlib
import datetime
import glob
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
from xml.sax.saxutils import escape

from core import paths as _paths

sys.path.insert(0, str(_paths.SCRIPTS))
import umbrales  # noqa: E402

# Directorio del registro: override solo para tests.
DIR_ENV = "AGENT_RELAY_DIR"
REGISTRO = "proyectos.toml"
ESTADO = "fondo-estado.json"

# El job único por máquina: reconcilia una vez al cargar (RunAtLoad), sin
# intervalo; lo demás lo dispara su evento (FONDO-A-EVENTOS parte 6).
ETIQUETA_FONDO = "cl.jitdata.relay.fondo"

# Vueltas del fondo sin barrer un proyecto registrado antes de salir en
# `check` (candado fase 1). Detección nueva, no cadencia: no cambia ni el
# intervalo del barrido ni el del reap ni el tope de trabajo pesado.
N_SIN_BARRIDO = 3


_TEMP_CASA: str | None = None


def _casa_home() -> str:
    """`~/.agent-relay` según el HOME vigente (la suite lo parchea)."""
    return os.path.expanduser("~/.agent-relay")


def _casa_real() -> str:
    """El registro del usuario real: pwd, no el HOME que parchea la suite."""
    try:
        import pwd
        raiz = pwd.getpwuid(os.getuid()).pw_dir
    except (ImportError, KeyError, OSError):
        raiz = os.environ.get("USERPROFILE", "")  # Windows: la suite no lo toca
    return os.path.join(raiz, ".agent-relay") if raiz else ""


def _mismo_registro(a: str, b: str) -> bool:
    """¿Dos rutas resuelven al mismo registro? Sin usuario conocido, no."""
    return bool(a and b) and os.path.realpath(a) == os.path.realpath(b)


def _casa_temporal() -> str:
    """Temporal del proceso, creado una vez y borrado al salir."""
    global _TEMP_CASA
    if _TEMP_CASA is None:
        _TEMP_CASA = tempfile.mkdtemp(prefix="agent-relay-suite-")
        atexit.register(shutil.rmtree, _TEMP_CASA, True)
    return _TEMP_CASA


def base(casa: str | None = None) -> str:
    """`~/.agent-relay` (o `AGENT_RELAY_DIR`, solo tests).

    Bajo suite el registro del usuario real está prohibido: sin override se
    usa el temporal del proceso; con override que resuelva a él, fail-closed.
    Fuera de suite la resolución es la de siempre.
    """
    import gestion  # perezoso: gestion no importa proyectos al cargar
    if casa is None:
        casa = os.environ.get(DIR_ENV)
        if not casa:
            casa = _casa_home()
            if gestion.en_suite() and (not _casa_real()
                                       or _mismo_registro(casa, _casa_real())):
                casa = _casa_temporal()
    if gestion.en_suite() and _mismo_registro(casa, _casa_real()):
        raise RuntimeError(
            f"registro del usuario real bajo suite: {casa}; usa AGENT_RELAY_DIR "
            "o un HOME temporal (tests/__init__.py)")
    return casa


def es_copia_de_skill(ruta) -> bool:
    """¿`ruta` es la skill instalada o un snapshot del gate? Nunca lanza.

    Compara realpath en los dos lados: `~/.agents/skills/...` es un symlink y
    los snapshots viven bajo `base()/skill` (skill_al_dia.instantanea).
    """
    try:
        objetivo = os.path.realpath(os.path.abspath(str(ruta)))
        skill = os.path.realpath(str(_paths.skill_dir()))
        if objetivo == skill:
            return True
        snapshots = os.path.realpath(os.path.join(base(), "skill"))
        return os.path.commonpath([objetivo, snapshots]) == snapshots
    except Exception:  # realpath, commonpath, base(): ninguno puede tumbar el encolado
        return False


def texto_no_aplicacion(project, origen: str = "") -> str:
    """Un solo texto para el rechazo: nombra la causa y cómo encolar bien."""
    texto = (f"el repo resuelto ({project}) es la skill instalada o un snapshot suyo, "
             "no la aplicación; encola desde el checkout de la aplicación o con "
             "--repo <checkout de la aplicación>")
    return f"{texto} ({origen})" if origen else texto


def ruta(casa: str | None = None) -> str:
    return os.path.join(base(casa), REGISTRO)


def ruta_estado(casa: str | None = None) -> str:
    return os.path.join(base(casa), ESTADO)


def _es_temporal(ruta: str) -> bool:
    """¿Vive `ruta` en el temporal del sistema (carpeta de tests)?

    Los temporales de `tempfile` y los de `/tmp` son los que la suite crea y
    olvida; son exactamente los que inchaban el registro real (REGISTRO-SIN-
    TEMPORALES). Se compara por realpath para no confundir `/tmp` con su
    destino real en macOS (`/private/tmp`).
    """
    real = os.path.realpath(os.path.abspath(ruta))
    temporales = {os.path.realpath(tempfile.gettempdir()),
                  os.path.realpath("/tmp")}
    for temporal in temporales:
        try:
            if os.path.commonpath([real, temporal]) == temporal:
                return True
        except ValueError:
            continue
    return False


def _es_registro_real(casa: str | None = None) -> bool:
    """¿Apunta `casa` al registro del HOME vigente (el que simulan los tests)?"""
    destino = os.path.realpath(os.path.dirname(ruta(casa)))
    return destino == os.path.realpath(_casa_home())


def _secciones(casa: str | None = None) -> tuple[dict, set]:
    """(proyectos, gestiones pausadas) del registro. Un solo lector del toml."""
    try:
        with open(ruta(casa), encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return {}, set()
    proyectos: dict = {}
    pausadas: set = set()
    actual: dict | None = None
    seccion = ""
    for linea in texto.splitlines():
        s = linea.strip()
        if s in ("[[proyecto]]", "[[pausado]]"):
            actual = {}
            seccion = s
            continue
        if s.startswith("[[") and s.endswith("]]"):
            actual, seccion = None, ""
            continue
        if actual is None or "=" not in s or s.startswith("#"):
            continue
        clave, _, valor = s.partition("=")
        valor = valor.strip().strip("\"'")
        if clave.strip() in ("repo", "gestion") and valor:
            actual[clave.strip()] = valor
        if seccion == "[[proyecto]]" and set(actual) == {"repo", "gestion"}:
            proyectos[os.path.abspath(actual["repo"])] = dict(actual)
            actual = {}
        elif seccion == "[[pausado]]" and "gestion" in actual:
            pausadas.add(os.path.abspath(actual["gestion"]))
            actual = {}
    if actual and seccion == "[[proyecto]]" and set(actual) == {"repo", "gestion"}:
        proyectos.setdefault(os.path.abspath(actual["repo"]), dict(actual))
    elif actual and seccion == "[[pausado]]" and "gestion" in actual:
        pausadas.add(os.path.abspath(actual["gestion"]))
    return proyectos, pausadas


def leer(casa: str | None = None) -> dict:
    """{repo_abs: {"repo": ..., "gestion": ...}} del registro, o {}."""
    return _secciones(casa)[0]


def pausados(casa: str | None = None) -> set:
    """Gestiones `[[pausado]]`: el fondo no las barre y `check` no las lista."""
    return _secciones(casa)[1]


def _gestion_de(repo: str) -> str:
    try:
        import gestion
        return os.path.abspath(gestion.raiz_gestion(repo))
    except Exception:
        return ""


def registrar(repo: str, gestion: str | None = None,
              casa: str | None = None) -> str:
    """Registra el proyecto (idempotente) y devuelve su repo absoluto.

    Sin gestión explícita se resuelve la que el repo declara; si no
    declara ninguna, el registro queda pendiente de ella pero el repo
    igual entra (el fondo lo salta con una línea hasta que declare).
    El registro real no acepta carpetas temporales: `relay init` desde un
    test no deja entradas. Un `casa` explícito (doble de los candados) sí.
    """
    repo = os.path.realpath(os.path.abspath(repo))
    if gestion is None:
        gestion = _gestion_de(repo)
    else:
        gestion = os.path.realpath(os.path.abspath(gestion))
    if _es_registro_real(casa) and (_es_temporal(repo) or _es_temporal(gestion)):
        return repo
    regs = leer(casa)
    regs[repo] = {"repo": repo, "gestion": gestion}
    destino = ruta(casa)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    with open(destino, "w", encoding="utf-8") as f:
        f.write("# generado por relay init / instala_barrido (FONDO-UNICO)\n")
        for r in sorted(regs):
            g = regs[r].get("gestion", "")
            f.write(f'[[proyecto]]\nrepo = "{r}"\ngestion = "{g}"\n')
    return repo


def quitar(repo: str, casa: str | None = None) -> bool:
    """Saca el proyecto del registro. True si estaba."""
    repo = os.path.realpath(os.path.abspath(repo))
    regs = leer(casa)
    if repo not in regs:
        return False
    del regs[repo]
    destino = ruta(casa)
    with open(destino, "w", encoding="utf-8") as f:
        f.write("# generado por relay init / instala_barrido (FONDO-UNICO)\n")
        for r in sorted(regs):
            g = regs[r].get("gestion", "")
            f.write(f'[[proyecto]]\nrepo = "{r}"\ngestion = "{g}"\n')
    return True


def lista(casa: str | None = None) -> list:
    """Proyectos registrados, ordenados por repo."""
    return [regs for _, regs in sorted(leer(casa).items())]


def gestiones(casa: str | None = None) -> list:
    """Gestiones de los proyectos registrados (reales, sin duplicar).

    El fondo drena la cola del gate de cada gestion registrada; la gestion es
    la del registro, no se deduce del repo. Best-effort: una gestion que no
    existe se salta sin ruido (no hay cola que drenar ahi). En el registro
    real se saltan las entradas cuyo repo es temporal (las que deja la
    suite): no deben repartir el cupo del lanzador. El temporal se mira en
    el repo, no en la gestion: la gestion viva del worktree del gate tambien
    vive bajo TMPDIR y si se filtrara por su ruta se perderia del cupo.
    """
    real = _es_registro_real(casa)
    vistas = set()
    for entry in lista(casa):
        gestion = entry.get("gestion")
        if not gestion or not os.path.isdir(gestion):
            continue
        if real and _es_temporal(entry.get("repo", "")):
            continue
        vistas.add(os.path.realpath(gestion))
    return sorted(vistas)


def _repo_de(gestion: str, raiz: str) -> str:
    """Repo que declara `gestion` en su `.scrum.toml`, o la propia gestion."""
    import gestion as g
    for config in sorted(glob.glob(os.path.join(raiz, "*", ".scrum.toml"))):
        repo = os.path.dirname(config)
        declarada = g._from_file(repo)
        if (declarada and os.path.realpath(os.path.join(repo, declarada))
                == os.path.realpath(gestion)):
            return os.path.realpath(repo)
    return gestion


def sin_registro(root: str, hoy=None, raiz: str | None = None,
                 casa: str | None = None) -> list[str]:
    """Gestiones de la maquina con correo viejo sin leer y sin registrar.

    Descubre por `.sesiones/carga.jsonl`, el dato que el plugin ya escribe en
    cada gestion que toca: no agrega lista nueva. `root` es un buzón
    `<gestion>/inbox` y `raiz` (su directorio padre) es doble para candados.
    Omite registradas y `[[pausado]]`. Solo lee: no registra nada.
    """
    import inbox
    hoy = hoy or datetime.datetime.now().astimezone()
    raiz = raiz or os.path.dirname(os.path.dirname(os.path.abspath(root)))
    registradas = {os.path.realpath(e.get("gestion", "")) for e in lista(casa)}
    excluidas = registradas | {os.path.realpath(p) for p in pausados(casa)}
    flags = []
    for ruta in sorted(glob.glob(os.path.join(raiz, "*", ".sesiones", "carga.jsonl"))):
        gestion = os.path.dirname(os.path.dirname(ruta))
        if os.path.realpath(gestion) in excluidas:
            continue
        buzon = os.path.join(gestion, "inbox")
        if not os.path.isdir(buzon):
            continue
        viejo = None
        for pm in inbox.mailboxes(buzon):
            for m in inbox.messages(buzon, pm):
                if not m.unread:
                    continue
                horas = inbox.age_hours(m.sent, hoy)
                if horas is not None and horas * 60 > umbrales.LINEA_QUIETA_MIN:
                    viejo = horas if viejo is None else max(viejo, horas)
        if viejo is None:
            continue
        repo = _repo_de(gestion, raiz)
        flags.append(
            f"sin registro: {gestion}: correo sin leer hace {viejo:.0f} h; "
            f'[[proyecto]] repo = "{repo}" gestion = "{gestion}"')
    return flags


def path_launchd(path: str | None = None) -> str:
    """PATH de los jobs de launchd: el de quien instala, sin entradas muertas.

    Único punto de armado. `path` es doble para los candados (y para el plist
    legacy curado): pasado explícitamente se usa tal cual; sin él se lee
    `os.environ["PATH"]` y se descartan las entradas que no existen.
    """
    if path is not None:
        return path
    return os.pathsep.join(
        entry for entry in os.environ.get("PATH", "").split(os.pathsep)
        if entry and os.path.isdir(entry))


def bloque_path(path: str | None = None, entorno: dict | None = None) -> str:
    """Bloque `EnvironmentVariables` del plist. Único `<key>PATH</key>` del árbol.

    `entorno` son las variables del plist anterior (p. ej. SCRUM_SELF_HOSTED):
    se conservan; PATH se rearma con el de quien instala (FONDO-PATH).
    """
    conservadas = "".join(
        f"\t\t<key>{escape(str(clave))}</key>\n"
        f"\t\t<string>{escape(str(valor))}</string>\n"
        for clave, valor in sorted((entorno or {}).items()) if clave != "PATH")
    return ("\t<key>EnvironmentVariables</key>\n"
            "\t<dict>\n"
            "\t\t<key>PATH</key>\n"
            f"\t\t<string>{path_launchd(path)}</string>\n"
            + conservadas +
            "\t</dict>")


def aviso_path_incompleto(path: str | None = None) -> str:
    """Una línea si al instalador le falta node o git; '' si están los dos."""
    effective = path_launchd(path)
    faltan = [nombre for nombre in ("node", "git")
              if shutil.which(nombre, path=effective) is None]
    if not faltan:
        return ""
    return ("aviso: PATH del instalador sin " + " ni ".join(faltan)
            + "; los gates del fondo pueden fallar sin causa en el codigo")


def texto_plist_fondo(python: str | None = None, relay_py: str | None = None,
                      casa: str | None = None, entorno: dict | None = None,
                      path: str | None = None, barrido_py: str | None = None) -> str:
    """Texto del plist del job único: `relay.py barrido --fondo` al cargar.

    ESTRUCTURA-ENTRADAS-RELAY: el fondo ejecuta la entrada fija (`relay.py`),
    nunca el puente `barrido.py` por su ruta; el comando no se traduce.
    `barrido_py` se acepta solo como alias histórico del parámetro (los
    llamadores que lo pasan no cambian); su valor se ignora.

    Puro (sin escribir ni cargar nada). `casa` y `entorno` son dobles para
    los candados; `entorno` conserva las variables del plist anterior. `path`
    se usa tal cual (FONDO-PLIST-AL-DIA): al reconciliar viene del plist
    instalado, así el texto es estable venga de donde venga la llamada.
    """
    casa = casa or os.path.expanduser("~")
    relay_py = relay_py or os.path.abspath(
        os.path.join(str(_paths.SCRIPTS), "relay.py"))
    python = python or sys.executable
    bloque = bloque_path(path, entorno=entorno)
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
{bloque}
\t<key>Label</key>
\t<string>{ETIQUETA_FONDO}</string>
\t<key>ProgramArguments</key>
\t<array>
\t\t<string>{python}</string>
\t\t<string>{relay_py}</string>
\t\t<string>barrido</string>
\t\t<string>--fondo</string>
\t</array>
\t<key>RunAtLoad</key>
\t<true/>
\t<key>StandardErrorPath</key>
\t<string>{casa}/Library/Logs/relay-fondo.log</string>
\t<key>StandardOutPath</key>
\t<string>{casa}/Library/Logs/relay-fondo.log</string>
\t<key>WorkingDirectory</key>
\t<string>{os.path.join(casa, ".agent-relay")}</string>
</dict>
</plist>
"""


def _entorno_plist_anterior(destino: str) -> dict:
    """Variables del plist anterior; {} si no hay plist o no se puede leer."""
    try:
        with open(destino, "rb") as f:
            datos = plistlib.load(f)
    except Exception:
        return {}
    if not isinstance(datos, dict):
        return {}
    entorno = datos.get("EnvironmentVariables")
    return dict(entorno) if isinstance(entorno, dict) else {}


def _exige_barrido_de_skill(agentes: str) -> None:
    """Fail-closed: el plist real solo puede apuntar al barrido de la skill.

    Un `agentes` distinto del `~/Library/LaunchAgents` es un doble: no se
    escribe el plist real y se respeta. Si es el real, `barrido.py` debe vivir
    dentro de la skill instalada (la ruta canónica de `install.py`), nunca en
    un worktree, un test o un checkout de desarrollo.
    """
    real = os.path.realpath(os.path.expanduser("~/Library/LaunchAgents"))
    if os.path.realpath(agentes) != real:
        return
    relay_py = os.path.realpath(os.path.abspath(
        os.path.join(str(_paths.SCRIPTS), "relay.py")))
    import install
    skill = os.path.realpath(str(install.skill_dir()))
    try:
        dentro = os.path.commonpath([relay_py, skill]) == skill
    except ValueError:
        dentro = False
    if not dentro:
        raise ValueError(
            "fondo: rechazada la instalación del plist real "
            f"{os.path.join(agentes, ETIQUETA_FONDO + '.plist')}: "
            f"relay.py={relay_py} está fuera de la skill {skill}")


def instala_fondo(agentes: str | None = None, ejecuta=None,
                  casa: str | None = None, path: str | None = None) -> str:
    """Escribe el plist del job único y lo recarga con launchd.

    Siempre reescribe y hace `unload` + `load` (FONDO-PLIST-AL-DIA): un
    `proyectos.py instalar` explícito forcejea la recarga. `agentes` y
    `ejecuta` son dobles para los candados. Devuelve el destino del plist
    único. Con el `agentes` real, falla cerrado si el barrido no sale de la
    skill instalada; conserva las EnvironmentVariables del plist anterior.
    `path` se usa tal cual; sin él se rearma con el de quien instala
    (FONDO-PATH). La migración legacy ya no vive aquí (P3).
    """
    if ejecuta is None:
        def ejecuta(argv):
            subprocess.run(argv, check=True)
    if agentes is None:
        agentes = os.path.expanduser("~/Library/LaunchAgents")
    _exige_barrido_de_skill(agentes)
    aviso = aviso_path_incompleto(path=path)
    if aviso:
        print(aviso, file=sys.stderr)
    os.makedirs(agentes, exist_ok=True)
    destino = os.path.join(agentes, ETIQUETA_FONDO + ".plist")
    entorno = _entorno_plist_anterior(destino)
    with open(destino, "w", encoding="utf-8") as f:
        f.write(texto_plist_fondo(casa=casa, entorno=entorno, path=path))
    try:
        # El job puede venir ya cargado: la descarga previa lo deja idempotente.
        ejecuta(["launchctl", "unload", "-w", destino])
    except Exception:
        pass
    ejecuta(["launchctl", "load", "-w", destino])
    return destino


def reconciliar_fondo(agentes: str | None = None, ejecuta=None,
                      casa: str | None = None) -> str:
    """Deja el plist instalado igual al que genera esta skill, sin recargar de más.

    Compara el archivo instalado contra el texto generado con el MISMO python
    (`ProgramArguments[0]`) y el MISMO PATH y entorno del plist instalado: un
    proceso con otro `sys.executable` o otro PATH no ve un falso drift
    (FONDO-PATH). Si son iguales devuelve «al día» sin escribir ni llamar a
    `ejecuta`. Si difieren o no hay plist, llama a `instala_fondo` (con su
    fail-closed intacto) conservando el PATH instalado y devuelve
    «reinstalado». `agentes`, `ejecuta` y `casa` son dobles para los candados.
    """
    if agentes is None:
        agentes = os.path.expanduser("~/Library/LaunchAgents")
    destino = os.path.join(agentes, ETIQUETA_FONDO + ".plist")
    datos = None
    instalado = ""
    path_instalado = None
    try:
        with open(destino, "rb") as f:
            datos = plistlib.load(f)
        with open(destino, encoding="utf-8") as f:
            instalado = f.read()
    except Exception:
        datos = None
    if isinstance(datos, dict):
        argv = datos.get("ProgramArguments")
        entorno = datos.get("EnvironmentVariables")
        if (isinstance(argv, list) and argv and isinstance(argv[0], str)
                and isinstance(entorno, dict) and isinstance(entorno.get("PATH"), str)):
            path_instalado = entorno["PATH"]
            generado = texto_plist_fondo(python=argv[0], casa=casa,
                                         entorno=entorno, path=path_instalado)
            if generado == instalado:
                return "al día"
    instala_fondo(agentes=agentes, ejecuta=ejecuta, casa=casa, path=path_instalado)
    return "reinstalado"


ESPERA_PADRE_PASO_S = 0.2
ESPERA_PADRE_REINTENTOS = 600  # 120 s de tope para no colgar si la pasada es larga


def _padre_fondo(pid: int) -> bool:
    """True si `pid` es una pasada del fondo (plist viejo o con relay)."""
    try:
        salida = subprocess.run(["ps", "-p", str(pid), "-o", "command="],
                                capture_output=True, text=True, timeout=5)
    except Exception:
        return False
    if salida.returncode != 0 or "--fondo" not in salida.stdout:
        return False
    return ("barrido.py" in salida.stdout
            or ("relay.py" in salida.stdout and "barrido" in salida.stdout))


def _vivo(pid: int) -> bool:
    import pid_vivo  # noqa: E402
    return pid_vivo.pid_vivo(pid)


def esperar_padre_fondo(pid=None, padre=None, vivo=None, dormir=None,
                        reintentos=None) -> bool:
    """Si el padre es el job del fondo, espera a que termine su pasada.

    El reconciliador es desacoplado, pero un `unload` del job le mandaría
    SIGTERM al padre a mitad de barrido. Esperar al padre evita cortar esa
    pasada (pregunta 1 del ticket). Los parámetros son dobles para los
    candados; devuelve si el padre era el fondo, aún tras el tope.
    """
    if pid is None:
        pid = os.getppid()
    if padre is None:
        padre = _padre_fondo
    if not padre(pid):
        return False
    if vivo is None:
        vivo = _vivo
    if dormir is None:
        dormir = time.sleep
    if reintentos is None:
        reintentos = ESPERA_PADRE_REINTENTOS
    for _ in range(reintentos):
        if not vivo(pid):
            break
        dormir(ESPERA_PADRE_PASO_S)
    return True


def instalar_para(repo: str, agentes: str | None = None, ejecuta=None,
                  casa: str | None = None) -> str:
    """«Registrar el proyecto»: registra e instala el job único.

    Es lo que `instala_barrido` (puerto opencode) hace desde fase 1.
    """
    registrar(repo, casa=casa)
    return instala_fondo(agentes=agentes, ejecuta=ejecuta, casa=casa)


def _leer_estado(casa: str | None = None) -> dict:
    try:
        with open(ruta_estado(casa), encoding="utf-8") as f:
            datos = json.load(f)
        if isinstance(datos, dict):
            return datos
    except (OSError, ValueError):
        pass
    return {}


def _guardar_estado(datos: dict, casa: str | None = None) -> None:
    destino = ruta_estado(casa)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(datos, f, ensure_ascii=False, sort_keys=True)
    os.replace(tmp, destino)


def marcar(repo: str, turno: int | None = None,
           ahora: float | None = None, casa: str | None = None) -> dict:
    """Anota la última vuelta del fondo que barrió el proyecto."""
    repo = os.path.realpath(os.path.abspath(repo))
    datos = _leer_estado(casa)
    if turno is None:
        turno = int(datos.get("turno", 0))
    projs = datos.get("proyectos")
    if not isinstance(projs, dict):
        projs = datos["proyectos"] = {}
    projs[repo] = {"turno": turno,
                   "ts": ahora if ahora is not None else time.time()}
    _guardar_estado(datos, casa)
    return projs[repo]


def turno_actual(casa: str | None = None) -> int:
    datos = _leer_estado(casa)
    try:
        return int(datos.get("turno", 0))
    except (TypeError, ValueError):
        return 0


def avanzar_turno(casa: str | None = None) -> int:
    """Suma una vuelta del fondo y la guarda. Devuelve la vuelta nueva."""
    datos = _leer_estado(casa)
    turno = turno_actual(casa) + 1
    datos["turno"] = turno
    if not isinstance(datos.get("proyectos"), dict):
        datos["proyectos"] = {}
    _guardar_estado(datos, casa)
    return turno


def sin_barrido(registrados=None, turno: int | None = None,
                n: int = N_SIN_BARRIDO, casa: str | None = None) -> list:
    """Repos registrados sin barrido en más de `n` vueltas (candado fase 1)."""
    if registrados is None:
        registrados = [e["repo"] for e in lista(casa)]
    if turno is None:
        turno = turno_actual(casa)
    datos = _leer_estado(casa)
    projs = datos.get("proyectos") if isinstance(datos.get("proyectos"), dict) else {}
    out = []
    for repo in registrados:
        repo = os.path.realpath(os.path.abspath(repo))
        marca = projs.get(repo) or {}
        try:
            ultima = int(marca.get("turno", 0))
        except (TypeError, ValueError):
            ultima = 0
        if turno - ultima > n:
            out.append(repo)
    return sorted(out)


def suelto(modulo: str, *args: str, lanzar=None) -> None:
    """FONDO-A-EVENTOS: todo evento entra por la primitiva (`asegurar`), que
    incrementa la generación y lanza solo si el consumidor está libre."""
    import consumidor
    import relay  # el evento lanza el relay instalado, nunca el de un worktree de dev
    raiz = consumidor.raiz_absoluta(args[0])
    args = (raiz, *args[1:]) if raiz is not None else args
    # El lanzador conserva su candado en su directorio; el evento mira ese mismo.
    candado = None
    if modulo == "lanzar" and raiz is not None:
        from core.paths import TICK_LOCK, queue_dir
        candado = os.path.join(queue_dir(raiz), TICK_LOCK)
    argv = relay.invoca_consumidor(modulo, *args)
    if argv is None:
        if raiz is not None:
            consumidor._linea(consumidor.ruta(raiz, modulo, "log"),
                              "negado: sin relay instalado")
        return
    consumidor.asegurar(modulo, raiz, argv,
                        popen=lanzar, ruta_candado=candado)


def jobs_cargados(ejecuta=None) -> list:
    """Etiquetas en `launchctl list` (doble `ejecuta` para los candados)."""
    if ejecuta is None:
        def ejecuta(argv):
            return subprocess.run(argv, capture_output=True, text=True).stdout
    try:
        salida = ejecuta(["launchctl", "list"])
    except Exception:
        return []
    etiquetas = []
    for linea in str(salida or "").splitlines():
        partes = linea.split()
        if len(partes) < 3 or partes[0] == "PID":
            continue
        etiquetas.append(partes[-1])
    return etiquetas


def es_fondo_o_legado(etiqueta: str) -> bool:
    """El job único o un job por proyecto (los que salen en fase 1)."""
    return etiqueta == ETIQUETA_FONDO or (
        etiqueta.startswith("cl.jitdata.") and etiqueta.endswith(".sweep"))


def duplicado(etiquetas=None, ejecuta=None) -> bool:
    """Rojo fase 1: dos jobs de fondo cargados a la vez.

    Más de un job de barrido (el único + cualquier legacy por proyecto,
    o dos legacy) cargado es rojo: barren lo mismo dos veces.
    """
    if etiquetas is None:
        etiquetas = jobs_cargados(ejecuta=ejecuta)
    vistos = {e for e in etiquetas if es_fondo_o_legado(e)}
    return len(vistos) > 1


def revisar_fondo(registrados=None, turno: int | None = None,
                  n: int = N_SIN_BARRIDO, etiquetas=None, ejecuta=None,
                  casa: str | None = None) -> tuple:
    """(lineas, flags) para `check`: lo que el fondo único debe avisar.

    Hook de una línea para `inbox check` (lo integra claude: este ticket
    no toca inbox.py): proyecto registrado sin barrido en N vueltas y
    jobs de fondo duplicados. Puro con dobles, sin escribir nada.
    """
    lineas, flags = [], []
    for repo in sin_barrido(registrados, turno, n, casa):
        flags.append(f"fondo: {repo} registrado sin barrido en mas de "
                     f"{n} vueltas")
    if etiquetas is None and ejecuta is None:
        etiquetas = jobs_cargados()
    elif etiquetas is None:
        etiquetas = jobs_cargados(ejecuta=ejecuta)
    dobles = sorted({e for e in etiquetas if es_fondo_o_legado(e)})
    if len(dobles) > 1:
        flags.append("fondo duplicado: dos jobs de fondo cargados a la vez "
                     f"({', '.join(dobles)})")
    if not flags:
        lineas.append("fondo: un job, todos los registrados barridos")
    return lineas, flags


def main(argv: list[str] | None = None) -> int:
    import argparse
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("registrar", help="registra el proyecto para el fondo unico")
    r.add_argument("repo")
    r.add_argument("--gestion", default=None)
    l = sub.add_parser("lista", help="proyectos registrados")
    q = sub.add_parser("quitar", help="saca el proyecto del registro")
    q.add_argument("repo")
    f = sub.add_parser("instalar", help="instala el job unico por maquina")
    c = sub.add_parser("reconciliar",
                       help="reconcilia el plist instalado con esta skill")
    args = ap.parse_args(argv)
    if args.cmd == "registrar":
        print(registrar(args.repo, args.gestion))
    elif args.cmd == "lista":
        for e in lista():
            print(f"{e['repo']} {e.get('gestion', '')}".rstrip())
    elif args.cmd == "quitar":
        print("quitado" if quitar(args.repo) else "no estaba registrado")
    elif args.cmd == "instalar":
        print(instala_fondo())
    elif args.cmd == "reconciliar":
        # Si lo lanza el job del fondo, no cortes su pasada con el `unload`.
        esperar_padre_fondo()
        print(reconciliar_fondo())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
