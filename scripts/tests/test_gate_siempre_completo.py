#!/usr/bin/env python3
"""GATE-SIEMPRE-COMPLETO: trinquete de la lista de candados del árbol real.

GATE-SIEMPRE: un test que recorra `scripts/` y no esté en `gate_siempre` deja
rojo este candado, con el MISMO detector que se usó para armar la lista. El
detector lee el AST: ni ejecuta tests ni confunde las cadenas del propio
candado con llamadas reales.

Los tests ya detectados al escribir el ticket que no entraron en la lista
están en `FUERA_DE_LISTA` (pasaron de 10 s o excedieron el presupuesto del
conjunto, que vive en `umbrales.gate_siempre_presupuesto_s`; ver el reporte con
los tiempos). Cualquier test NUEVO que recorra el árbol tiene que entrar en
`gate_siempre` o en esa lista con motivo. Por la regla T5 entra también todo
test que haya rechazado una entrega sin ser del ticket, aunque no recorra el
árbol.
"""
from __future__ import annotations

import ast
import sys
import tomllib
import unittest
from pathlib import Path

AQUI = Path(__file__).resolve().parent
RAIZ = AQUI.parent.parent
sys.path.insert(0, str(RAIZ / "scripts"))  # como test_cola_minima: el núcleo
import core.thresholds as umbrales  # noqa: E402

RAICES = frozenset({"SCRIPTS", "RAIZ", "REPO"})
PISTAS = (".rglob(", ".glob(", ".walk(", "ls-files", "arbol_real.",
          "produccion(", "deuda(")

FUERA_DE_LISTA = frozenset({
    # > 10 s medidos: se optimizan aparte, no se sube el tope.
    "scripts/tests/integration/gate/test_frontera.py",
    "scripts/tests/unit/dist/test_frontera_cero_enganche.py",
    # El conjunto de los que sí caben ya supera el presupuesto restante.
    "scripts/tests/test_cola_ruta_en_core.py",
    "scripts/tests/test_entrega_clase_por_ticket.py",
    "scripts/tests/test_frontera_rename_no_crece.py",
    "scripts/tests/test_lanzar_por_ruta.py",
    "scripts/tests/unit/worktree/test_transicion_unica.py",
    "scripts/tests/unit/worktree/test_tecnica_directa.py",
    "scripts/tests/integration/gate/test_suite_paralela.py",
    "scripts/tests/integration/gate/test_tope_al_mergear.py",
    "scripts/tests/integration/launcher/test_carga_maquina.py",
    "scripts/tests/test_gate_worker_log.py",
    "scripts/tests/test_merge_precheck_fuera_de_fila.py",
    "scripts/tests/test_merge_un_camino.py",
    "scripts/tests/test_motor_lector_unico.py",
    "scripts/tests/unit/cli/test_fondo_a_eventos.py",
    "scripts/tests/unit/core/test_fondo_path.py",
    "scripts/tests/unit/gate/test_frontera_cero_capa.py",
    "scripts/tests/unit/gate/test_frontera_cero_cierre.py",
    "scripts/tests/unit/gate/test_suite_sin_hijos_sueltos.py",
    "scripts/tests/unit/messaging/test_sistema_sin_respuesta.py",
    "scripts/tests/unit/observe/test_frontera_cero_rol.py",
    "scripts/tests/unit/observe/test_pulso_relojes.py",
    "scripts/tests/unit/wakeup/test_asistente_dueno.py",
    "scripts/tests/unit/wakeup/test_roles_al_llamar.py",
    "scripts/tests/unit/wakeup/test_umbrales.py",
    "scripts/tests/unit/worktree/test_motor_registrar.py",
    "scripts/tests/unit/worktree/test_ruteo_por_clase.py",
})


def recorre_el_arbol(texto: str) -> bool:
    """¿Este fuente de test recorre el árbol real? Una pasada por el AST."""
    if not any(pista in texto for pista in PISTAS):
        return False
    arbol = ast.parse(texto)
    for nodo in ast.walk(arbol):
        if not isinstance(nodo, ast.Call):
            continue
        func = nodo.func
        nombre = (func.attr if isinstance(func, ast.Attribute)
                  else func.id if isinstance(func, ast.Name) else "")
        nombres = {n.id for n in ast.walk(nodo) if isinstance(n, ast.Name)}
        if nombre in ("rglob", "glob", "walk") and nombres & RAICES:
            return True
        if nombre in ("archivos", "violaciones_reales") and "arbol_real" in nombres:
            return True
        if nombre in ("produccion", "deuda") and nombres & RAICES:
            return True
        if any(isinstance(a, ast.Constant) and a.value == "ls-files"
               for a in ast.walk(nodo)):
            return True
    return False


def detectadas(carpeta=None) -> set:
    """Tests (`*.py` bajo la carpeta) que recorren el árbol, relativos a ella."""
    base = Path(carpeta).resolve() if carpeta else AQUI
    return {p.relative_to(base).as_posix() for p in base.rglob("test*.py")
            if p.name != Path(__file__).name
            and recorre_el_arbol(p.read_text(encoding="utf-8"))}


def configuradas() -> set:
    """`gate_siempre` de la config del proyecto, sin clave => vacío."""
    with open(RAIZ / ".agent-relay" / "proyecto.toml", "rb") as f:
        datos = tomllib.load(f)
    tabla = datos.get("project")
    if isinstance(tabla, dict):
        datos = {**tabla, **datos}
    return set(datos.get("gate_siempre") or ())


class GateSiempreCompletoTest(unittest.TestCase):
    def test_nuevo_que_recorre_el_arbol_esta_en_la_lista(self):
        detectadas_reales = {"scripts/tests/" + r for r in detectadas()}
        olvidadas = detectadas_reales - (configuradas() | FUERA_DE_LISTA)
        self.assertEqual(olvidadas, set(),
                         "tests del árbol sin gate_siempre ni motivo de exclusión")

    def test_los_candados_nombrados_estan_en_la_lista(self):
        self.assertTrue({
            "scripts/tests/test_cola_minima.py",
            "scripts/tests/test_main_una_fuente.py",
            "scripts/tests/test_estructura.py",
        } <= configuradas())

    def test_el_detector_ve_rglob_arbol_real_y_ls_files(self):
        self.assertTrue(recorre_el_arbol('for p in SCRIPTS.rglob("*.py"): pass\n'))
        self.assertTrue(recorre_el_arbol("arbol_real.violaciones_reales()\n"))
        self.assertTrue(recorre_el_arbol('subprocess.run(["git", "ls-files"])\n'))

    def test_el_detector_ignora_un_test_sin_recorrido(self):
        self.assertFalse(recorre_el_arbol(
            "import unittest\nclass T(unittest.TestCase):\n"
            "    def test_ok(self):\n        self.assertEqual(1, 1)\n"))

    def test_presupuesto_del_conjunto_cabe_bajo_el_tope_del_paso(self):
        # El número vive en umbrales (REGLAS-ENTREGA-COMPLETAS), no aquí.
        self.assertLess(umbrales.gate_siempre_presupuesto_s,
                        umbrales.POR_DEFECTO["reglas_entrega_s"])

    def test_las_rutas_configuradas_existen(self):
        inexistentes = [r for r in configuradas() if not (RAIZ / r).is_file()]
        self.assertEqual(inexistentes, [])


if __name__ == "__main__":
    unittest.main()
