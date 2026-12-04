"""BUILD-POR-ARBOL: dónde compila Rust cada árbol (antes BUILD-COMPARTIDO, #1034).

Cada árbol (checkout, worktree de dev, temporal del gate) compila en su propio
`<árbol>/target`. BUILD-COMPARTIDO ponía un solo CARGO_TARGET_DIR por repositorio
y eso es incorrecto con cargo: un crate del workspace tiene el mismo hash en
todos los árboles (cargo hashea su ruta relativa a la raíz del workspace), y su
dep-info guarda las rutas absolutas del árbol que lo compiló. Otro árbol veía ese
artefacto «fresco» (mira las fechas de los archivos del primer árbol) y probaba
el código ajeno: el 03-12 el merge de #1050 salió rojo en relay-core::legacy con
main verde (el test usa env!(CARGO_MANIFEST_DIR) del árbol que compiló).
El costo que justificaba compartir ya no existe: desde GATE-CPU-DOBLE (#1040) el
gate compila una vez por árbol, y el workspace entero compila en frío en ~9 s
(46 s de CPU).

Agnóstico al harness: el gate lo pone en el entorno del hijo y el alta del
worktree lo deja escrito en `.cargo/config.toml`, así que cualquier `cargo` que
corra dentro del árbol lo respeta. Un `CARGO_TARGET_DIR` ya fijado por el usuario gana.
"""
from __future__ import annotations

import os
from pathlib import Path

ENV = "CARGO_TARGET_DIR"


def dir_target(arbol: str | os.PathLike) -> Path:
    """`<árbol>/target`: nunca compartido entre árboles (ver docstring del módulo)."""
    return Path(arbol).resolve() / "target"


def entorno(arbol: str | os.PathLike) -> dict[str, str]:
    """Variables para el hijo que compila en `arbol`; el valor del usuario gana."""
    if os.environ.get(ENV):
        return {ENV: os.environ[ENV]}
    return {ENV: str(dir_target(arbol))}


def fijar_en_worktree(arbol: str | os.PathLike) -> Path | None:
    """Escribe `.cargo/config.toml` con el target propio del árbol si es Rust.

    No toca un `.cargo/config.toml` versionado ni uno que ya exista: el del
    proyecto manda. Devuelve la ruta escrita, o None si no correspondía.
    """
    arbol = Path(arbol)
    if not (arbol / "Cargo.toml").is_file():
        return None
    config = arbol / ".cargo" / "config.toml"
    if config.exists():
        return None
    destino = entorno(arbol)[ENV]
    config.parent.mkdir(parents=True, exist_ok=True)
    config.write_text(f'[build]\ntarget-dir = "{destino}"\n', encoding="utf-8")
    return config


def entorno_para_arbol(repo, arbol) -> dict:
    """`entorno(arbol)` solo si el árbol que se prueba ya trae este módulo.

    BUILD-LEGADO (03-12): una entrega con base anterior a BUILD-COMPARTIDO trae
    el `binario_relay` viejo, que busca `target/debug/relay` en su propio árbol;
    con CARGO_TARGET_DIR el binario quedaba en la caché y todos sus tests
    fallaban al importar. Ese árbol compila como antes, en su propio target.
    """
    if not (Path(arbol) / "scripts" / "core" / "build_cache.py").exists():
        return {}
    return entorno(arbol)
