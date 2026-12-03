#!/usr/bin/env python3
"""Compila `relay` UNA vez por proceso para los tests del puente (RUST-02).

Los puentes Python→Rust no tienen respaldo: sin binario, la escritura falla.
Los tests que ejercitan `transicionar`/`escribir_estado` sobre la cola llaman
aquí al importar el módulo; `cargo build` corre fuera de cualquier test y el
resultado se reutiliza en todo el proceso. Sin toolchain, el error es claro.
"""
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
BINARIO = REPO / "target" / "debug" / "relay"
_asegurado = False


def asegurar_binario() -> Path:
    """Devuelve la ruta del binario; lo compila una sola vez si falta."""
    global _asegurado
    if not _asegurado:
        if not BINARIO.is_file():
            subprocess.run(["cargo", "build", "-p", "relay-cli"], cwd=REPO,
                           capture_output=True, text=True, check=True, timeout=600)
        if not BINARIO.is_file():
            raise RuntimeError("cargo build no produjo target/debug/relay (RUST-02)")
        _asegurado = True
    return BINARIO
