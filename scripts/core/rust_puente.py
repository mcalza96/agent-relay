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
    """The `relay` binary: the installed skill's `bin/relay` (RUST-FIRMA-ESTABLE).

    One binary keeps one macOS signing identity: nothing launches
    `target/release/relay` as the binary of use anymore. A packaged `relay.pyz`
    run from a temp dist dir has neither a checkout nor an installed skill:
    the caller names the binary, and anywhere else `AGENT_RELAY_BIN` names a
    dev build testing its own arm."""
    try:
        # Same route as the rest of the repo: SCRUM_SKILL is an override, not
        # the only path.
        skill = Path(installation.skill_dir()).expanduser()
    except Exception:
        skill = None
    candidatos = [skill / "bin" / "relay"] if skill is not None else []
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


def _historicos_board_gate() -> dict:
    """Fallback sin binario: los mismos históricos que sin config.

    FRONTERA-CERO-ROL (E1 RUST-93B4 R2): ningún nombre de harness como literal
    aquí; se resuelve en su capa (`core.roles`, punto único de edición de
    buzones históricos). Sin binario rige lo histórico, igual que sin config:
    el aviso nunca tumba una sesión por esta lectura.
    """
    from core import roles as _roles
    return {"po": _roles.PO_POR_DEFECTO,
            "buzones": [_roles.PO_POR_DEFECTO, _roles.BUZON_TECNICO_HISTORICO],
            "po_espera_min": 10.0, "pendientes_tope_s": None}


# RUST-93B4: lo que gate leía de `core.roles` / `core.thresholds` (po,
# buzones firmantes, espera del PO y tope del bloque de pendientes). Vive en
# el puente existente, no en un módulo nuevo (D-329): un solo punto que llama
# al binario (`relay config`, op `board_gate.valores`, decidida en
# `relay-board::identidad`).
def valores_board_gate(root=None) -> dict:
    """po/buzones/espera/tope para gate, vía el binario.

    `root` None resuelve como `roles` sin base (la gestión del checkout).
    Sin binario rigen los históricos; con config rota lanza ValueError.
    """
    if root is None:  # misma base que `roles.po(None)`
        from core import paths as _paths
        import core.config as gestion
        root = gestion.raiz_gestion(str(_paths.REPO))
    try:
        salida = llamar("config", {"op": "board_gate.valores", "proyecto": root})
    except RuntimeError:
        return _historicos_board_gate()
    if isinstance(salida, dict) and salida.get("error"):
        raise ValueError(salida.get("mensaje") or salida["error"])
    return salida
