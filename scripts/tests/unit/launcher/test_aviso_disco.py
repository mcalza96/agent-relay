"""AVISO-DISCO: low disk stops every launch, so the owner is told once a day.

2026-12-08: free disk sat under 20 GB with 0 devs running and only
`tick.log` knew. The notice goes by `al-dueno` with key (disco-bajo, day);
a quota refusal that is not the disk sends nothing.
"""
import os
import tempfile
import unittest
from unittest import mock

import launcher.launch as lanzar  # noqa: E402
from messaging import routing as ruteo  # noqa: E402


class AvisoDiscoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def test_low_disk_tells_the_owner_with_a_daily_key(self):
        with mock.patch.object(ruteo, "enviar") as enviar:
            lanzar._tick_cupo_lleno(self.root, 0, 0, "free disk 17.1 GB < 20 GB")
        enviar.assert_called_once()
        args, kw = enviar.call_args
        self.assertEqual(args[1], "al-dueno")
        self.assertIn("disco bajo", args[3])
        self.assertIn("free disk 17.1 GB < 20 GB", args[3])
        self.assertEqual(kw["objeto"], "disco-bajo")
        self.assertRegex(kw["head"], r"^\d{4}-\d{2}-\d{2}$")

    def test_a_full_quota_without_disk_sends_nothing(self):
        with mock.patch.object(ruteo, "enviar") as enviar:
            lanzar._tick_cupo_lleno(self.root, 12, 0, None)
            lanzar._tick_cupo_lleno(self.root, 12, 1, "harness quota")
        enviar.assert_not_called()


if __name__ == "__main__":
    unittest.main()
