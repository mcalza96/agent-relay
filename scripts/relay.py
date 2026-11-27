#!/usr/bin/env python3
"""CLI `relay`: entrada única a los comandos Python del proyecto (meta A).

Solo stdlib. Delega en el `main()` existente de cada módulo de `scripts/` que
lo define (descubrimiento por AST, sin tabla a mano: agregar un script con
`main` no exige tocar este archivo). `relay init` instala los puntos de
entrada y recursos en un repo nuevo (reusa `install.install` sin modificarlo).
Sin Nuitka, sin CI, sin Windows (meta B).
"""
import ast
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
PROPIOS = ("init", "ancla")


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

sys.path.insert(0, str(Path(__file__).resolve().parent))
from install import install as instalar
import roles
import skill_al_dia

__version__ = "0.1.0"


def ruta() -> Path:
    """Ruta canónica a este relay (punto único de construcción)."""
    return Path(__file__).resolve()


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


def _declara_main(texto):
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return False
    return any(isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef))
               and nodo.name == "main" for nodo in arbol.body)


def _fuentes():
    """Pares (nombre, texto) de cada .py junto a este relay.

    En el checkout son archivos junto a relay.py; dentro del zipapp el
    padre es el propio relay.pyz (un archivo, no un directorio) y el
    glob da vacío, así que se leen del zip. Sin tabla a mano: el AST
    decide qué tiene main(), igual en ambos casos.
    """
    base = ruta().parent
    if base.is_dir():
        for path in sorted(base.glob("*.py")):
            try:
                texto = path.read_text(encoding="utf-8")
            except OSError:
                continue
            yield path.stem, texto
        return
    pyz = _pyz()
    if pyz is not None:
        with zipfile.ZipFile(str(pyz)) as z:
            for nombre in sorted(z.namelist()):
                if "/" in nombre or not nombre.endswith(".py"):
                    continue
                try:
                    texto = z.read(nombre).decode("utf-8")
                except (KeyError, UnicodeDecodeError):
                    continue
                yield nombre[:len(nombre) - len(".py")], texto


def modulos() -> dict:
    """Nombre -> módulo de `scripts/` con `main()`, sin `relay`."""
    return {nombre: nombre for nombre, texto in _fuentes()
            if nombre != "relay" and _declara_main(texto)}


def _lee_fuente(nombre):
    """Texto de un solo `.py` junto a este relay, o None si no se lee.

    Atajo del despacho: con un subcomando dado solo se lee y parsea el
    módulo pedido, no todos los vecinos. Vale en el checkout y dentro
    del zipapp. La lista completa (`_fuentes`) queda para `--help` y
    para el error de módulo inexistente.
    """
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", nombre or ""):
        return None
    if nombre == Path(__file__).stem:
        return None
    base = ruta().parent
    if base.is_dir():
        try:
            return (base / (nombre + ".py")).read_text(encoding="utf-8")
        except OSError:
            return None
    pyz = _pyz()
    if pyz is not None:
        try:
            with zipfile.ZipFile(str(pyz)) as z:
                return z.read(nombre + ".py").decode("utf-8")
        except (KeyError, UnicodeDecodeError, zipfile.BadZipFile):
            return None
    return None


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
    # Un plist por máquina: este repo entra en la lista y se reinstala, sin
    # depender de qué harness use. La suite aísla la gestión y no toca launchd.
    import gestion
    if not os.environ.get(gestion.TEST_REPO_ENV, "").strip():
        import proyectos
        proyectos.instalar_para(str(project))
    print("OK: entradas canónicas instaladas")
    return 0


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
        if texto is not None and _declara_main(texto):
            pedido = rest[0]
    if pedido is not None:
        # Capa 2 (SKILL-AL-DIA-2): verifica la skill instalada antes de
        # delegar; si se actualizó sola avisa a las sesiones (capa 3) y la
        # acción sigue. Silenciosa al día: no cambia salida ni código.
        rechazo = skill_al_dia.verificar()
        if rechazo is not None:
            print("relay: " + rechazo, file=sys.stderr)
            return 1
        rc = importlib.import_module(rest[0]).main(rest[1:])
        return rc if isinstance(rc, int) else 0
    args = build_parser().parse_args(rest)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
