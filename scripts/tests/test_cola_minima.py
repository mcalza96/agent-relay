"""Candado COLA-MINIMA (paso 9 de GATE-SIMPLE): la cola de gates solo tiene lo vivo.

Turnos, rota entre gestiones, `NIVEL`, `gate_transitorio`, el tipo `registro` y los
umbrales sin lector murieron con la fila única del merge. Este candado falla mientras
alguno de esos nombres exista como identificador en `scripts/` (definición, uso, import
o atributo); los textos de mensajes y comentarios no cuentan. Y `gate_cola.py` no crece.
"""
import ast
import sys
import unittest
from pathlib import Path

CANDADO_GLOBAL = True  # recorre scripts/: el gate incremental lo corre siempre
SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))

ELIMINADOS = frozenset({
    "_tomar_turno", "intentar_turno", "adquirir_turno", "liberar_turno", "soltar_turno",
    "con_turno", "_dir_turnos", "_ruta_turno", "_dueno_turno", "_cupos", "_TURNOS",
    "TURNOS_DIR_ENV", "NIVEL", "ROJO_CACHE", "gate_transitorio",
    "gate_reintentos_max", "registro_foto_vieja_max", "_ejecutar_medido",
    "_motor_encendido", "_fraccion_suite",
})
# `gate_cola.py` pasó de 790 a este tope (677); lo vivo (drenador, hijo, avisos, medición de
# recursos, guard SUITE-UNA-VEZ, entrada del merge) no baja de ahí sin otro paso.
# ESTRUCTURA-MOVER-SCRIPT-R2: el PO autoriza 678 por la línea que M5 agrega con
# `from core import paths as _paths` al mover el módulo (no hay import de core previo).
TOPE_LINEAS = 678


def _nombres(arbol: ast.AST):
    for n in ast.walk(arbol):
        if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            yield n.name, n.lineno
        elif isinstance(n, ast.Name):
            yield n.id, n.lineno
        elif isinstance(n, ast.Attribute):
            yield n.attr, n.lineno
        elif isinstance(n, ast.alias):
            yield (n.asname or n.name).split(".")[-1], getattr(n, "lineno", 0)
        elif isinstance(n, ast.arg):
            yield n.arg, n.lineno


class ColaMinimaTest(unittest.TestCase):
    def test_ningun_nombre_eliminado_existe_en_scripts(self):
        # Este archivo nombra los símbolos en ELIMINADOS: se salta a sí mismo.
        vivos = []
        for ruta in sorted(SCRIPTS.rglob("*.py")):
            if ruta == Path(__file__).resolve():
                continue
            arbol = ast.parse(ruta.read_text(encoding="utf-8"))
            vivos += [f"{ruta.relative_to(SCRIPTS)}:{linea} {nombre}"
                      for nombre, linea in _nombres(arbol) if nombre in ELIMINADOS]
        self.assertEqual(vivos, [], "maquinaria de la cola que debe seguir borrada")

    def test_gate_transitorio_no_existe(self):
        self.assertFalse((SCRIPTS / "gate_transitorio.py").exists())

    def test_la_cola_solo_tiene_merge_y_entrega(self):
        import gate_cola
        self.assertEqual(gate_cola.TIPOS, ("merge", "entrega"))
        with self.assertRaisesRegex(ValueError, "tipo de gate desconocido"):
            gate_cola.encolar("/tmp/app", sha="a" * 40, tipo="registro")

    def test_gate_cola_no_crece(self):
        lineas = len((SCRIPTS / "gate_cola.py").read_text(encoding="utf-8").splitlines())
        self.assertLessEqual(lineas, TOPE_LINEAS, f"gate_cola.py tiene {lineas} líneas")


if __name__ == "__main__":
    unittest.main()
