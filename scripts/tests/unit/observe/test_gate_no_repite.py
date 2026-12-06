"""Candados GATE-NO-REPITE: rojo real por árbol, `--regate`, head movido y conteo.

Todo con dobles (protocolo-tests M-49): `git`, `_commit`, `_verificar_gate` y
`pr_watch` son falsos; reales son `gate()`, `repite.*` y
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

HERE = Path(__file__).resolve().parents[2]
SCRIPTS = HERE.parent
from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from worktree import evidence as evidencia  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import observe.pulse as pulso  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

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


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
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
        config_local(self.proyecto).write_text(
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
        return frontera._leer_junit(str(self.scratch), "resultados.xml", str(self.proyecto))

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

    # MAIN-ROJO-UNA-REGLA: sin caché de rojos, el mismo árbol rojo vuelve a correr y no deja eco `cache`.


    # Candado 2: `--regate` force y deja el motivo.

    # Candado 3: head movido → fila `reemplazado`, sin devolución ni suite.

    def test_cola_corta_antes_de_la_fase_sin_llamar_al_gate(self):
        pedido = {"project": str(self.proyecto), "pr": 7, "ticket": "T-1",
                  "tipo": "registro", "sha": ORIGEN,
                  "observado": {"pr_head": HEAD}}
        with patch("worktree.pr_watch.pull_identity", return_value={"pr_head": ACTUAL}), \
             patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(gate_cola, "_ejecutar_entrega",
                          side_effect=AssertionError("no debe correr la fase")):
            estado, detalle = gate_cola._ejecutar(pedido)
        self.assertEqual(estado, "reemplazado")
        self.assertIn("cambió durante el gate", detalle)

    # Candado 1: el verde real posterior al rojo del PR 528 limpia el árbol.

    # Candado 2: el último resultado real manda, aunque antes hubiera un verde.
    def test_ultimo_resultado_real_manda(self):
        self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=[],
                   resultado="ok", modo="completa")
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                   resultado="rojo", modo="completa")
        self.assertIsNone(evidencia.verde_vigente(self.filas(), TREE))

    # Candado 3: una incremental no limpia el rojo de la completa.
    def test_incremental_no_limpia_el_rojo_de_la_completa(self):
        self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                   resultado="rojo", modo="completa")
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=[],
                   resultado="ok-incremental", modo="incremental")
        self.assertIsNone(evidencia.verde_vigente(self.filas(), TREE))

    # Candado 4: los ecos de caché y de infraestructura nunca son origen.
    def test_ecos_de_cache_y_tope_no_son_origen(self):
        rojo = self._fila(sha=SHA, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                          resultado="rojo", modo="completa")
        self._fila(sha=ORIGEN, tree=TREE, tests=CONTEO_VIEJO, fallos=NOMBRES,
                   resultado="rojo", modo="cache")
        self._fila(sha=ORIGEN, tree=TREE, tests=None, fallos=[],
                   resultado="rojo", modo="completa", motivo="tope")
        self.assertEqual([f for f in self.filas() if evidencia.rojo_real(f)], [rojo])


if __name__ == "__main__":
    unittest.main()
