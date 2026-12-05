"""MERGE-URGENTE-NOCHE: night window in which the PO lands an urgent fix alone.

`relay noche on <inbox> --hasta HH:MM` opens it (owner only: the guard blocks
every agent session), `off` closes it, `estado` prints it, and
`relay noche mergear <inbox> --pr N` lands a `claude/*` PR without the owner
only while the window is open and every check passes. Fail-closed: each
refusal names the first condition that failed. Agnostic of harness and model.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from datetime import datetime, timedelta
from pathlib import Path

NETO = re.compile(r"Neto:\s*Python c[oó]digo\s*([+-]?\d+)[^,]*,\s*tests\s*([+-]?\d+)", re.I)


def _archivo(inbox) -> Path:
    return Path(inbox).resolve().parent / ".sesiones" / "noche.json"


def abrir(inbox, hasta: str, ahora: datetime | None = None) -> datetime:
    ahora = ahora or datetime.now().astimezone()
    hora, minuto = (int(x) for x in hasta.split(":"))
    fin = ahora.replace(hour=hora, minute=minuto, second=0, microsecond=0)
    fin += timedelta(days=1) if fin <= ahora else timedelta()
    ruta = _archivo(inbox)
    ruta.parent.mkdir(parents=True, exist_ok=True)
    ruta.write_text(json.dumps({"desde": ahora.isoformat(timespec="seconds"),
                                "hasta": fin.isoformat(timespec="seconds")}), encoding="utf-8")
    return fin


def vigente(inbox, ahora: datetime | None = None) -> datetime | None:
    try:
        fin = datetime.fromisoformat(json.loads(_archivo(inbox).read_text(encoding="utf-8"))["hasta"])
    except (OSError, ValueError, KeyError, TypeError):
        return None
    return fin if fin > (ahora or datetime.now().astimezone()) else None


def rechazo(inbox, pr: dict, borrados: list, buzon: str, po: str | None,
            ahora: datetime | None = None) -> str | None:
    """First failing condition, or None when the PR may land tonight."""
    if vigente(inbox, ahora) is None:
        return "ventana de noche cerrada: el merge lo hace el dueño"
    if not po or buzon != po:
        return f"solo el PO ({po or 'sin PO'}) integra de noche; esta sesión es {buzon or 'sin buzón'}"
    if not (pr.get("headRefName") or "").startswith("claude/"):
        return "la rama no es claude/*"
    neto = NETO.search(pr.get("body") or "")
    if neto is None:
        return "la PR no trae la línea «Neto: Python código X, tests Y»"
    if int(neto.group(1)) > 0 or int(neto.group(2)) > 0:
        return f"Neto suma Python (código {neto.group(1)}, tests {neto.group(2)})"
    if borrados:
        return f"borra {len(borrados)} assert(s) sin reemplazo: decide el dueño"
    return None


def _gh(proyecto: str, *args: str) -> str:
    return subprocess.run(["gh", *args], cwd=proyecto, check=True,
                          capture_output=True, text=True).stdout


def mergear(inbox: str, numero: int, proyecto: str) -> int:
    from core import roles
    from gate import lock_scan, runner
    from worktree import close
    pr = json.loads(_gh(proyecto, "pr", "view", str(numero), "--json", "headRefName,headRefOid,body"))
    head = pr["headRefOid"]
    subprocess.run(["git", "fetch", "-q", "origin", pr["headRefName"]], cwd=proyecto, check=True)
    motivo = rechazo(inbox, pr, lock_scan.borrados_de_pr(proyecto, "", head),
                     os.environ.get("AGENT_RELAY_BUZON", "").strip(), roles.po(str(Path(inbox).resolve().parent)))
    if motivo is None:
        try:
            runner._gate_entrega(proyecto, head, None, pr=numero, clase="urgente")
        except runner.GateRojo as rojo:
            motivo = f"la selección de tests salió roja: {rojo}"
    if motivo is not None:
        print(f"noche mergear #{numero}: rechazado: {motivo}", file=sys.stderr)
        return 1
    _gh(proyecto, "pr", "merge", str(numero), "--squash", "--match-head-commit", head)
    print(f"skill: {close._actualizar_skill_instalada(inbox, None, pr=numero, forzar=True) or 'sin avanzar'}")
    informe = Path(inbox).resolve().parent / "observabilidad" / "NOCHE.md"
    with informe.open("a", encoding="utf-8") as f:
        f.write(f"- {datetime.now().astimezone():%Y-%m-%d %H:%M} #{numero} {pr['headRefName']} "
                f"head {head[:12]}: integrado de noche por el PO (gate de entrega verde)\n")
    print(f"noche mergear #{numero}: integrado {head[:12]}")
    return 0


def main(argv: list[str]) -> int:
    uso = "uso: relay noche on|off|estado|mergear <inbox> [--hasta HH:MM] [--pr N] [--proyecto RUTA]"
    if len(argv) < 2 or argv[0] not in ("on", "off", "estado", "mergear"):
        print(uso, file=sys.stderr)
        return 2
    accion, inbox = argv[0], argv[1]
    opcion = lambda nombre: argv[argv.index(nombre) + 1] if nombre in argv[:-1] else None  # noqa: E731
    if accion == "on":
        if opcion("--hasta") is None:
            print(uso, file=sys.stderr)
            return 2
        print(f"noche abierta hasta {abrir(inbox, opcion('--hasta')):%Y-%m-%d %H:%M}")
    elif accion == "off":
        _archivo(inbox).unlink(missing_ok=True)
        print("noche cerrada")
    elif accion == "estado":
        fin = vigente(inbox)
        print(f"noche abierta hasta {fin:%Y-%m-%d %H:%M}" if fin else "noche cerrada")
    else:
        if opcion("--pr") is None:
            print(uso, file=sys.stderr)
            return 2
        return mergear(inbox, int(opcion("--pr")), opcion("--proyecto") or os.getcwd())
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
