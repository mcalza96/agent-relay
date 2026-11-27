#!/usr/bin/env python3
"""SUITE-SIN-HIJOS: un solo predicado fail-closed, ningún proceso suelto.

Candados del ticket:
1. Lanzador por lanzador, con `unittest` cargado y sin `SCRUM_TEST_REPO`: ni
   `proyectos.suelto` ni `drenaje_fondo.lanzar` llaman a su doble. El reporte
   trae la verificación literal con `python3 -c` sin importar `tests`.
2. Un punto de edición: ningún `.py` de `scripts/` fuera de `gestion.py` lee
   `TEST_REPO_ENV` para decidir si lanza ni consulta `unittest`/`pytest` en
   `sys.modules`.
3. Regresión del síntoma: `inbox.send` sobre una gestión temporal no deja
   `costo-fondo.jsonl` y no invoca a `proyectos.suelto`.
"""
import glob
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(HERE)
sys.path.insert(0, SCRIPTS)
import drenaje_fondo  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import proyectos  # noqa: E402

# Candado global: recorre scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True


class LanzadorPorLanzadorTest(unittest.TestCase):
    """Equivalente en proceso del `python3 -c` del candado 1 (sin hijos sueltos)."""

    def test_unittest_sin_variable_no_lanza_nada(self):
        lanzados = []
        with mock.patch.dict(os.environ, {gestion.TEST_REPO_ENV: ""}), \
             mock.patch.object(proyectos.subprocess, "Popen",
                               side_effect=lambda a, **kw: lanzados.append(("popen", a))):
            self.assertTrue(gestion.en_suite())
            proyectos.suelto("lanzar", "/tmp/x",
                             lanzar=lambda a, **kw: lanzados.append(("suelto", a)))
            drenaje_fondo.lanzar("/tmp/x",
                                 popen=lambda a, **kw: lanzados.append(("drenar", a)))
        self.assertEqual(lanzados, [])


class UnPuntoDeEdicionTest(unittest.TestCase):
    def test_fora_de_gestion_python_no_decide_suite_por_su_cuenta(self):
        decisiones = (
            "os.environ.get(gestion.TEST_REPO_ENV",
            "os.environ.get(TEST_REPO_ENV",
            '"unittest" in sys.modules',
            '"pytest" in sys.modules',
        )
        for ruta in sorted(glob.glob(os.path.join(SCRIPTS, "*.py"))):
            if os.path.basename(ruta) == "gestion.py":
                continue
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
            for patron in decisiones:
                self.assertNotIn(patron, texto, f"{ruta}: {patron}")


class RegresionDelSintomaTest(unittest.TestCase):
    def test_inbox_send_no_deja_costo_fondo_ni_lanza_proceso(self):
        with tempfile.TemporaryDirectory() as base:
            os.makedirs(os.path.join(base, "inbox"), exist_ok=True)
            lanzados = []
            with mock.patch.object(gestion, "en_suite", return_value=True), \
                 mock.patch.object(proyectos.subprocess, "Popen",
                                   side_effect=lambda a, **kw: lanzados.append((a, kw))), \
                 mock.patch.object(inbox.al_dueno, "asistente", return_value="claude"):
                inbox.send(base, "PM-a", "PO", "[encargo] lanza el siguiente")
            self.assertEqual(lanzados, [])
            self.assertFalse(os.path.exists(
                os.path.join(base, ".sesiones", "costo-fondo.jsonl")))


class ProduccionSinUnittestTest(unittest.TestCase):
    """EVENTOS-SIN-RELOJ P1a: si producción carga unittest, `en_suite()` da True y los
    eventos no lanzan nada (07:59-10:1x del 2026-11-27, pedidos y gates varados)."""

    def test_ningun_modulo_de_produccion_importa_unittest_al_cargarse(self):
        import ast
        raiz = os.path.dirname(SCRIPTS)
        rutas = [r for d in ("scripts", "adapters")
                 for r in glob.glob(os.path.join(raiz, d, "**", "*.py"), recursive=True)
                 if os.sep + "tests" + os.sep not in r]
        malos = []
        for ruta in rutas:
            with open(ruta, encoding="utf-8") as f:
                cuerpo = ast.parse(f.read()).body
            for n in cuerpo:
                mods = ([a.name for a in n.names] if isinstance(n, ast.Import)
                        else [n.module or ""] if isinstance(n, ast.ImportFrom) else [])
                if any(m.split(".")[0] in ("unittest", "pytest") for m in mods):
                    malos.append(f"{os.path.relpath(ruta, raiz)}:{n.lineno}")
        self.assertEqual(malos, [])


if __name__ == "__main__":
    unittest.main()
