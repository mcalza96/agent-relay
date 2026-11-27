"""Candados GATE-RESULTADO-UNICO: sin resultados no es verde, con JUnit declarado.

Un solo predicado (`dw_gate.verde`) para la caché por árbol y la vía sin
regate: una completa con `tests: null` y `junit` declarado no marca ni se
reutiliza. Sin `junit` el gate da error y no deja veredicto (JUNIT-OBLIGATORIO).
Todo con dobles: ni suite real ni gestión real.
"""
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402
from dw import contrato  # noqa: E402
import gate_cola  # noqa: E402

SHA = "a" * 40
TREE = "t" * 40
G = "b" * 40
MAIN = "c" * 40
MB = "1" * 40
CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        self.config(junit=True)
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.gates = self.gestion / ".sesiones" / dw_gate.GATES
        self.cola = self.gestion / ".sesiones" / gate_cola.COLA
        self.pr = 371

    def config(self, junit=True):
        lineas = [f'gestion = "{self.gestion}"',
                  'gate = "python3 -m unittest discover -s scripts/tests"']
        if junit:
            lineas.append('junit = "reports/junit.xml"')
        Path(self.project, ".scrum.toml").write_text("\n".join(lineas) + "\n")

    def _git(self, project, *args):
        a = list(args)
        if a[:1] == ["rev-parse"] and a[1].endswith("^{tree}"):
            return TREE
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        if a[:1] == ["rev-parse"] and a[1] == "refs/remotes/origin/main":
            return MAIN
        if a[:1] == ["merge-base"]:
            return MB
        if a[:1] == ["diff"]:
            return ""
        raise AssertionError(f"git inesperado: {a}")

    def _ancestor(self, project, older, newer):
        return True

    def _fila(self, **campos):
        fila = {"proyecto": os.path.basename(os.path.abspath(self.project)),
                "sha": SHA, "pr": self.pr}
        fila.update(campos)
        with self.gates.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def _filas(self):
        if not self.gates.is_file():
            return []  # el error de configuración no deja fila de resultado
        return [json.loads(l) for l in self.gates.read_text(encoding="utf-8").splitlines() if l.strip()]

    def _correr(self, codigo=0, politica=None, salida=""):
        """Corre el gate real con la suite doblada; devuelve (mensaje, fila)."""
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, politica, salida)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            try:
                dw_gate.gate(self.project, SHA, ticket="GATE-RESULTADO-UNICO", pr=self.pr)
                mensaje = None
            except ValueError as exc:
                mensaje = str(exc)
        filas = self._filas()
        return mensaje, (filas[-1] if filas else None)


class PredicadoTest(Fixture):
    def test_verde_rechaza_completa_sin_conteo_y_acepta_sin_capacidad(self):
        self.assertTrue(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                       "modo": "completa", "tests": CONTEO}))
        self.assertTrue(dw_gate.verde({"resultado": "ok-incremental", "sha": SHA,
                                       "tests": CONTEO}))
        self.assertTrue(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                       "modo": "completa", "tests": None,
                                       "sin": ["resultados"]}))
        self.assertFalse(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                        "modo": "completa", "tests": None}))
        self.assertFalse(dw_gate.verde({"resultado": "cache", "sha": SHA, "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "rojo", "sha": SHA, "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "ok", "tests": CONTEO}))

    def test_junit_ausente_es_rojo_sin_resultados(self):
        mensaje, fila = self._correr(0, (None, ["junit declarado y no generado"]))
        self.assertIn("sin resultados", mensaje)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["motivo"], "sin-resultados")
        self.assertIsNone(fila["tests"])
        self.assertFalse(dw_gate.verde(fila))
        self.assertFalse((self.gitdir / "scrum-gate-verde").exists())

    def test_verde_toma_el_conteo_del_junit(self):
        resumen = {"tests": 3, "fallos": 0, "fallidos": 0, "errores": 0, "saltados": 0,
                   "nombres": [], "flaky": 0, "lentos": []}
        mensaje, fila = self._correr(0, (resumen, []))
        self.assertIsNone(mensaje)
        self.assertEqual((fila["resultado"], fila["tests"]), ("ok", CONTEO))
        self.assertIn(TREE, (self.gitdir / "scrum-gate-verde").read_text().split())


class ContratoTest(Fixture):
    def test_declara_resultados_solo_con_junit(self):
        self.assertTrue(dw_gate._declara_resultados(self.project))
        self.config(junit=False)
        self.assertFalse(dw_gate._declara_resultados(self.project))
        self.assertEqual(contrato.junit(self.project), None)

    def test_sin_junit_es_error_y_no_deja_resultado(self):
        # Candado 1 JUNIT-OBLIGATORIO: sin capacidad el gate no dice ok/rojo.
        self.config(junit=False)
        mensaje, _ = self._correr(0, None, "cola del log\n")
        self.assertIn("junit", mensaje)
        self.assertIn(".scrum.toml", mensaje)
        self.assertEqual(self._filas(), [])


class ReutilizacionTest(Fixture):
    def test_fila_historica_no_se_reutiliza_por_arbol(self):
        (self.gitdir / "scrum-gate-verde").write_text(TREE + "\n")
        self._fila(resultado="ok", modo="completa", tree=TREE, tests=None,
                   duracion_s=0, gate_base=G)
        with patch.object(dw_gate, "git", side_effect=self._git):
            self.assertFalse(dw_gate._verdes(self.project, TREE))

    def test_fila_historica_no_se_reutiliza_por_sin_regate(self):
        self._fila(resultado="ok", modo="completa", tree=TREE, tests=None,
                   gate_base=G, duracion_s=0)
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_ancestor", side_effect=self._ancestor):
            self.assertIsNone(dw_gate._gate_base_de(self.project, self.pr, SHA))
            self.assertEqual(dw_gate._via_sin_regate(self.project, self.pr, SHA, MAIN)[:2],
                             (False, "sin-gate"))

    def test_verde_lo_usan_el_arbol_y_la_via_sin_regate(self):
        (self.gitdir / "scrum-gate-verde").write_text(TREE + "\n")
        self._fila(resultado="ok", modo="completa", tree=TREE, tests=CONTEO,
                   gate_base=G)
        with patch.object(dw_gate, "verde", wraps=dw_gate.verde) as spy, \
             patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_ancestor", side_effect=self._ancestor):
            self.assertTrue(dw_gate._verdes(self.project, TREE))
            self.assertEqual(dw_gate._via_sin_regate(self.project, self.pr, SHA, MAIN)[:2],
                             (True, G))
        self.assertGreater(spy.call_count, 0)


if __name__ == "__main__":
    unittest.main()
