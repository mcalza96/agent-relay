"""Locks TICK-JSON-ACOTADO: the failed-dev notice to the PM stays live.

`adapters/opencode/lanzar.py:_is_session_failed` parses the idle message
through `deadline_tick._json_acotado`; the R1/R2 prune removed that name and
`_reap_failed` stopped notifying (`test_dev_que_termina_sin_mensaje_deja_aviso_al_pm`
went red with no crash, since the AttributeError is swallowed). These locks
break if the name goes away again; parsing stays capped.
"""
import unittest

import launcher.deadline_tick as tick_plazo  # noqa: E402
from core import layout  # noqa: E402


class JsonAcotadoTest(unittest.TestCase):
    """The adapter's failed-session read keeps its bounded parse."""

    def test_stays_wired_as_tick_plazo(self):
        self.assertEqual(layout.MODULES["tick_plazo"], ("launcher", "deadline_tick"))
        self.assertTrue(callable(tick_plazo._json_acotado))

    def test_small_payload_parses_from_str_and_bytes(self):
        self.assertEqual(tick_plazo._json_acotado('{"outcome": "failed"}'),
                         {"outcome": "failed"})
        self.assertEqual(tick_plazo._json_acotado(b'{"a": 1}'), {"a": 1})

    def test_over_cap_returns_none_without_parsing(self):
        tope = tick_plazo._tick_json_max_bytes()
        self.assertIsNone(tick_plazo._json_acotado('{"x": "' + "y" * (tope + 1) + '"}'))


if __name__ == "__main__":
    unittest.main()
