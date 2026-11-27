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

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import install

RAIZ = Path(__file__).resolve().parents[2]


class EntradasDelRepoTest(unittest.TestCase):
    def test_enganches_versionados_coinciden_con_el_generador(self):
        desfasadas = []
        for relativa, contenido in install.entradas_enganches().items():
            ruta = RAIZ / relativa
            if not ruta.exists():
                continue  # el repo no versiona esa entrada: no es salida que pueda quedar atrás
            if not install.entrada_vigente(relativa, ruta.read_text(encoding="utf-8"), contenido):
                desfasadas.append(relativa)
        self.assertEqual(desfasadas, [], "regenera con: python3 scripts/install.py --replace .")


if __name__ == "__main__":
    unittest.main()
