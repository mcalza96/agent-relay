#!/usr/bin/env python3
"""Binario del puente: compilación explícita UNA vez por árbol, verificación aparte.

`asegurar_binario()` es el paso explícito del gate, ANTES de repartir workers:
si el binario falta o es más viejo que `crates/`, compila y lo deja fresco; si
ya está fresco, no hace nada (BINARIO-FRESCO: un `target/` viejo ya no gana por
existir). `verificar_binario()` es lo único que hace el import: `is_file`, sin
cargo. Se invoca como script desde el adapter del gate.
"""
import fcntl
import os
import shutil
import subprocess
import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from core import build_cache

REPO = Path(__file__).resolve().parents[2]
BINARIO = REPO / "target" / "debug" / "relay"
SIN_BINARIO = "sin binario relay: corre `cargo build --release` (RUST-00)"


def verificar_binario() -> Path:
    """Los workers solo verifican existencia; nunca compilan ni copian."""
    if not BINARIO.is_file():
        raise RuntimeError(SIN_BINARIO)
    return BINARIO


def _fresco(ruta: Path) -> bool:
    """El build de `ruta` sigue vigente: más nuevo que todo `crates/`."""
    try:
        mtime = ruta.stat().st_mtime
        return all(f.stat().st_mtime <= mtime
                   for f in (REPO / "crates").rglob("*") if f.is_file())
    except OSError:
        return True


def asegurar_binario() -> Path:
    """Deja `BINARIO` listo para este árbol; compila si falta o está viejo."""
    if BINARIO.is_file() and _fresco(BINARIO):
        return BINARIO
    entorno = build_cache.entorno(REPO)
    compartido = Path(entorno[build_cache.ENV])
    compartido.mkdir(parents=True, exist_ok=True)
    with open(compartido / ".relay-arbol.lock", "w") as candado:
        fcntl.flock(candado, fcntl.LOCK_EX)
        if BINARIO.is_file() and _fresco(BINARIO):
            return BINARIO
        subprocess.run(["cargo", "build", "-p", "relay-cli"], cwd=REPO,
                       env={**os.environ, **entorno},
                       capture_output=True, text=True, check=True, timeout=1200)
        salida = compartido / "debug" / "relay"
        if not salida.is_file():
            raise RuntimeError(f"cargo build no produjo {salida} (RUST-02)")
        BINARIO.parent.mkdir(parents=True, exist_ok=True)
        temporal = BINARIO.with_name(f".relay-{os.getpid()}")
        shutil.copy2(salida, temporal)
        os.replace(temporal, BINARIO)
    return BINARIO


if __name__ == "__main__":
    asegurar_binario()
