"""Python-to-Rust bridge: ask the `relay` binary for a subcommand (RUST-00)."""
from __future__ import annotations
import json
from pathlib import Path
from subprocess import DEVNULL, CompletedProcess, PIPE, Popen

from core import installation

# A doble aimed at another module patches `subprocess.Popen` on the shared
# module object. Bind the real class here so those doubles never intercept the
# bridge (the test guard still sees it: it wraps `Popen.__init__`).
_POPEN = Popen


def _ejecutar(argv, *, timeout, entrada=None):
    """Run the bridge binary with the captured Popen, returning a CompletedProcess."""
    with _POPEN(argv, stdout=PIPE, stderr=PIPE, stdin=DEVNULL if entrada is None else PIPE, text=True) as proc:
        salida, errores = proc.communicate(input=entrada, timeout=timeout)
    return CompletedProcess(argv, proc.returncode, salida, errores)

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
    return next((c for c in candidatos if c.is_file()), None)


def llamar(subcomando: str, payload: dict, timeout: float = 60) -> dict:
    """Run `subcomando` with `payload` as JSON and return the JSON output.

    `timeout` bounds the bridge call; an op that runs a child with its own cap
    (`correr.ejecutar`) passes a larger one, or every gate over 60 s errors.
    """
    binario = _binario()
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    entrada = json.dumps(_serializable(payload))
    try:
        # PUENTE-STDIN: a payload over 64 KB (the gate ledger is 13 MB) goes by stdin, not argv (E2BIG).
        grande = len(entrada) > 65536
        argv = [str(binario), *subcomando.split(), "--payload-json", "-" if grande else entrada]
        proc = _ejecutar(argv, timeout=timeout, **({"entrada": entrada} if grande else {}))
    except OSError as exc:
        raise RuntimeError(f"could not run {binario}: {exc}") from exc
    try:
        return json.loads(proc.stdout)
    except ValueError as exc:
        detail = proc.stderr.strip()[:200]
        raise RuntimeError(f"{subcomando} returned no JSON (rc={proc.returncode}): {detail}") from exc
