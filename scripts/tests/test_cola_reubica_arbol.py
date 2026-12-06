"""COLA-REUBICA-ARBOL negative pin: the bridge has no `_patch_id`.

RUST-61 R4 restore: only `test_aprobaciones_ya_no_tiene_patch_id` comes back
(the removed-attribute pin). Criteria 2-4 map to the Rust decision tests in
`crates/relay-engine/tests/firmar.rs` (`Replacement:` lines in the commit
message); the tree-level sensitivity lives in `relay-git` (`misma_fusion_*`),
and the rebase wiring stays covered by the restored `test_firma_delta` e2e.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from worktree import approvals as aprobaciones  # noqa: E402

CANDADO_GLOBAL = True


class MismaFusionUnit(unittest.TestCase):
    def test_aprobaciones_ya_no_tiene_patch_id(self):
        self.assertFalse(hasattr(aprobaciones, "_patch_id"))


if __name__ == "__main__":
    unittest.main()
