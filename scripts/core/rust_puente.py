"""Puente Python→Rust: pide un subcomando al binario `relay` (RUST-00)."""
from __future__ import annotations
import json
import os
import subprocess
from pathlib import Path


def _binario() -> Path | None:
    """El `relay` compilado junto al repo o en la skill instalada."""
    repo = Path(__file__).resolve().parent.parent.parent
    candidatos = [repo / "target" / "release" / "relay"]
    skill = os.environ.get("SCRUM_SKILL", "").strip()
    if skill:
        candidatos.append(Path(skill).expanduser() / "bin" / "relay")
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
