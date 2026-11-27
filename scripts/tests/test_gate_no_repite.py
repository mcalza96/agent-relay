"""Candados GATE-NO-REPITE: rojo real por árbol, `--regate`, head movido y conteo.

Todo con dobles (protocolo-tests M-49): `git`, `_commit`, `_verificar_gate` y
`pr_watch` son falsos; reales son `gate()`, `repite.*`, `_gate_reutilizado` y
`gate_cola._ejecutar` (lectura/escritura de gates.jsonl en tempdirs). El candado
extra usa el JUnit del ecosistema falso (`fixtures/eco_falso`), no unittest.
"""
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))
from dw import fallos  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
from dw import repite as dw_repite  # noqa: E402
import gate_cola  # noqa: E402
import pulso  # noqa: E402

TREE = "a" * 40
OLD = "b" * 40
SHA = "c" * 40
ORIGEN = "d" * 40
G = "e" * 40
MAIN = "f" * 40
HEAD = "0" * 40
ACTUAL = "9" * 40
CONTEO_VIEJO = {"corridos": 2299, "fallidos": 0, "errores": 0, "saltados": 1}
CONTEO_ACTUAL = {"corridos": 2322, "fallidos": 0, "errores": 0, "saltados": 1}
NOMBRES = ["eco > ejemplo_falla"]

# Formato que emite `fixtures/eco_falso/correr.sh` (sh, sin Python como sujeto).
JUNIT_ECO = ('<?xml version="1.0"?><testsuite name="eco_falso" tests="2">'
             '  <testcase classname="eco" name="ejemplo_ok" time="0.001"/>\n'
             '  <testcase classname="eco" name="ejemplo_falla" time="0.001">'
             '<failure message="fallo"/></testcase>\n</testsuite>\n')


class NoRepiteTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.proyecto = base / "app"
        self.proyecto.mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.scratch = base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        self.config()
        (self.scratch / "resultados.xml").write_text(JUNIT_ECO, encoding="utf-8")

    def config(self):
        (self.proyecto / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'junit = "reports/junit.xml"\n', encoding="utf-8")

    @property
    def gates(self):
        return self.gestion / ".sesiones" / "gates.jsonl"

    def filas(self):
        if not self.gates.exists():
            return []
        return [json.loads(l) for l in self.gates.read_text(encoding="utf-8").splitlines() if l.strip()]

    def _fila(self, **campos):
        fila = {"inicio": "2026-11-26T00:00:00-03:00",
                "proyecto": self.proyecto.name, "sha": SHA, "tree": TREE}
        fila.update(campos)
        with self.gates.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def politica(self):
        return fallos._leer_junit(str(self.scratch), "resultados.xml", str(self.proyecto))

    def _git(self, project, *args):
        if args[:1] == ("rev-parse",):
            if args[1].endswith("^{tree}"):
                return TREE
            if "--git-common-dir" in args:
                return str(self.gitdir)
        if args[:1] == ("merge-base",):
            return G
        raise AssertionError(f"git inesperado: {args!r}")

    def _correr_gate(self, sha=SHA, regate=None):
        """Una corrida real de `gate()` con el JUnit del ecosistema falso."""
        llamadas = []

        def verificar(*_a, **_k):
            llamadas.append(sha)
            return 1, self.politica(), "Ran 2 tests\nFAILED (failures=1)\n"

        parches = (
            patch.object(dw_gate, "git", side_effect=self._git),
            patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s),
            patch.object(dw_gate, "_carga_1m", return_value=0.0),
            patch.object(dw_gate, "_verificar_gate", side_effect=verificar),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
        )
        for parche in parches:
            parche.start()
        try:
            with self.assertRaises(ValueError):
                dw_gate.gate(str(self.proyecto), sha, regate=regate)
        finally:
            for parche in reversed(parches):
                parche.stop()
        return llamadas

    def _correr_gate_verde(self):
        """Un `gate()` sobre árbol verde: vuelve el SHA sin correr la suite."""
        llamadas = []

        def verificar(*_a, **_k):
            llamadas.append(SHA)
            raise AssertionError("no debe correr la suite")

        parches = (
            patch.object(dw_gate, "git", side_effect=self._git),
            patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s),
            patch.object(dw_gate, "_carga_1m", return_value=0.0),
            patch.object(dw_gate, "_verificar_gate", side_effect=verificar),
            patch.object(dw_gate.sys, "stdout", new=io.StringIO()),
        )
        for parche in parches:
            parche.start()
        try:
            vuelve = dw_gate.gate(str(self.proyecto), SHA, etapa="mergear")
        except ValueError as exc:
            self.fail(f"gate en rojo cacheado sobre un árbol con verde posterior: {exc}")
        finally:
            for parche in reversed(parches):
                parche.stop()
        self.assertEqual(vuelve, SHA)
        return llamadas

    # Candado 1 + candado extra (ecosistema falso, sin unittest como sujeto).
    def test_segundo_arbol_rojo_no_corre_la_suite(self):
        self.assertEqual(len(self._correr_gate()), 1)
        self.assertEqual(self.filas()[-1]["fallos"], NOMBRES)
        self.assertEqual(self.filas()[-1]["resultado"], "rojo")
        # Otro pedido, otro SHA, el MISMO árbol: no vuelve a correr.
        self.assertEqual(len(self._correr_gate(sha=ORIGEN)), 0)
        fila = self.filas()[-1]
        self.assertEqual((fila["resultado"], fila["modo"], fila["origen"]),
                         ("rojo", "cache", SHA))
        self.assertEqual(fila["tests"]["corridos"], 2)

    def test_rojo_de_infraestructura_si_se_vuelve_a_correr(self):
        self._fila(sha=ORIGEN, tree=TREE, tests=None, fallos=[], motivo="sin-resultados")
        self._fila(sha=ORIGEN, tree=TREE, tests=None, fallos=[], motivo="tope")
        self.assertEqual(len(self._correr_gate()), 1)
        self.assertEqual(self.filas()[-1]["modo"], "completa")

    # Candado 2: `--regate` force y deja el motivo.
    def test_regate_fuerza_la_suite_y_deja_el_motivo(self):
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES)
        self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=[])
        (self.gitdir / "scrum-gate-verde").write_text(TREE + "\n", encoding="utf-8")
        self.assertEqual(len(self._correr_gate(regate="flake sospechoso")), 1)
        fila = self.filas()[-1]
        self.assertEqual(fila["regate"], "flake sospechoso")
        self.assertIn("flake sospechoso", fila["motivo"])
        self.assertEqual(fila["modo"], "completa")

    # Candado 3: head movido → fila `reemplazado`, sin devolución ni suite.
    def test_head_movido_no_cuenta_como_devolucion(self):
        pedido = {"project": str(self.proyecto), "pr": 7, "ticket": "T-1",
                  "tipo": "registro", "observado": {"pr_head": HEAD}}
        with patch("pr_watch.pull_identity", return_value={"pr_head": ACTUAL}), \
             patch.object(dw_gate, "git", side_effect=self._git):
            with self.assertRaises(dw_repite.HeadMovido):
                dw_gate.verificar_head(pedido, actual=ACTUAL)
        fila = self.filas()[-1]
        self.assertEqual((fila["resultado"], fila["etapa"]), ("reemplazado", "reemplazado"))
        self.assertEqual((fila["registrado"], fila["actual"]), (HEAD, ACTUAL))
        self.assertIsNone(pulso._causa_devolucion(fila))

    def test_cola_corta_antes_de_la_fase_sin_llamar_al_gate(self):
        pedido = {"project": str(self.proyecto), "pr": 7, "ticket": "T-1",
                  "tipo": "registro", "sha": ORIGEN,
                  "observado": {"pr_head": HEAD}}
        with patch("pr_watch.pull_identity", return_value={"pr_head": ACTUAL}), \
             patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(gate_cola, "_ejecutar_registro",
                          side_effect=AssertionError("no debe correr la fase")):
            estado, detalle = gate_cola._ejecutar(pedido)
        self.assertEqual(estado, "reemplazado")
        self.assertIn("cambió durante el gate", detalle)

    # Candado 4 (enmienda 1): la fila `cache` no repite el conteo del head viejo.
    def _reutilizado(self, tree):
        self._fila(sha=ORIGEN, tree=OLD, tests=CONTEO_VIEJO, fallos=[], gate_base=G)

        def git(project, *args):
            if args[:1] == ("rev-parse",) and args[1].endswith("^{tree}"):
                return tree
            if args[:2] == ("diff", "--name-only"):
                return "ajeno.txt\n"
            raise AssertionError(f"git inesperado en reúso: {args!r}")

        with patch.object(dw_registro, "git", side_effect=git), \
             patch.object(dw_registro, "_verdes", return_value=False), \
             patch.object(dw_registro, "_via_sin_regate", return_value=(True, G, "")):
            return dw_registro._gate_reutilizado(str(self.proyecto), 7, HEAD, MAIN, ORIGEN)

    def test_cache_no_copia_el_conteo_del_head_viejo(self):
        fila = self._reutilizado(TREE)
        self.assertEqual((fila["resultado"], fila["motivo"]), ("cache", "sin-regate"))
        self.assertIsNone(fila["tests"])
        self.assertEqual(fila["conteo"], "heredado")

    def test_cache_toma_el_conteo_del_arbol_actual(self):
        self._fila(sha=SHA, tree=TREE, tests=CONTEO_ACTUAL, fallos=[])
        fila = self._reutilizado(TREE)
        self.assertEqual(fila["tests"], CONTEO_ACTUAL)
        self.assertNotIn("conteo", fila)

    # Candado 1: el verde real posterior al rojo del PR 528 limpia el árbol.
    def test_verde_posterior_al_rojo_no_repite_la_suite(self):
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                   resultado="rojo", modo="completa")
        self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=[],
                   resultado="ok", modo="completa", regate="flake de teardown resuelto")
        (self.gitdir / "scrum-gate-verde").write_text(TREE + "\n", encoding="utf-8")
        rojos_antes = [f for f in self.filas() if f.get("resultado") == "rojo"]
        self.assertEqual(len(self._correr_gate_verde()), 0)
        filas = self.filas()
        self.assertEqual([f for f in filas if f.get("resultado") == "rojo"], rojos_antes)
        self.assertFalse(any("origen" in f for f in filas))
        self.assertEqual((filas[-1]["resultado"], filas[-1]["modo"]), ("cache", "completa"))

    # Candado 2: el último resultado real manda, aunque antes hubiera un verde.
    def test_ultimo_resultado_real_manda(self):
        self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=[],
                   resultado="ok", modo="completa")
        rojo = self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                          resultado="rojo", modo="completa")
        self.assertEqual(dw_repite.rojo_por_arbol(self.filas(), TREE), rojo)

    # Candado 3: una incremental no limpia el rojo de la completa.
    def test_incremental_no_limpia_el_rojo_de_la_completa(self):
        rojo = self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                          resultado="rojo", modo="completa")
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=[],
                   resultado="ok-incremental", modo="incremental")
        self.assertEqual(dw_repite.rojo_por_arbol(self.filas(), TREE), rojo)

    # Candado 4: los ecos de caché y de infraestructura nunca son origen.
    def test_ecos_de_cache_y_tope_no_son_origen(self):
        rojo = self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                          resultado="rojo", modo="completa")
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                   resultado="rojo", modo="cache")
        self._fila(sha=ORIGEN, tree=TREE, tests=None, fallos=[],
                   resultado="rojo", modo="completa", motivo="tope")
        self.assertEqual(dw_repite.rojo_por_arbol(self.filas(), TREE), rojo)


if __name__ == "__main__":
    unittest.main()
