"""BUILD-COMPARTIDO: una sola caché de compilación por repositorio.

Cada worktree (dev, gate temporal, tmp) tenía su propio `target/` y, al tocar
Rust, recompilaba todas las dependencias desde cero (~500 s de CPU por suite
de merge; 03-12: la mediana de mergear pasó de 217 s a 503 s con los mismos
tests). Aquí vive el único punto que decide dónde compila un árbol: todos los
worktrees de un mismo repositorio comparten el directorio, cargo serializa el
acceso con su propio candado y solo recompila lo que cambió. Las dependencias
de registro se reutilizan; los crates del workspace llevan la ruta del árbol en
su hash y no se pisan entre sí.

Agnóstico al harness: el gate lo pone en el entorno del hijo y el alta del
worktree lo deja escrito en `.cargo/config.toml`, así que cualquier `cargo` que
corra dentro del árbol (un dev en opencode, claude o codex) lo respeta sin
depender de cada agente. Un `CARGO_TARGET_DIR` ya fijado por el usuario gana.
"""
from __future__ import annotations

import os
import subprocess
from pathlib import Path

ENV = "CARGO_TARGET_DIR"
_RAIZ = Path("~/.cache/agent-relay").expanduser()


def _repo_comun(arbol: str | os.PathLike) -> Path:
    """La raíz del checkout principal: la comparten todos sus worktrees."""
    try:
        comun = subprocess.run(
            ["git", "-C", str(arbol), "rev-parse", "--path-format=absolute",
             "--git-common-dir"], capture_output=True, text=True, check=True,
            timeout=30).stdout.strip()
        return Path(comun).resolve().parent
    except (OSError, subprocess.SubprocessError):
        return Path(arbol).resolve()


def dir_target(arbol: str | os.PathLike) -> Path:
    """`~/.cache/agent-relay/<repo>/cargo-target`, igual para todos sus worktrees."""
    return _RAIZ / _repo_comun(arbol).name / "cargo-target"


def entorno(arbol: str | os.PathLike) -> dict[str, str]:
    """Variables para el hijo que compila en `arbol`; el valor del usuario gana."""
    if os.environ.get(ENV):
        return {ENV: os.environ[ENV]}
    return {ENV: str(dir_target(arbol))}


def fijar_en_worktree(arbol: str | os.PathLike) -> Path | None:
    """Escribe `.cargo/config.toml` con el target compartido si el árbol es Rust.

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
    """`entorno(repo)` solo si el árbol que se prueba ya sabe usar la caché.

    BUILD-LEGADO (03-12): una entrega con base anterior a BUILD-COMPARTIDO trae
    el `binario_relay` viejo, que busca `target/debug/relay` en su propio árbol;
    con CARGO_TARGET_DIR el binario quedaba en la caché y todos sus tests
    fallaban al importar. Ese árbol compila como antes, en su propio target.
    """
    if not (Path(arbol) / "scripts" / "core" / "build_cache.py").exists():
        return {}
    return entorno(repo)
