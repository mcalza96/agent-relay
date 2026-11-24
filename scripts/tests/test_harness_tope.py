"""Candado 3 (HARNESS-PUERTO): tope de 1.000 lineas por archivo del nucleo.

Ningun archivo de `scripts/` (salvo `scripts/tests/`: los candados prueban,
no hacen politica) pasa de 1.000 lineas. Las excepciones de hoy viven en
`scripts/tope-nucleo.txt` (`ruta:tope`).

TOPE-AL-MERGEAR: el test ya NO falla cuando un archivo queda bajo su tope
(incluido bajo 1.000 con excepcion): quien baja el tope es el flujo, que
ajusta `tope-nucleo.txt` en la misma PR antes del gate. El test solo pone
rojo lo que el flujo no puede arreglar solo: un archivo sobre su tope, un
archivo sobre 1.000 sin excepcion, o una excepcion cuyo tope ya cabe en
1.000. Determinista: `archivos_nucleo` lee solo lo versionado
(`git ls-files`); un .py no versionado que otro test deje en `scripts/`
no cambia el veredicto.
"""
import os
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from integracion import integracion  # noqa: E402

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


def archivos_nucleo(scripts=SCRIPTS):
    """Todos los .py versionados de scripts/ salvo tests/.

    TOPE-AL-MERGEAR: `git ls-files`, no el walk del disco. El walk veia
    cualquier .py no versionado que un test dejara en `scripts/` durante la
    suite y el veredicto dejaba de ser funcion del arbol (mismo tree, rojo
    y verde en corridas seguidas). Sin git (o si falla), cae al walk de
    antes para no romper corridas fuera de un repo.
    """
    versionados = _versionados(scripts)
    if versionados is not None:
        repo = os.path.dirname(os.path.abspath(scripts))
        return [os.path.join(repo, rel) for rel in versionados]
    out = []
    for raiz, dirs, ficheros in os.walk(scripts):
        dirs[:] = sorted(d for d in dirs
                         if d != "tests" and not d.startswith(".") and d != "__pycache__")
        for fn in sorted(ficheros):
            if fn.endswith(".py"):
                out.append(os.path.join(raiz, fn))
    return out


def _versionados(scripts):
    """Rutas `scripts/...` versionadas con .py fuera de tests/, o None sin git."""
    try:
        proc = subprocess.run(["git", "-C", scripts, "ls-files"],
                              capture_output=True, text=True, timeout=60)
    except (OSError, ValueError):
        return None
    if proc.returncode:
        return None
    rels = []
    for linea in proc.stdout.splitlines():
        linea = linea.strip()
        if not linea.endswith(".py"):
            continue
        if linea == "tests" or linea.startswith("tests/"):
            continue
        rels.append("scripts/" + linea)
    return sorted(rels)


def veredicto(topes, tamanos):
    """Fallos del candado 3 como lista de mensajes (vacia = verde).

    Puro y testeable sin disco: `topes` es ruta->tope (tope-nucleo.txt) y
    `tamanos` es ruta->lineas. Solo falla lo que el flujo no arregla solo:
    sobre el tope, sobre 1.000 sin excepcion, o excepcion con tope <= 1.000.
    Quedar bajo el tope (incluido bajo 1.000 con excepcion) es verde: el
    flujo baja el tope en la misma PR antes del gate.
    """
    fallos = []
    for ruta in sorted(topes):
        tope = topes[ruta]
        if tope <= TOPE:
            fallos.append(f"{ruta}: el tope {tope} ya cabe en 1.000, saca la excepcion")
    for ruta in sorted(tamanos):
        n = tamanos[ruta]
        if ruta in topes:
            if n > topes[ruta]:
                fallos.append(f"{ruta}: {n} lineas pasan el tope {topes[ruta]}")
        elif n > TOPE:
            fallos.append(f"{ruta}: {n} lineas pasan de 1.000 sin excepcion")
    return fallos


@integracion
class TopeNucleoTest(unittest.TestCase):
    def test_tope_y_lista_que_solo_achica(self):
        repo = os.path.join(SCRIPTS, "..")
        topes = excepciones()
        tamanos = {}
        for ruta in archivos_nucleo():
            rel = os.path.relpath(ruta, repo)
            tamanos[rel] = lineas(ruta)
        self.assertEqual(veredicto(topes, tamanos), [], "candado 3:\n")


if __name__ == "__main__":
    unittest.main()
