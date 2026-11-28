"""Candados CACHE-ARBOL-BASE: la fila `cache-arbol` hereda el gate_base de su origen.

Con dobles, sin procesos reales: `git` y `_ancestor` son falsos; reales son
`registro._gate_reutilizado`, `gate._gate_base_de` y `gate._via_sin_regate`
(lectura de gates.jsonl y scrum-gate-verde en archivos).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate, veredicto  # noqa: E402
from dw import registro as dw_registro  # noqa: E402

G = "b" * 40      # main sobre el que paso el gate de origen
MAIN = "c" * 40   # origin/main avanzado con archivo ajeno
HEAD = "d" * 40   # head registrado por cache de arbol
ORIGEN = "e" * 40  # sha verde de origen (mismo arbol que HEAD)
TREE = "f" * 40
MB = "1" * 40     # merge-base(main, HEAD)


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        Path(self.project, ".scrum.toml").write_text(f'gestion = "{self.gestion}"\n')
        self.gitdir = str(base / "gitdir")
        Path(self.gitdir).mkdir()
        self.pr = 271
        self.gates = self.gestion / ".sesiones" / "gates.jsonl"

    def _fila(self, **campos):
        import gestion
        nombre = os.path.basename(os.path.abspath(self.project))
        fila = {"inicio": "2026-11-23T00:00:00-03:00", "proyecto": nombre,
                "pr": self.pr, "sha": ORIGEN}
        fila.update(campos)
        ruta = Path(gestion.raiz_gestion(self.project)) / ".sesiones"
        ruta.mkdir(parents=True, exist_ok=True)
        with open(ruta / "gates.jsonl", "a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def _git_registro(self, project, *args):
        if args[0] == "rev-parse" and args[1].endswith("^{tree}"):
            return TREE
        if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
            return self.gitdir
        raise AssertionError(f"git inesperado: {args}")

    def _git_via(self, repo, *args):
        a = list(args)
        if a[0] == "merge-base" and a[1:] == [MAIN, HEAD]:
            return MB
        if a == ["diff", "--name-only", "--no-renames", G, MAIN]:
            return "ajeno.txt\n"
        if a == ["diff", "--name-only", "--no-renames", MB, HEAD]:
            return "mio.txt\n"
        raise AssertionError(f"git inesperado en la via: {a!r}")

    def _ancestor(self, project, older, newer):
        self.assertIn((older, newer), [(G, MAIN), (G, HEAD)])
        return True

    def _reutilizado(self):
        Path(self.gitdir, "scrum-gate-verde").write_text(TREE + "\n")
        with patch.object(dw_registro, "git", side_effect=self._git_registro), \
             patch.object(dw_gate, "git", side_effect=self._git_via), \
             patch.object(dw_gate, "_ancestor", side_effect=self._ancestor):
            return dw_registro._gate_reutilizado(
                self.project, self.pr, HEAD, MAIN, ORIGEN,
                veredicto.vigente(self.project, TREE, "seleccion"))


class CacheArbolBaseTest(Fixture):
    def test_cache_arbol_hereda_gate_base_pero_no_da_via(self):
        self._fila(resultado="ok", tree=TREE, gate_base=G)
        fila = self._reutilizado()
        self.assertIsNotNone(fila)
        self.assertEqual((fila["resultado"], fila["motivo"]), ("cache", "cache-arbol"))
        self.assertEqual(fila["origen"], ORIGEN)
        self.assertEqual(fila.get("gate_base"), G)
        # LINEA-GATE-COMBINADO (dueño 2026-11-24): la fila heredada es
        # `cache` y ya no alimenta la vía rápida de mergear (`sin-gate`); la
        # herencia de `gate_base` queda como auditoría. El reúso del árbol
        # verde sigue pasando por el caché por árbol, no por `_gate_base_de`.
        with open(self.gates, "a", encoding="utf-8") as f:
            import gestion
            nombre = os.path.basename(os.path.abspath(self.project))
            f.write(json.dumps({"proyecto": nombre, "pr": self.pr, "sha": HEAD,
                                "resultado": fila["resultado"], "motivo": fila["motivo"],
                                "gate_base": fila["gate_base"]}) + "\n")
        with patch.object(dw_gate, "git", side_effect=self._git_via), \
             patch.object(dw_gate, "_ancestor", side_effect=self._ancestor):
            pasa, g, _detalle = dw_gate._via_sin_regate(
                self.project, self.pr, HEAD, MAIN)
        self.assertEqual((pasa, g), (False, "sin-gate"))

    def test_origen_sin_gate_base_no_inventa(self):
        self._fila(resultado="ok", tree=TREE)
        fila = self._reutilizado()
        self.assertIsNotNone(fila)
        self.assertEqual(fila["motivo"], "cache-arbol")
        self.assertNotIn("gate_base", fila)


if __name__ == "__main__":
    unittest.main()
