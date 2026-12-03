#!/usr/bin/env python3
"""Compila `relay` UNA vez por proceso para los tests del puente (RUST-02).

Los puentes Python→Rust no tienen respaldo: sin binario, la escritura falla.
Los tests que ejercitan `transicionar`/`escribir_estado` sobre la cola llaman
aquí al importar el módulo; `cargo build` corre fuera de cualquier test y el
resultado se reutiliza en todo el proceso. Sin toolchain, el error es claro.

BUILD-COMPARTIDO: compila contra la caché del repositorio (`core.build_cache`),
así que un árbol nuevo (gate temporal, worktree de dev) ya no recompila todas
las dependencias. Como el binario de salida de ese directorio lo pisa el
último árbol que compiló, se compila siempre (cargo no hace nada si está al
día) y se copia a `target/debug/relay` de ESTE árbol bajo un candado: cada
árbol prueba su propio código.
"""
import fcntl
import os
import shutil
import subprocess
from pathlib import Path

from core import build_cache

REPO = Path(__file__).resolve().parents[2]
BINARIO = REPO / "target" / "debug" / "relay"
_asegurado = False


def asegurar_binario() -> Path:
    """Devuelve la ruta del binario de este árbol; lo compila una vez por proceso."""
    global _asegurado
    if not _asegurado:
        entorno = build_cache.entorno(REPO)
        compartido = Path(entorno[build_cache.ENV])
        compartido.mkdir(parents=True, exist_ok=True)
        with open(compartido / ".relay-arbol.lock", "w") as candado:
            fcntl.flock(candado, fcntl.LOCK_EX)  # compilar y copiar sin que otro árbol se cuele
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
        _asegurado = True
    return BINARIO
