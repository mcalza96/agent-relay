"""Puente Python→Rust: pide un subcomando al binario `relay` (RUST-00)."""
from __future__ import annotations
import json
import subprocess
from pathlib import Path

from core import installation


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
# (R3) Los puentes solo escriben por este binario; sin él, `llamar` falla.
    candidatos.append(repo / "target" / "debug" / "relay")
    return next((c for c in candidatos if c.is_file()), None)


def llamar(subcomando: str, payload: dict) -> dict:
    """Pide `subcomando` al binario con `payload` JSON; devuelve el JSON saliente."""
    binario = _binario()
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    entrada = json.dumps(payload)
    try:
        argv = [str(binario), *subcomando.split(), "--payload-json", entrada]
        proc = subprocess.run(argv,
                              capture_output=True, text=True,
                              stdin=subprocess.DEVNULL, timeout=60, check=False)
    except OSError as exc:
        raise RuntimeError(f"no pude ejecutar {binario}: {exc}") from exc
    try:
        return json.loads(proc.stdout)
    except ValueError as exc:
        detalle = proc.stderr.strip()[:200]
        raise RuntimeError(f"{subcomando} no devolvió JSON (rc={proc.returncode}): {detalle}") from exc
