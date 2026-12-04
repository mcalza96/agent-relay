#!/usr/bin/env python3
"""Gate crate selection must ignore directories deleted by a crate rename.

The declarative cargo command in `.agent-relay/proyecto.toml` builds `-p`
flags from `git diff --name-only --no-renames`. A directory rename leaves
deleted paths for the old crate in that diff; passing the old name to cargo
fails with `package ID specification <name> did not match any packages`.

This test runs the declared command over a throwaway git repository that
renames a crate. A cargo stub reproduces the package lookup against the
fixture tree, so no real build or network access happens. Without the
`-d crates/$c` filter the command exits non-zero; with it, it succeeds.
"""
from __future__ import annotations

import os
import stat
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

from integracion import integracion  # noqa: E402 — real git and shell in a fixture

ROOT = Path(__file__).resolve().parents[2]


def _git(repo: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(repo), *args],
        check=True, capture_output=True, text=True, timeout=60)
    return result.stdout.strip()


def _cargo_stub(folder: Path) -> None:
    """Write a cargo stand-in that rejects `-p` names absent from `crates/`."""
    script = folder / "cargo"
    script.write_text(
        "#!/usr/bin/env python3\n"
        "import os\n"
        "import sys\n"
        "args = sys.argv[1:]\n"
        "pkgs = [args[i + 1] for i, a in enumerate(args) if a == '-p']\n"
        "for pkg in pkgs:\n"
        "    if not os.path.isdir(os.path.join('crates', pkg)):\n"
        "        sys.stderr.write(\n"
        "            f'error: package ID specification {pkg} did not match any packages\\n')\n"
        "        sys.exit(101)\n"
        "sys.exit(0)\n",
        encoding="utf-8")
    script.chmod(script.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


@integracion
class GateExistingCratesTest(unittest.TestCase):
    def _declared_command(self) -> str:
        with (ROOT / ".agent-relay" / "proyecto.toml").open("rb") as handle:
            declared = tomllib.load(handle).get("gate_entrega") or []
        if isinstance(declared, str):
            declared = [declared]
        cargo = [c for c in declared if "cargo" in c and "GATE_BASE" in c]
        self.assertEqual(len(cargo), 1, "one declared cargo selection command expected")
        return cargo[0]

    def test_renamed_crate_is_not_selected(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = base / "repo"
            crate = repo / "crates" / "relay-avisos"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname = "relay-avisos"\nversion = "0.1.0"\n',
                encoding="utf-8")
            (crate / "src" / "lib.rs").write_text("", encoding="utf-8")
            identidad = ("-c", "user.email=dev@example.invalid", "-c", "user.name=dev")
            _git(repo, "init", "-q")
            _git(repo, *identidad, "add", ".")
            _git(repo, *identidad, "commit", "-q", "-m", "add crate")
            old = _git(repo, "rev-parse", "HEAD")
            _git(repo, "mv", "crates/relay-avisos", "crates/relay-notify")
            _git(repo, *identidad, "commit", "-q", "-m", "rename crate")
            new = _git(repo, "rev-parse", "HEAD")
            self.assertNotEqual(old, new)

            bin_dir = base / "bin"
            bin_dir.mkdir()
            _cargo_stub(bin_dir)
            env = dict(os.environ)
            env["PATH"] = f"{bin_dir}{os.pathsep}{env.get('PATH', '')}"
            env["GATE_BASE"] = old
            env["GATE_HEAD"] = new
            result = subprocess.run(
                ["sh", "-c", self._declared_command()], cwd=repo, env=env,
                capture_output=True, text=True, timeout=120)
            self.assertEqual(
                result.returncode, 0,
                f"deleted crate selected: "
                f"{result.stderr.strip() or result.stdout.strip()}")


if __name__ == "__main__":
    unittest.main()
