"""Python-to-Rust bridge: ask the `relay` binary for a subcommand (RUST-00)."""
from __future__ import annotations
import json
import os
from pathlib import Path
from subprocess import DEVNULL, CompletedProcess, PIPE, Popen

from core import installation

# A doble aimed at another module patches `subprocess.Popen` on the shared
# module object. Bind the real class here so those doubles never intercept the
# bridge (the test guard still sees it: it wraps `Popen.__init__`).
_POPEN = Popen
# PUENTE-SIN-CICLO: a stale binary routes an op it lacks back to Python, which calls it again.
_PROF, _PROF_MAX = "AGENT_RELAY_PUENTE_PROF", 6
# Last-resort binary path, for contexts that reach neither a checkout nor the skill.
_BIN_ENV = "AGENT_RELAY_BIN"


def _ejecutar(argv, *, timeout, entrada=None, env=None):
    """Run the bridge binary with the captured Popen, returning a CompletedProcess."""
    with _POPEN(argv, stdout=PIPE, stderr=PIPE, stdin=DEVNULL if entrada is None else PIPE, text=True, env=env) as proc:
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
    """The `relay` binary: the checkout's own build wins over the installed skill (RUST-41 R4),
    so a branch that adds a bridge op tests its own arm; a stale one is capped by `_PROF_MAX`."""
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
    # A packaged `relay.pyz` run from a temp dist dir has neither a checkout
    # nor an installed skill: the caller names the binary (RUST-56 R2).
    explicito = os.environ.get(_BIN_ENV, "").strip()
    if explicito:
        candidatos.append(Path(explicito).expanduser())
    if explicito:
        return candidatos[-1] if candidatos[-1].is_file() else None
    # PUENTE-MAS-NUEVO: a stale build left in a shared checkout must not shadow
    # the installed skill; the newest existing binary wins (a branch's own
    # build is newer than the install it changes).
    existentes = [c for c in candidatos if c.is_file()]
    return max(existentes, key=lambda c: c.stat().st_mtime, default=None)


def llamar(subcomando: str, payload: dict, timeout: float = 60) -> dict:
    """Run `subcomando` with `payload` as JSON; `timeout` bounds the call (gates pass more)."""
    prof = int(os.environ.get(_PROF) or 0)
    if prof >= _PROF_MAX:
        raise RuntimeError(f"bridge recursion ({prof} levels): a stale relay binary routes "
                           f"`{subcomando}` back to Python; rebuild or delete it")
    binario = _binario()
    if binario is None:
        raise RuntimeError("sin binario relay: corre `cargo build --release` (RUST-00)")
    entrada = json.dumps(_serializable(payload))
    try:
        # PUENTE-STDIN: a payload over 64 KB (the gate ledger is 13 MB) goes by stdin, not argv (E2BIG).
        grande = len(entrada) > 65536
        argv = [str(binario), *subcomando.split(), "--payload-json", "-" if grande else entrada]
        proc = _ejecutar(argv, timeout=timeout, env={**os.environ, _PROF: str(prof + 1)},
                        **({"entrada": entrada} if grande else {}))
    except OSError as exc:
        raise RuntimeError(f"could not run {binario}: {exc}") from exc
    try:
        return json.loads(proc.stdout)
    except ValueError as exc:
        detail = (proc.stderr.strip().splitlines() or [""])[-1][-300:]
        raise RuntimeError(f"{subcomando} returned no JSON (rc={proc.returncode}): {detail}") from exc
