"""Candados GATE-BASE-CACHE: el head registrado por caché conserva su G.

Camino que trabó a #239 (M-908): `_gate_base_de` solo aceptaba filas
`ok`/`ok-incremental`, así que una fila `cache` con `gate_base` para el head
no daba vía rápida y `_via_sin_regate` caía en `sin-gate`. Todo con dobles,
sin procesos reales (protocolo-tests M-49): `dw_gate.git` y
`dw_gate._ancestor` son falsos; reales son `dw_gate._gate_base_de`,
`dw_gate._via_sin_regate` y el registro en gates.jsonl (archivos).

LINEA-GATE-COMBINADO (dueño 2026-11-24) supera la vía rápida por `cache`:
una fila `cache` nunca es G (un verde que nunca corrió no se autorrecicla);
el re-registro de un head con caché verde sigue pasando por el caché por
árbol (`scrum-gate-verde`), no por `_gate_base_de`.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402


class GateBaseCacheTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\n' % self.gestion)
        self.pr = 239
        self.head = "b272bd68" + "0" * 32  # head gateado por caché (M-908)
        self.g = "2e95e99" + "1" * 33  # main sobre el que pasó el gate (G)
        self.main = "c" * 40  # origin/main avanzado con archivo ajeno
        self.merge_base = "d" * 40

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, repo, *args):
        a = list(args)
        if a[0] == "merge-base" and a[1:] == [self.main, self.head]:
            return self.merge_base
        if a == ["diff", "--name-only", "--no-renames", self.g, self.main]:
            return "ajeno.txt\n"
        if a == ["diff", "--name-only", "--no-renames",
                 self.merge_base, self.head]:
            return "mio.txt\n"
        raise AssertionError(f"git inesperado en el candado: {a!r}")

    def _ancestor(self, project, older, newer):
        self.assertIn((older, newer),
                      [(self.g, self.main), (self.g, self.head)])
        return True

    def _fila(self, **campos):
        import gestion
        nombre = os.path.basename(os.path.abspath(self.project))
        fila = {"inicio": "2026-11-23T00:00:00-03:00", "proyecto": nombre,
                "pr": self.pr, "sha": self.head}
        fila.update(campos)
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones"
        ruta.mkdir(parents=True, exist_ok=True)
        with open(ruta / "gates.jsonl", "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def _via(self):
        with patch.object(dw_gate, "git", side_effect=self._git), \
                patch.object(dw_gate, "_ancestor",
                             side_effect=self._ancestor):
            return dw_gate._via_sin_regate(self.project, self.pr,
                                           self.head, self.main)

    def test_cache_con_gate_base_no_da_via_rapida(self):
        # LINEA-GATE-COMBINADO (dueño 2026-11-24): una fila `cache` nunca es
        # G aunque traiga `gate_base`; solo cuentan las filas que corrieron
        # (ok / ok-incremental). Supera a M-908: un verde que nunca corrió no
        # se autorrecicla como origen de otro reúso.
        self._fila(resultado="cache", motivo="sin-regate", gate_base=self.g)
        self.assertIsNone(dw_gate._gate_base_de(self.project, self.pr,
                                                self.head))
        self.assertEqual(self._via()[0:2], (False, "sin-gate"))

    def test_cache_sin_gate_base_sigue_sin_gate(self):
        self._fila(resultado="cache", motivo="cache-arbol")
        self.assertIsNone(dw_gate._gate_base_de(self.project, self.pr,
                                                self.head))
        self.assertEqual(self._via()[0:2], (False, "sin-gate"))

    def test_rojo_para_el_mismo_head_sigue_sin_gate(self):
        self._fila(resultado="rojo", fallos=["test_x"],
                   gate_base=self.g)
        self.assertIsNone(dw_gate._gate_base_de(self.project, self.pr,
                                                self.head))
        self.assertEqual(self._via()[0:2], (False, "sin-gate"))


if __name__ == "__main__":
    unittest.main()
