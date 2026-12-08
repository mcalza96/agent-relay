"""Owner-away window: while it is open the PO lands an urgent fix alone.

`relay away on <inbox> --until HH:MM` opens it (owner only: the guard blocks
every agent session), `off` closes it, `status` prints it, and
`relay away merge <inbox> --pr N` lands a `<po>/*` PR without the owner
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

REPLACEMENT = re.compile(r"^(?:Replacement|Reemplazo):\s*(\S+::\S+)", re.M)


def python_net(numstat: str) -> tuple[int, int]:
    """(code, tests) Python lines added minus removed, from `git diff --numstat` (owner 12-08: measured, not typed)."""
    rows = [r.split("\t", 2) for r in numstat.splitlines() if r.endswith(".py") and r.count("\t") >= 2 and r[0] != "-"]
    net = lambda tests: sum(int(a) - int(d) for a, d, p in rows if ("/tests/" in f"/{p}") == tests)  # noqa: E731
    return net(False), net(True)


def _window_file(inbox) -> Path:
    return Path(inbox).resolve().parent / ".sesiones" / "away.json"


def open_window(inbox, until: str, now: datetime | None = None) -> datetime:
    now = now or datetime.now().astimezone()
    hour, minute = (int(x) for x in until.split(":"))
    end = now.replace(hour=hour, minute=minute, second=0, microsecond=0)
    end += timedelta(days=1) if end <= now else timedelta()
    path = _window_file(inbox)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"since": now.isoformat(timespec="seconds"),
                                "until": end.isoformat(timespec="seconds")}), encoding="utf-8")
    return end


def open_until(inbox, now: datetime | None = None) -> datetime | None:
    try:
        end = datetime.fromisoformat(json.loads(_window_file(inbox).read_text(encoding="utf-8"))["until"])
    except (OSError, ValueError, KeyError, TypeError):
        return None
    return end if end > (now or datetime.now().astimezone()) else None


def refusal(inbox, pr: dict, removed: list, mailbox: str, po: str | None,
            now: datetime | None = None, exists=lambda ref: False, net: tuple[int, int] = (0, 0)) -> str | None:
    """First failing condition, or None when the PR may land."""
    if open_until(inbox, now) is None:
        return "away window closed: the owner merges"
    if not po or mailbox != po:
        return f"only the PO ({po or 'no PO'}) merges while away; this session is {mailbox or 'no mailbox'}"
    if not (pr.get("headRefName") or "").startswith(f"{po}/"):
        return f"branch is not {po}/*"
    code, tests = net
    if code > 0 or (tests > 0 and code >= 0):  # tests may grow only while code shrinks (owner 12-05)
        return f"Neto adds Python (code {code}, tests {tests})"
    refs = REPLACEMENT.findall(pr.get("body") or "")
    if removed and not refs:
        return f"removes {len(removed)} assert(s) without replacement (add «Replacement: path::test»)"
    if removed and (missing := [r for r in refs if not exists(r)]):
        return f"replacement not found at head: {', '.join(missing)}"
    return None


def defined_at(project: str, head: str, ref: str) -> bool:
    """Any language: the last `.`/`::` segment of `path::name` is a whole word in `path` at `head`."""
    path, last = ref.partition("::")[0], re.split(r"\.|::", ref.partition("::")[2])[-1]
    return bool(path and last) and subprocess.run(["git", "grep", "-qwF", last, head, "--", path], cwd=project).returncode == 0


def _gh(project: str, *args: str) -> str:
    return subprocess.run(["gh", *args], cwd=project, check=True,
                          capture_output=True, text=True).stdout


def merge(inbox: str, number: int, project: str) -> int:
    from core import main as refmain, roles
    from gate import lock_scan, runner
    from worktree import close
    pr = json.loads(_gh(project, "pr", "view", str(number), "--json", "headRefName,headRefOid,body"))
    head = pr["headRefOid"]
    subprocess.run(["git", "fetch", "-q", "origin", refmain.NOMBRE, pr["headRefName"]], cwd=project, check=True)
    numstat = subprocess.run(["git", "diff", "--numstat", "--no-renames", f"{refmain.REMOTO}...{head}"],
                             cwd=project, check=True, capture_output=True, text=True).stdout
    reason = refusal(inbox, pr, lock_scan.borrados_de_pr(project, "", head),
                     os.environ.get("AGENT_RELAY_BUZON", "").strip(), roles.po(str(Path(inbox).resolve().parent)),
                     exists=lambda ref: defined_at(project, head, ref), net=python_net(numstat))
    if reason is None:
        try:
            runner._gate_entrega(project, head, None, pr=number, clase="urgente")
        except runner.GateRojo as red:
            reason = f"the test selection is red: {red}"
    if reason is not None:
        print(f"away merge #{number}: refused: {reason}", file=sys.stderr)
        return 1
    _gh(project, "pr", "merge", str(number), "--squash", "--match-head-commit", head)
    print(f"skill: {close._actualizar_skill_instalada(inbox, None, pr=number, forzar=True) or 'not advanced'}")
    report = Path(inbox).resolve().parent / "observabilidad" / "AWAY.md"
    with report.open("a", encoding="utf-8") as f:
        f.write(f"- {datetime.now().astimezone():%Y-%m-%d %H:%M} #{number} {pr['headRefName']} "
                f"head {head[:12]}: merged by the PO while away (delivery gate green)\n")
    print(f"away merge #{number}: merged {head[:12]}")
    return 0


def main(argv: list[str]) -> int:
    usage = "usage: relay away on|off|status|merge <inbox> [--until HH:MM] [--pr N] [--project PATH]"
    option = lambda name: argv[argv.index(name) + 1] if name in argv[:-1] else None  # noqa: E731
    need = {"on": "--until", "merge": "--pr"}.get(argv[0] if argv else "")
    if len(argv) < 2 or argv[0] not in ("on", "off", "status", "merge") or (need and option(need) is None):
        print(usage, file=sys.stderr)
        return 2
    action, inbox = argv[0], argv[1]
    if action == "on":
        print(f"away window open until {open_window(inbox, option('--until')):%Y-%m-%d %H:%M}")
    elif action == "off":
        _window_file(inbox).unlink(missing_ok=True)
        print("away window closed")
    elif action == "status":
        end = open_until(inbox)
        print(f"away window open until {end:%Y-%m-%d %H:%M}" if end else "away window closed")
    else:
        return merge(inbox, int(option("--pr")), option("--project") or os.getcwd())
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
