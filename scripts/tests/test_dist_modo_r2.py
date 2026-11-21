"""Candado DIST-MODO-R2-M1167 (revision tecnica claude M-1167, PR 146).

`modoRelay`/`ejecutableRelay` lanzan con relay desconocido o sin pyz
(R2). Dos llamadores JS quedaban sin envolver: el `relayCmdPara` del
`setInterval` de 60 s en inbox.js y el DETENER del setup de guard.js.
Sin envolver, el primero lanza dentro del intervalo y el segundo hace
que el setup rechace y el guard no cargue en silencio.

Unitario (protocolo del dueno): solo lee las fuentes y afirma
estructura, sin git, node ni CLI y sin importar otros modulos.
"""
import re
import unittest
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent.parent
INBOX = RAIZ / "adapters" / "opencode" / "inbox.js"
GUARD = RAIZ / "adapters" / "opencode" / "guard.js"


def envuelto_en_try(cuerpo, llamada):
    """La llamada ocurre entre un `try {` y su `} catch` (igual que la
    linea del wake en inbox.js). Doble estatico: no ejecuta el JS."""
    i_try = cuerpo.find("try {")
    i_call = cuerpo.find(llamada)
    i_catch = cuerpo.find("} catch", i_call)
    return 0 <= i_try < i_call < i_catch


class InboxIntervaloTest(unittest.TestCase):
    def test_reap_del_intervalo_atrapa_igual_que_el_wake(self):
        src = INBOX.read_text(encoding="utf-8")
        m = re.search(r"setInterval\(\(\) => \{(?P<cuerpo>.*?)\}, 60_000\)",
                      src, re.S)
        self.assertIsNotNone(m, "setInterval de 60 s ausente en inbox.js")
        cuerpo = m.group("cuerpo")
        self.assertIn("relayCmdPara", cuerpo)
        self.assertTrue(
            envuelto_en_try(cuerpo, 'relayCmdPara(PROJECT, RELAY, "despertar", "--reap"'),
            "el reap del intervalo debe ir en try/catch como el wake")

    def test_punto_unico_intacto(self):
        src = INBOX.read_text(encoding="utf-8")
        self.assertIn('import { relayCmdPara } from "../lib/relay.js"', src)


class GuardDetenerTest(unittest.TestCase):
    def _preambulo(self, src):
        i_setup = src.find("setup: async")
        self.assertGreaterEqual(i_setup, 0, "setup ausente en guard.js")
        i_hook = src.find("await ctx.tool.hook", i_setup)
        self.assertGreater(i_hook, i_setup, "hook ausente tras el setup")
        return src[i_setup:i_hook]

    def test_detener_envuelto_y_con_aviso_de_config(self):
        src = GUARD.read_text(encoding="utf-8")
        pre = self._preambulo(src)
        self.assertIn("detener-preview", pre)
        self.assertTrue(envuelto_en_try(pre, "relayCmdPara"),
                        "DETENER debe calcularse dentro de try/catch")
        i_catch = pre.find("} catch", pre.find("relayCmdPara"))
        aviso = pre[i_catch:i_catch + 400]
        self.assertIn("DETENER =", aviso, "el catch debe dejar DETENER usable")
        self.assertIn("relay", aviso, "el aviso debe nombrar el error")
        self.assertIn(".scrum.toml", aviso, "el aviso debe apuntar a la config")

    def test_punto_unico_intacto(self):
        src = GUARD.read_text(encoding="utf-8")
        self.assertIn('import { relayCmdPara } from "../lib/relay.js"', src)


if __name__ == "__main__":
    unittest.main()
