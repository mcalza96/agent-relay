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
import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

from core import paths as _paths

# The motor and the install run without a session; a required session
# record would refuse them.
SIN_REGISTRO = True

sys.path.insert(0, str(_paths.SCRIPTS))

# Directorio del registro: override solo para tests.
DIR_ENV = "AGENT_RELAY_DIR"
REGISTRO = "proyectos.toml"
ESTADO = "fondo-estado.json"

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
    import core.config as gestion  # perezoso: gestion no importa proyectos al cargar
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
        import core.config as gestion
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


def repo_de(gestion: str, raiz: str) -> str:
    """Repo que declara `gestion` en su config (`.agent-relay/` o legacy), o la propia gestion."""
    import core.config as g
    repos = sorted({os.path.dirname(os.path.dirname(c)) if os.sep + ".agent-relay" + os.sep in c
                    else os.path.dirname(c)
                    for n in g.NOMBRES for c in glob.glob(os.path.join(raiz, "*", n))})
    for repo in repos:
        declarada = g._from_file(repo)
        if (declarada and os.path.realpath(os.path.join(repo, declarada))
                == os.path.realpath(gestion)):
            return os.path.realpath(repo)
    return gestion


# Nombre viejo usado por otros módulos: el mismo objeto, no una segunda copia.
_repo_de = repo_de


def instalar_para(repo: str, agentes: str | None = None, ejecuta=None,
                  casa: str | None = None) -> str:
    """Register the project and install the per-machine motor job.

    RETIRE-FONDO: the launchd job is the native motor (`relay motor instalar
    --retirar-fondo`, RUST-53A); it also retires a leftover fondo plist.
    `agentes` is kept for callers; the motor plist path is the binary's.
    """
    registrar(repo, casa=casa)
    argv = [sys.executable, str(_paths.ruta_vieja("relay")), "motor", "instalar",
            "--retirar-fondo"]
    if ejecuta is not None:
        return str(ejecuta(argv))
    salida = subprocess.run(argv, capture_output=True, text=True)
    return (salida.stdout + salida.stderr).strip()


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


def suelto(modulo: str, *args: str, lanzar=None) -> None:
    """FONDO-A-EVENTOS: todo evento entra por la primitiva (`asegurar`), que
    incrementa la generación y lanza solo si el consumidor está libre."""
    import core.consumer as consumidor
    raiz = consumidor.raiz_absoluta(args[0])
    args = (raiz, *args[1:]) if raiz is not None else args
    # El lanzador conserva su candado en su directorio; el evento mira ese mismo.
    candado = None
    if modulo == "lanzar" and raiz is not None:
        from core.paths import TICK_LOCK, queue_dir
        candado = os.path.join(queue_dir(raiz), TICK_LOCK)
    argv = consumidor.invoca_consumidor(modulo, *args)
    if argv is None:
        if raiz is not None:
            consumidor._linea(consumidor.ruta(raiz, modulo, "log"),
                              "negado: sin relay instalado")
        return
    consumidor.asegurar(modulo, raiz, argv,
                        popen=lanzar, ruta_candado=candado)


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
    args = ap.parse_args(argv)
    if args.cmd == "registrar":
        print(registrar(args.repo, args.gestion))
    elif args.cmd == "lista":
        for e in lista():
            print(f"{e['repo']} {e.get('gestion', '')}".rstrip())
    elif args.cmd == "quitar":
        print("quitado" if quitar(args.repo) else "no estaba registrado")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
