"""Candados GATE-VERDE-CON-CONTEO: sin conteo no es verde.

Un solo predicado (`dw_gate.verde`) para la caché por árbol y la vía sin
regate; una completa con `tests: null` no marca ni se reutiliza. Decisión B
(M-566): el rechazo `sin-conteo` aplica solo si el gate sabe contar
(`_forma_descubrimiento` unittest); los gates falsos y los no-unittest pasan
como hoy. Todo con dobles, sin procesos reales: `git`, `_commit` y
`_verificar_gate` son falsos; reales son `gate()`, `_verdes`, `_gate_base_de`,
`_via_sin_regate` y la lectura de `gates.jsonl` / `gate-cola.jsonl` en archivos.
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
import gate_cola  # noqa: E402

SHA = "a" * 40
TREE = "t" * 40
G = "b" * 40
MAIN = "c" * 40
MB = "1" * 40
CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}
VERDE = "Ran 3 tests in 0.001s\n\nOK\n"


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        Path(self.project, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n')
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.gates = self.gestion / ".sesiones" / dw_gate.GATES
        self.cola = self.gestion / ".sesiones" / gate_cola.COLA
        self.pr = 371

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
        return [json.loads(l) for l in self.gates.read_text(encoding="utf-8").splitlines() if l.strip()]

    def _correr(self, salida="", codigo=0):
        """Corre el gate real con la suite doblada; devuelve (mensaje, fila)."""
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(dw_gate, "_verificar_gate", return_value=(codigo, None, salida)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            with self.assertRaises(ValueError) as ctx:
                dw_gate.gate(self.project, SHA, ticket="GATE-VERDE-CON-CONTEO", pr=self.pr)
        return str(ctx.exception), self._filas()[-1]

    def _pedido(self):
        fila = {"id": "G-360", "seq": 1, "proyecto": "app", "project": self.project,
                "sha": SHA, "pr": self.pr, "tipo": "registro", "estado": "corriendo",
                "reintentos": 0}
        self.cola.write_text(json.dumps(fila) + "\n", encoding="utf-8")
        return fila

    def _cola(self):
        return [json.loads(l) for l in self.cola.read_text(encoding="utf-8").splitlines() if l.strip()]


class PredicadoTest(Fixture):
    def test_verde_rechaza_solo_la_fila_con_conteo_vacio(self):
        self.assertTrue(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                       "modo": "completa", "tests": CONTEO}))
        self.assertTrue(dw_gate.verde({"resultado": "ok-incremental", "sha": SHA,
                                       "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "ok", "sha": SHA,
                                        "modo": "completa", "tests": None}))
        self.assertFalse(dw_gate.verde({"resultado": "cache", "sha": SHA, "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "rojo", "sha": SHA, "tests": CONTEO}))
        self.assertFalse(dw_gate.verde({"resultado": "ok", "tests": CONTEO}))

    def test_salida_vacia_con_codigo_cero_no_es_ok(self):
        self._pedido()
        mensaje, fila = self._correr("")
        self.assertEqual(fila["resultado"], "sin-conteo")
        self.assertEqual(fila["modo"], "completa")
        self.assertIsNone(fila["tests"])
        self.assertNotIn("avisos", fila)  # salida vacía no genera aviso (como hoy)
        self.assertIn("salida vacía del gate", fila["motivo"])
        self.assertIn("salida vacía del gate", mensaje)
        self.assertFalse(dw_gate.verde(fila))
        self.assertFalse((self.gitdir / "scrum-gate-verde").exists())

    def test_salida_con_conteo_sigue_siendo_ok(self):
        self._pedido()
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(dw_gate, "_verificar_gate", return_value=(0, None, VERDE)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate.gate(self.project, SHA), SHA)
        fila = self._filas()[-1]
        self.assertEqual((fila["resultado"], fila["tests"]), ("ok", CONTEO))
        self.assertIn(TREE, (self.gitdir / "scrum-gate-verde").read_text().split())
        self.assertEqual(len(self._cola()), 1)  # sin re-encolado

    def test_repeticion_queda_rojo_con_causa(self):
        self._pedido()
        primero, primera = self._correr("")
        segundo, segunda = self._correr("")
        self.assertEqual(primera["resultado"], "sin-conteo")
        self.assertEqual(segunda["resultado"], "rojo")
        self.assertIn("sin-conteo-repetido", segunda["motivo"])
        self.assertIn("salida vacía del gate", segunda["motivo"])
        self.assertIn("segunda vez", segundo)
        self.assertEqual(len(self._cola()), 2)  # no re-encola dos veces


class DecisionBTest(Fixture):
    """M-566: solo rechaza por sin conteo a quien sabe contar."""

    def _gate(self, comando):
        Path(self.project, ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\ngate = "{comando}"\n')

    def test_sabe_contar_distingue_unittest_de_falsos_y_costos(self):
        self.assertTrue(dw_gate._gate_sabe_contar(self.project))
        for comando in ("exit 3", "test -f x", "echo cola-del-log",
                        "python3 -c print(1)", "npx tsc --noEmit"):
            with self.subTest(comando=comando):
                self._gate(comando)
                self.assertFalse(dw_gate._gate_sabe_contar(self.project))

    def test_sin_conteo_en_gate_que_no_sabe_contar_pasa_como_hoy(self):
        self._pedido()
        self._gate("echo cola-del-log")
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda _p, s: s), \
             patch.object(dw_gate, "_verificar_gate", return_value=(0, None, "cola del log\n")), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            self.assertEqual(dw_gate.gate(self.project, SHA), SHA)
        fila = self._filas()[-1]
        self.assertEqual(fila["resultado"], "ok")
        self.assertIsNone(fila["tests"])
        self.assertNotIn("motivo", fila)
        self.assertEqual(len(self._cola()), 1)  # ni se re-encola ni se rechaza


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
