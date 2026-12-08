"""ENTRADAS-DEL-REPO: los enganches generados que el repo versiona siguen al día con install.py.

La 564 cambió `install._stub` (createGuard → crear) sin regenerar los plugins del
propio repo; `prepare` exige `install --check` y bloqueó todo lanzamiento desde
main (CUELLOS 2026-11-27 16:20). Este candado corre en todo gate, incluido el del
árbol fusionado de `mergear`, y falla en cuanto un cambio del generador deja
atrás a su salida versionada.
"""
from pathlib import Path
import sys
import unittest

import dist.install as install

RAIZ = Path(__file__).resolve().parents[4]


class EntradasDelRepoTest(unittest.TestCase):
    def test_enganches_versionados_coinciden_con_el_generador(self):
        desfasadas = []
        for relativa, contenido in install.entradas_enganches().items():
            ruta = RAIZ / relativa
            if not ruta.exists():
                continue  # el repo no versiona esa entrada: no es salida que pueda quedar atrás
            if not install.entrada_vigente(relativa, ruta.read_text(encoding="utf-8"), contenido):
                desfasadas.append(relativa)
        self.assertEqual(desfasadas, [], "regenera con: python3 scripts/relay.py install --replace .")

    def test_un_test_js_del_adapter_nunca_es_plugin(self):
        self.assertEqual([r for r in install.entradas_enganches() if r.endswith(".test.js")], [])


if __name__ == "__main__":
    unittest.main()
