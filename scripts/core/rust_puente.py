"""Puente Python→Rust: pide un subcomando al binario `relay` (RUST-00)."""
from __future__ import annotations
import json
import subprocess as _subproceso
from pathlib import Path
from subprocess import DEVNULL, run as _ejecutar

from core import installation


def _serializable(valor):
    """Rutas a `str` antes de `json.dumps` (RUST-22 R4): los payloads del
    puente traen `inbox` como `Path` y `json` no lo serializa. Un solo punto
    cubre el cuerpo entero, no solo la clave que hoy falla.
    """
    if isinstance(valor, Path):
        return str(valor)
    if isinstance(valor, dict):
        return {clave: _serializable(item) for clave, item in valor.items()}
    if isinstance(valor, (list, tuple)):
        return [_serializable(item) for item in valor]
    return valor


def _binario() -> Path | None:
    """El `relay` compilado junto al repo o en la skill instalada."""
    repo = Path(__file__).resolve().parent.parent.parent
    candidatos = [repo / "target" / "release" / "relay"]
    try:
        # La misma vía que el resto del repo: SCRUM_SKILL es override, no único camino.
        skill = Path(installation.skill_dir()).expanduser()
    except Exception:
        skill = None
    if skill is not None:
        candidatos += [skill / "bin" / "relay",
                       skill / "target" / "release" / "relay"]
    # Desarrollo y tests: `cargo build` deja el binario aquí (patrón RUST-02).
    # R3: los puentes solo escriben por este binario; sin él, `llamar` falla.
    candidatos.append(repo / "target" / "debug" / "relay")
    return next((c for c in candidatos if c.is_file()), None)


def _repo() -> Path:
    return Path(__file__).resolve().parent.parent.parent


def _obsoleto(binario: Path) -> bool:
    """True si algún `crates/*.rs` es más nuevo que el binario (M-2915)."""
    try:
        sello = binario.stat().st_mtime_ns
    except OSError:
        return False
    base = _repo() / "crates"
    if not base.is_dir():
        return False
    for fuente in base.rglob("*.rs"):
        try:
            if fuente.stat().st_mtime_ns > sello:
                return True
        except OSError:
            continue
    return False


def _recompilar(binario: Path) -> None:
    """Reconstruye el binario del repo con cargo (M-2915).

    Solo el `target/` del repo se puede reconstruir aquí: un binario de la
    skill instalada no corresponde a estos `crates/` y se rechaza como viejo.
    Si `cargo` no se puede lanzar (el guardia `[protocolo-tests]` lo bloquea
    en unitarios) o falla, también se rechaza: `transition` ya convierte el
    `RuntimeError` en `ValueError` por su vía `except` existente.
    """
    repo = _repo()
    try:
        destino = binario.resolve()
        destino.relative_to(repo.resolve())
    except (OSError, ValueError):
        raise RuntimeError(
            f"binario relay obsoleto: {binario} es anterior a crates/*.rs "
            "(M-2915)"
        ) from None
    release = "release" in destino.parts
    orden = ["cargo", "build", "-p", "relay-cli"] + (["--release"] if release else [])
    try:
        _subproceso.run(orden, cwd=repo, capture_output=True, text=True,
                        check=True, timeout=1200)
    except Exception as exc:
        raise RuntimeError(
            f"binario relay obsoleto: {binario} es anterior a crates/*.rs "
            f"y no se pudo recompilar (M-2915): {exc}"
        ) from exc
    if _obsoleto(binario):
        raise RuntimeError(
            f"binario relay obsoleto: {binario} sigue anterior a crates/*.rs "
            "tras recompilar (M-2915)"
        )


def llamar(subcomando: str, payload: dict) -> dict:
    """Pide `subcomando` al binario con `payload` JSON; devuelve el JSON saliente."""
    binario = _binario()
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    if _obsoleto(binario):
        _recompilar(binario)
    entrada = json.dumps(_serializable(payload))
    try:
        argv = [str(binario), *subcomando.split(), "--payload-json", entrada]
        # Referencia capturada al importar: los dobles de `gh`/`git` parchan
        # `subprocess.run` del módulo y no deben interceptar el puente (R4).
        proc = _ejecutar(argv,
                         capture_output=True, text=True,
                         stdin=DEVNULL, timeout=60, check=False)
    except OSError as exc:
        raise RuntimeError(f"no pude ejecutar {binario}: {exc}") from exc
    try:
        return json.loads(proc.stdout)
    except ValueError as exc:
        detalle = proc.stderr.strip()[:200]
        raise RuntimeError(f"{subcomando} no devolvió JSON (rc={proc.returncode}): {detalle}") from exc
