"""Candado 3 (HARNESS-PUERTO): tope de 1.000 lineas por archivo del nucleo.

Ningun archivo de `scripts/` (salvo `scripts/tests/`: los candados prueban,
no hacen politica) pasa de 1.000 lineas. Las excepciones de hoy viven en
`scripts/tope-nucleo.txt` (`ruta:tope`) y la lista solo puede achicarse
(mismo patron que `scripts/trinquete.py`, que lo aplica a tests rojos): el
test falla si un archivo pasa su tope, si baja del tope sin bajarlo en la
lista, o si ya cabe en 1.000 (hay que sacarlo). Determinista, sin fixtures
ni procesos.
"""
import os
import unittest

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
LISTA = os.path.join(SCRIPTS, "tope-nucleo.txt")
TOPE = 1000

# Candado global: recorre scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True


def excepciones():
    topes = {}
    with open(LISTA, encoding="utf-8") as f:
        for linea in f:
            linea = linea.strip()
            if not linea or linea.startswith("#"):
                continue
            ruta, tope = linea.rsplit(":", 1)
            topes[ruta] = int(tope)
    return topes


def lineas(ruta):
    with open(ruta, encoding="utf-8") as f:
        return len(f.readlines())


def archivos_nucleo():
    out = []
    for raiz, dirs, ficheros in os.walk(SCRIPTS):
        dirs[:] = sorted(d for d in dirs
                         if d != "tests" and not d.startswith(".") and d != "__pycache__")
        for fn in sorted(ficheros):
            if fn.endswith(".py"):
                out.append(os.path.join(raiz, fn))
    return out


class TopeNucleoTest(unittest.TestCase):
    def test_tope_y_lista_que_solo_achica(self):
        repo = os.path.join(SCRIPTS, "..")
        topes = excepciones()
        for ruta, tope in topes.items():
            self.assertTrue(tope > TOPE, f"{ruta}: el tope {tope} ya cabe en 1.000, saca la excepcion")
        fallos = []
        for ruta in archivos_nucleo():
            rel = os.path.relpath(ruta, repo)
            n = lineas(ruta)
            if rel in topes:
                if n > topes[rel]:
                    fallos.append(f"{rel}: {n} lineas pasan el tope {topes[rel]}")
                elif n < topes[rel]:
                    fallos.append(f"{rel}: bajo a {n} lineas, baja el tope en tope-nucleo.txt")
                elif n <= TOPE:
                    fallos.append(f"{rel}: ya cabe en 1.000, saca la excepcion")
            elif n > TOPE:
                fallos.append(f"{rel}: {n} lineas pasan de 1.000 sin excepcion")
        self.assertEqual(fallos, [], "candado 3:\n" + "\n".join(fallos))


if __name__ == "__main__":
    unittest.main()
