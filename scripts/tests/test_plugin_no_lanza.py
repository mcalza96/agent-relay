#!/usr/bin/env python3
"""PLUGIN-NO-LANZA · el plugin de opencode no lanza procesos ni tiene reloj.

Candado estático: `inbox.js` no nombra el lanzador ni tiene un spawn. Desde
FONDO-A-EVENTOS parte 5 tampoco tiene `setInterval` ni dispara el reap: el
despertar lo lanza `inbox.send` y terminado/inactividad del dev los vigila su
drenador (`scripts/drenador_dev.py`). Un reloj en el plugin corre una vez por
cada instancia que el servidor conserva (41 el 2026-11-26), así que no vuelve.
"""
import os
import re
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
INBOX_JS = os.path.realpath(os.path.join(HERE, "../../adapters/opencode/inbox.js"))


class EstaticoTest(unittest.TestCase):
    def _js(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            return f.read()

    def test_inbox_js_no_nombra_ni_lanza_el_lanzador(self):
        js = self._js()
        for prohibido in ("lanzar.py", 'run("python3"', "LANZAR", "esLider",
                          "barridoRuta", "tieneAgentesOpenCode", "lanzarKick",
                          "armarCola", "watch(qdir", "createHash", "linkSync",
                          "BARRIDO_TTL_S", "spawn"):
            self.assertNotIn(prohibido, js, prohibido)

    def test_el_plugin_no_tiene_reloj_ni_reap(self):
        js = self._js()
        self.assertIsNone(re.search(r"\bset(Interval|Timeout)\s*\(", js),
                          "inbox.js volvió a tener un reloj: el fondo va por eventos")
        self.assertNotIn("--reap", js)
        self.assertNotIn("watch(", js)


if __name__ == "__main__":
    unittest.main()
