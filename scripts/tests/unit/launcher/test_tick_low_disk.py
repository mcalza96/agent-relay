"""RESOURCES-LIFECYCLE criterion 7: the low-disk tick line names the resource.

With free slots but low disk the tick line says "low disk", never
"cupo lleno"; a real quota refusal keeps the old wording.
"""
import os
import tempfile
import unittest

import launcher.launch as lanzar  # noqa: E402


def tick_lines(root):
    with open(os.path.join(root, ".lanzar", "tick.log"), encoding="utf-8") as f:
        return f.read()


class TickLowDiskTest(unittest.TestCase):
    def test_disk_refusal_says_low_disk(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            lanzar._tick_cupo_lleno(root, 3, 0, "free disk 18.5 GB < 20 GB")
            log = tick_lines(root)
            self.assertIn("low disk", log)
            self.assertNotIn("cupo lleno", log)

    def test_quota_refusal_keeps_cupo_lleno(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            lanzar._tick_cupo_lleno(root, 10, 0, "sin cupo de máquina (10/10)")
            log = tick_lines(root)
            self.assertIn("cupo lleno", log)
            self.assertNotIn("low disk", log)


if __name__ == "__main__":
    unittest.main()
