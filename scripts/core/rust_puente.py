"""Python-to-Rust bridge: ask the `relay` binary for a subcommand (RUST-00)."""
from __future__ import annotations
import json
from pathlib import Path
from subprocess import DEVNULL, run as _ejecutar

from core import installation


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
    """The `relay` binary next to the repo or in the installed skill.

    RUST-41 R4: the checkout's own build wins over the installed skill.
    Otherwise a ticket that adds bridge ops is untestable wherever a skill
    is installed: the installed binary (built from `main`, without the new
    arm) shadows the branch build and every bridge call falls through to
    Python. When running from the installed skill itself this is a no-op
    (`repo` IS the skill dir, so its candidates are the same files).
    """
    repo = Path(__file__).resolve().parent.parent.parent
    candidatos = [repo / "target" / "release" / "relay",
                  repo / "target" / "debug" / "relay"]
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
    # (The repo `debug` candidate already heads the list above, next to
    # `release`: the checkout tests its own build first.)
    return next((c for c in candidatos if c.is_file()), None)


def llamar(subcomando: str, payload: dict) -> dict:
    """Run `subcomando` with `payload` as JSON and return the JSON output."""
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
