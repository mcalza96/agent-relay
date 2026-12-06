"""JUnit mínimo para los gates falsos de los tests (JUNIT-OBLIGATORIO, enmienda 3).

Un solo punto para los fixtures que antes simulaban un gate sin `junit`: declaran
la capacidad en su `.scrum.toml` y el gate falso escribe este XML en su directorio
de corrida mediante `comando()`. Ningún aserto del test depende de este XML: solo
sirve para que el contrato del gate se cumpla.
"""
from __future__ import annotations

import argparse
import shlex
import sys
from pathlib import Path

RUTA = "reports/junit.xml"
XML = ('<?xml version="1.0"?><testsuite tests="1" failures="0" errors="0" skipped="0">'
       '<testcase classname="gate_falso" name="ok" time="0.001"/></testsuite>\n')
SCRIPT = str(Path(__file__).resolve())


def escribir(raiz: str | Path = ".", ruta: str = RUTA) -> Path:
    """Escribe el JUnit mínimo bajo `raiz`; la ruta es relativa al gate."""
    destino = Path(raiz) / ruta
    destino.parent.mkdir(parents=True, exist_ok=True)
    destino.write_text(XML, encoding="utf-8")
    return destino


def resumen() -> dict:
    """El resumen que el lector JUnit de `relay gate` daría para este XML, para gates doblados."""
    return {"tests": 1, "fallos": 0, "fallidos": 0, "errores": 0, "saltados": 0,
            "nombres": [], "flaky": 0, "lentos": []}


def comando(ruta: str = RUTA) -> str:
    """Fragmento para el gate falso: emite el JUnit en el cwd de la corrida."""
    return f"python3 {shlex.quote(SCRIPT)} --salida {shlex.quote(ruta)}"


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(prog="_junit_falso")
    parser.add_argument("--salida", default=RUTA, help="ruta relativa del XML")
    args = parser.parse_args(list(sys.argv[1:] if argv is None else argv))
    escribir(".", args.salida)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
