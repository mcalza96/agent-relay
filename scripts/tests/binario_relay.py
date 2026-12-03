#!/usr/bin/env python3
"""Binario del puente: compilación explícita UNA vez por árbol, verificación aparte.

RUST-22 R3 puso `asegurar_binario()` en el import de `scripts/tests/__init__.py`,
y los 4 workers del `python_parallel` importan el paquete en su bootstrap:
4 `cargo build` a la vez sobre el mismo `target/`. Aquí se separan las dos
operaciones (GATE-CPU-DOBLE):

- `verificar_binario()` es lo único que hace el import: `is_file`, sin cargo.
- `asegurar_binario()` es el paso explícito del gate, ANTES de repartir workers.
  Es idempotente por árbol: si el binario ya está, no hace nada; si falta,
  compila en la caché compartida y copia al `target/` de este árbol bajo un
  candado de archivo. `CARGO_TARGET_DIR` compartido lo decide `build_cache`.

Se puede invocar como script (`python3 scripts/tests/binario_relay.py`) desde
el adapter del gate: no importa el paquete `tests`, cuyo `__init__` reclama el
turno de la suite.
"""
import fcntl
import os
import shutil
import subprocess
import sys
from pathlib import Path

if __package__ in (None, ""):
    # Paso explícito del gate: `__file__` está bajo scripts/tests/, el paquete
    # `core` vive un nivel arriba y Python no lo pone en sys.path como script.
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


def asegurar_binario() -> Path:
    """Deja `BINARIO` listo para este árbol; compila solo si no está."""
    if BINARIO.is_file():
        return BINARIO
    entorno = build_cache.entorno(REPO)
    compartido = Path(entorno[build_cache.ENV])
    compartido.mkdir(parents=True, exist_ok=True)
    with open(compartido / ".relay-arbol.lock", "w") as candado:
        fcntl.flock(candado, fcntl.LOCK_EX)  # un solo árbol compila/copia a la vez
        if BINARIO.is_file():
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
