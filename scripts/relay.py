#!/usr/bin/env python3
"""CLI `relay`: entrada única a los comandos Python del proyecto (meta A).

Solo stdlib. Alcance mínimo del plan piloto (0C): `relay init` instala
los puntos de entrada y recursos en un repo nuevo. Sin Nuitka, sin CI,
sin Windows (meta B). Reusa `install.install` sin modificarlo y sin
depender de P1/`portable.py`.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from install import install as instalar

__version__ = "0.1.0"


def cmd_init(args) -> int:
    project = Path(args.project).resolve() if args.project else Path.cwd()
    errors = instalar(project)
    if errors:
        print("Entradas ausentes o replicadas: " + ", ".join(errors), file=sys.stderr)
        return 1
    print("OK: entradas canónicas instaladas")
    return 0


def build_parser():
    import argparse
    ap = argparse.ArgumentParser(prog="relay", description=__doc__)
    ap.add_argument("--version", action="version", version=f"%(prog)s {__version__}")
    sub = ap.add_subparsers(dest="command", metavar="comando", required=True)
    p = sub.add_parser("init", help="instala las entradas y recursos en un repo nuevo")
    p.add_argument("project", nargs="?", default=None,
                   help="ruta del repo (por defecto, el directorio actual)")
    p.set_defaults(func=cmd_init)
    return ap


def main(argv=None) -> int:
    args = build_parser().parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
