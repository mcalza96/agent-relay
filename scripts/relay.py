#!/usr/bin/env python3
"""CLI `relay`: entrada única a los comandos Python del proyecto (meta A).

Solo stdlib. Delega en el `main()` existente de cada módulo de `scripts/` que
lo define (descubrimiento por AST, sin tabla a mano: agregar un script con
`main` no exige tocar este archivo). `relay init` instala los puntos de
entrada y recursos en un repo nuevo (reusa `install.install` sin modificarlo).
Sin Nuitka, sin CI, sin Windows (meta B).
"""
import ast
import shlex
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from install import install as instalar

__version__ = "0.1.0"


def ruta() -> Path:
    """Ruta canónica a este relay (punto único de construcción)."""
    return Path(__file__).resolve()


def invoca(modulo: str, *args: str) -> list:
    """argv canónico para llamar a un submódulo vía relay (punto único).

    Lo usan `lanzar.py` y `pr_watch.py`; el JS comparte `relayCmd()` en
    `adapters/lib/relay.js` con la misma forma.
    """
    return ["python3", str(ruta()), modulo, *args]


def cita(modulo: str, *args: str) -> str:
    """`invoca()` citado para shell (textos que lee un agente)."""
    return shlex.join(invoca(modulo, *args))


def _tiene_main(path: Path) -> bool:
    try:
        arbol = ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError):
        return False
    return any(isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef))
               and nodo.name == "main" for nodo in arbol.body)


def modulos() -> dict:
    """Nombre -> módulo de `scripts/` con `main()`, sin `relay`."""
    base = ruta().parent
    return {path.stem: path.stem for path in sorted(base.glob("*.py"))
            if path.name != "relay.py" and _tiene_main(path)}


def cmd_init(args) -> int:
    project = Path(args.project).resolve() if args.project else Path.cwd()
    errors = instalar(project)
    if errors:
        print("Entradas ausentes o replicadas: " + ", ".join(errors), file=sys.stderr)
        return 1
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
    for name in mods:
        q = sub.add_parser(name, help=f"delega en scripts/{name}.py",
                           add_help=False)
        q.add_argument("resto", nargs=argparse.REMAINDER,
                       help="argumentos tal cual para el main() del módulo")
    return ap


def main(argv=None) -> int:
    import importlib
    rest = sys.argv[1:] if argv is None else list(argv)
    # Despacho directo por primer token: argparse con REMAINDER no traga
    # `--help` (lo rechaza antes de delegar). Sin tabla a mano: el módulo se
    # descubre igual que en build_parser; lo desconocido cae a argparse (2).
    if rest[:1] and rest[0] not in ("-h", "--help", "--version") and rest[0] in modulos():
        rc = importlib.import_module(rest[0]).main(rest[1:])
        return rc if isinstance(rc, int) else 0
    args = build_parser().parse_args(rest)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
