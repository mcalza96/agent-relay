"""Candados LINEA-GATE-COMBINADO: un PR de línea no hereda un verde ajeno.

- Rojo sin el fix: línea con dos pedidos integrados, gate verde solo del
  último entregado, M ∩ P = ∅ → hoy `_gate_reutilizado` devuelve fila
  `sin-regate`; con el fix devuelve None (el head trae archivos fuera de M).
- Head = commit gateado + solo lo que avanzó main → sigue reutilizando.
- Una fila `cache` nunca es G: `_gate_base_de` solo cuenta filas que
  corrieron (ok / ok-incremental); un head cuya única fila previa es
  `cache` no reutiliza.

Todo con dobles, sin procesos reales (protocolo-tests M-49): `git` y
`_ancestor` son falsos; reales son `_gate_reutilizado`, `_via_sin_regate`,
`_gate_base_de` y la lectura de gates.jsonl en archivos.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate, registro as dw_registro  # noqa: E402

G = "b" * 40      # main sobre el que pasó el gate de la entrega
MAIN = "c" * 40   # origin/main avanzado con archivo ajeno
HEAD = "d" * 40   # head de la línea (dos pedidos integrados + sync)
COMMIT = "e" * 40  # commit entregado con gate verde (último pedido)
TREE = "f" * 40
MB = "1" * 40     # merge-base(main, HEAD)


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = str(base / "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.project = str(base / "app")
        os.makedirs(self.project)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\n' % self.gestion)
        self.gitdir = str(base / "gitdir")
        os.makedirs(self.gitdir)
        self.pr = 7

    def _fila(self, **campos):
        import gestion
        nombre = os.path.basename(os.path.abspath(self.project))
        fila = {"inicio": "2026-11-24T00:00:00-03:00", "proyecto": nombre,
                "pr": self.pr, "sha": COMMIT}
        fila.update(campos)
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones"
        ruta.mkdir(parents=True, exist_ok=True)
        with open(ruta / "gates.jsonl", "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def _fila_entrega_ok(self):
        self._fila(resultado="ok", fallos=[], gate_base=G)

    def _git(self, m="ajeno.txt\n", p="mio.txt\n", d=None):
        """M: G..MAIN; P: MB..HEAD; D: COMMIT..HEAD (lo que el head trae
        además de la entrega gateada). `d=None` → D = M (solo avanzó main)."""
        if d is None:
            d = m

        def falso(project, *args):
            a = list(args)
            if a[:1] == ["rev-parse"]:
                if len(a) > 1 and a[1].endswith("^{tree}"):
                    return TREE
                if a == ["rev-parse", "--path-format=absolute",
                         "--git-common-dir"]:
                    return self.gitdir
            if a[:1] == ["merge-base"]:
                return MB
            if a[:1] == ["diff"]:
                par = tuple(a[-2:])
                if par == (G, MAIN):
                    return m
                if par == (MB, HEAD):
                    return p
                if par == (COMMIT, HEAD):
                    return d
            raise AssertionError(f"git inesperado en el candado: {a!r}")
        return falso

    def _reutilizado(self, *, m="ajeno.txt\n", p="mio.txt\n", d=None,
                     con_entrega=True, gate_sha=COMMIT):
        if con_entrega:
            self._fila_entrega_ok()
        with patch.object(dw_registro, "git", side_effect=self._git(m, p, d)), \
             patch.object(dw_gate, "git", side_effect=self._git(m, p, d)), \
             patch.object(dw_gate, "_ancestor", return_value=True):
            return dw_registro._gate_reutilizado(
                self.project, self.pr, HEAD, MAIN, gate_sha)


class LineaGateCombinadoTest(Fixture):
    def test_linea_combinada_no_reutiliza(self):
        # M ∩ P = ∅ (pasa hoy) pero el head trae el otro pedido de la
        # línea: D = {otro-ticket} ⊄ M → None, se encola el gate.
        fila = self._reutilizado(m="ajeno.txt\n", p="mio.txt\n",
                                 d="otro-ticket.txt\nmio.txt\n")
        self.assertIsNone(fila)

    def test_solo_avance_de_main_si_reutiliza(self):
        # Head = commit gateado + solo lo que avanzó main: D ⊆ M.
        fila = self._reutilizado(m="ajeno.txt\n", p="mio.txt\n",
                                 d="ajeno.txt\n")
        self.assertIsNotNone(fila)
        self.assertEqual((fila["resultado"], fila["motivo"]),
                         ("cache", "sin-regate"))
        self.assertEqual((fila["sha"], fila["origen"], fila["gate_base"]),
                         (HEAD, COMMIT, G))

    def test_cache_no_es_origen(self):
        # La única fila previa del commit entregado es `cache`: no hay G,
        # así que el head no reutiliza aunque M ∩ P = ∅ y D ⊆ M.
        with patch.object(dw_registro, "git", side_effect=self._git()), \
             patch.object(dw_gate, "git", side_effect=self._git()), \
             patch.object(dw_gate, "_ancestor", return_value=True):
            self._fila(resultado="cache", motivo="sin-regate", gate_base=G)
            self.assertIsNone(
                dw_gate._gate_base_de(self.project, self.pr, COMMIT))
            self.assertIsNone(
                dw_registro._gate_reutilizado(
                    self.project, self.pr, HEAD, MAIN, COMMIT))

    def test_ok_si_es_origen(self):
        # Sanity: una fila que sí corrió (ok) sigue dando G.
        self._fila_entrega_ok()
        with patch.object(dw_gate, "git", side_effect=self._git()), \
             patch.object(dw_gate, "_ancestor", return_value=True):
            self.assertEqual(
                dw_gate._gate_base_de(self.project, self.pr, COMMIT), G)


if __name__ == "__main__":
    unittest.main()
