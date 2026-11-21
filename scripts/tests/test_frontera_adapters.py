"""Candado de frontera entre adapters y núcleo (técnica WAKE-PUERTO R6).

1. Un adapter no carga a otro adapter: lo que sirve a varios harness vive en
   scripts/, y lo propio de un harness solo lo usa ese harness.
2. Los pasos de la vigilancia los encadena solo `vigilar.ciclo`: un adapter
   llama `ciclo` y no repite la secuencia (la tenían copiada los 3).
"""
import os
import re
import unittest

RAIZ = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ADAPTERS = os.path.join(RAIZ, "adapters")
PASOS = ("avisar_terminados", "reap_borrados", "vigilar_turnos",
         "barrer_forms_colgados", "avisar_busy_largo")


def _fuentes():
    for nombre in sorted(os.listdir(ADAPTERS)):
        carpeta = os.path.join(ADAPTERS, nombre)
        if not os.path.isdir(carpeta):
            continue
        for archivo in sorted(os.listdir(carpeta)):
            if archivo.endswith(".py"):
                ruta = os.path.join(carpeta, archivo)
                with open(ruta, encoding="utf-8") as f:
                    yield nombre, os.path.relpath(ruta, RAIZ), f.read()


class FronteraAdaptersTest(unittest.TestCase):
    def test_un_adapter_no_carga_a_otro(self):
        harness = {n for n in os.listdir(ADAPTERS)
                   if os.path.isdir(os.path.join(ADAPTERS, n))}
        malos = []
        for propio, ruta, src in _fuentes():
            for otro in harness - {propio}:
                patron = (rf"""["']\.\.["']\s*,\s*["']{otro}["']"""
                          rf"|adapters[./]{otro}\b")
                if re.search(patron, src):
                    malos.append(f"{ruta} carga adapters/{otro}")
        self.assertEqual(malos, [])

    def test_solo_vigilar_ciclo_encadena_los_pasos(self):
        malos = [f"{ruta}: vigilar.{p}" for _, ruta, src in _fuentes()
                 for p in PASOS if re.search(rf"\bvigilar\.{p}\(", src)]
        self.assertEqual(malos, [])


if __name__ == "__main__":
    unittest.main()
