#!/usr/bin/env python3
"""Gate crate selection must ignore directories deleted by a crate rename.

The declarative cargo command in `.agent-relay/proyecto.toml` builds `-p`
flags from `git diff --name-only --no-renames`. A directory rename leaves
deleted paths for the old crate in that diff; passing the old name to cargo
fails with `package ID specification <name> did not match any packages`.

This test runs the declared command through the gate's own temporary-worktree
runner over a cloned fixture repo that renames a crate. A cargo stub reproduces
the package lookup against the fixture tree, so no real build or network access
happens. Without the `-d crates/$c` filter the command exits non-zero; with it,
it succeeds.
"""
from __future__ import annotations

import os
import stat
import tempfile
import tomllib
import unittest
from pathlib import Path

from gate import runner as gate  # noqa: E402 — the gate's own process chokepoint
from integracion import integracion  # noqa: E402 — real git and shell in a fixture
from repo_base import ejecutar  # noqa: E402 — git only through the test fixture helper
from worktree_fixture import cleanup, init_desde_plantilla, lento  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]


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

    @lento("cloned git fixture and the declared gate command in a temporary worktree")
    def test_renamed_crate_is_not_selected(self):
        codigo, salida = self._run_rename("relay-avisos", "relay-notify")
        self.assertEqual(codigo, 0, f"deleted crate selected: {salida.strip()}")

    @lento("cloned git fixture and the declared gate command in a temporary worktree")
    def test_deleted_crate_sorted_last_does_not_fail_the_loop(self):
        # The old name sorts after the new one: the loop's last test is false.
        codigo, salida = self._run_rename("relay-tablero", "relay-board")
        self.assertEqual(codigo, 0, f"deleted crate sorted last failed: {salida.strip()}")

    def _run_rename(self, old_name: str, new_name: str) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = base / "repo"
            init_desde_plantilla(repo)
            self.addCleanup(cleanup, repo)
            crate = repo / "crates" / old_name
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                f'[package]\nname = "{old_name}"\nversion = "0.1.0"\n',
                encoding="utf-8")
            (crate / "src" / "lib.rs").write_text("", encoding="utf-8")
            identidad = ("-c", "user.email=dev@example.invalid", "-c", "user.name=dev")
            ejecutar(repo, *identidad, "add", "crates")
            ejecutar(repo, *identidad, "commit", "-qm", "add crate")
            old = ejecutar(repo, "rev-parse", "HEAD")
            ejecutar(repo, "mv", f"crates/{old_name}", f"crates/{new_name}")
            ejecutar(repo, *identidad, "commit", "-qm", "rename crate")
            new = ejecutar(repo, "rev-parse", "HEAD")
            self.assertNotEqual(old, new)

            bin_dir = base / "bin"
            bin_dir.mkdir()
            _cargo_stub(bin_dir)
            extra_env = {
                "PATH": f"{bin_dir}{os.pathsep}{os.environ.get('PATH', '')}",
                "GATE_BASE": old,
                "GATE_HEAD": new,
            }
            return gate._correr_en_temporal(
                str(repo), new, self._declared_command(),
                extra_env=extra_env, tope=120)


if __name__ == "__main__":
    unittest.main()
