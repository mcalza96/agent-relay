"""Python-to-Rust bridge: ask the `relay` binary for a subcommand (RUST-00)."""
from __future__ import annotations
import json
import sys
from pathlib import Path
from subprocess import DEVNULL, run as _ejecutar

from core import installation

# RUST-IDIOMA: legacy Spanish commands still resolve through this single
# chokepoint. They warn on stderr and are removed in RUST-94.
LEGACY_SUBCOMMANDS = {
    "pedido transicionar": "request transition",
    "pedido ver": "request show",
    "log importar": "log import",
    "log verificar": "log verify",
    "config mostrar": "config show",
}


def _serializable(valor):
    """Turn paths into `str` before `json.dumps` (RUST-22 R4): bridge payloads
    carry `inbox` as a `Path`, which `json` cannot serialize. One chokepoint
    covers the whole body, not only the key that fails today.
    """
    if isinstance(valor, Path):
        return str(valor)
    if isinstance(valor, dict):
        return {clave: _serializable(item) for clave, item in valor.items()}
    if isinstance(valor, (list, tuple)):
        return [_serializable(item) for item in valor]
    return valor


def _binario() -> Path | None:
    """The `relay` binary next to the repo or in the installed skill."""
    repo = Path(__file__).resolve().parent.parent.parent
    candidatos = [repo / "target" / "release" / "relay"]
    try:
        # Same route as the rest of the repo: SCRUM_SKILL is an override, not
        # the only path.
        skill = Path(installation.skill_dir()).expanduser()
    except Exception:
        skill = None
    if skill is not None:
        candidatos += [skill / "bin" / "relay",
                       skill / "target" / "release" / "relay"]
    # Development and tests: `cargo build` leaves the binary here (RUST-02).
    # R3: bridges only write through this binary; without it, `llamar` fails.
    candidatos.append(repo / "target" / "debug" / "relay")
    return next((c for c in candidatos if c.is_file()), None)


def llamar(subcomando: str, payload: dict) -> dict:
    """Run `subcomando` with `payload` as JSON and return the JSON output."""
    canonical = LEGACY_SUBCOMMANDS.get(subcomando)
    if canonical is not None:
        print(f"relay: '{subcomando}' is deprecated; use '{canonical}'",
              file=sys.stderr)
        subcomando = canonical
    binario = _binario()
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    entrada = json.dumps(_serializable(payload))
    try:
        argv = [str(binario), *subcomando.split(), "--payload-json", entrada]
        # Captured at import time: doubles for `gh`/`git` patch the module's
        # `subprocess.run` and must not intercept the bridge (R4).
        proc = _ejecutar(argv,
                         capture_output=True, text=True,
                         stdin=DEVNULL, timeout=60, check=False)
    except OSError as exc:
        raise RuntimeError(f"could not run {binario}: {exc}") from exc
    try:
        return json.loads(proc.stdout)
    except ValueError as exc:
        detail = proc.stderr.strip()[:200]
        raise RuntimeError(f"{subcomando} returned no JSON (rc={proc.returncode}): {detail}") from exc
