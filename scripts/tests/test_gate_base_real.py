"""Candado GATE-BASE-REAL: el gate anota el main que su árbol contiene, no el tip del momento.

Reproduce el rechazo de las PRs 330/332: `cierre`/`gate_cola` pasan
`gate_base=origin/main` del momento, que el head atrasado no contiene, así que
`_via_sin_regate` dice «sin-gate: el main del gate ya no es ancestro» aunque el
avance de main sea ajeno a la PR. El fix está en un solo punto (la escritura de
la fila en `dw/gate.py`): guarda `merge-base(gate_base pedido, tip)`.

Repo temporal con git real (sin red ni checkout compartido). El gate corre con
`_verificar_gate` doblado para no depender del harness; lo real es `gate()`,
`_gate_base_de`, `_via_sin_regate` y el registro en `gates.jsonl` (archivos).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate as dw_gate  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True,
                          check=True).stdout.strip()


def commit(repo, files, msg):
    for name, text in files.items():
        full = os.path.join(repo, name)
        Path(full).parent.mkdir(parents=True, exist_ok=True)
        Path(full).write_text(text, encoding="utf-8")
        git(repo, "add", name)
    git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)
    return git(repo, "rev-parse", "HEAD")


@salta_en_rapido
class GateBaseRealTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = str(base / "repo")
        os.makedirs(self.project)
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        git(self.project, "init", "-q", "-b", "main")
        git(self.project, "config", "user.name", "t")
        git(self.project, "config", "user.email", "t@t")
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\njunit = "reports/junit.xml"\n' % self.gestion, encoding="utf-8")
        self.base = commit(self.project, {"mio.txt": "mio\n", "otro.txt": "otro\n"}, "base")
        git(self.project, "update-ref", "refs/remotes/origin/main", self.base)

    def _head_y_main(self, *, solape=False):
        """PR sobre base; después main avanza (ajeno o sobre el archivo de la PR)."""
        git(self.project, "checkout", "-qb", "pr")
        head = commit(self.project, {"mio.txt": "mio\nlinea PR\n"}, "PR toca mio")
        git(self.project, "checkout", "-q", "main")
        archivo = "mio.txt" if solape else "otro.txt"
        contenido = "mio\nlinea main\n" if solape else "otro\nlinea main\n"
        main = commit(self.project, {archivo: contenido}, "main avanza tras el sync")
        git(self.project, "update-ref", "refs/remotes/origin/main", main)
        git(self.project, "checkout", "-q", "pr")
        return head, main

    def _gate(self, head, main):
        """El gate real escribe la fila; la suite se dobla (Ran 3, OK)."""
        with patch.object(dw_gate, "_verdes", return_value=False), \
             patch.object(dw_gate, "_verificar_gate",
                          return_value=(0, ({"tests": 3, "fallos": 0, "fallidos": 0, "errores": 0, "saltados": 0, "nombres": [], "flaky": 0, "lentos": []}, []), "Ran 3 tests in 0.001s\nOK\n")):
            dw_gate.gate(self.project, head, ticket="T-1", pr=7, gate_base=main)
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        filas = [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]
        self.assertEqual(len(filas), 1)
        return filas[0]

    def test_main_avanza_ajeno_tras_sync_anota_base_real_y_da_via_rapida(self):
        head, main = self._head_y_main()
        fila = self._gate(head, main)

        # Rojo sin el fix: hoy anota el tip de main (que el head NO contiene).
        self.assertEqual(fila["sha"], head)
        self.assertEqual(fila["resultado"], "ok")
        self.assertEqual(fila["gate_base"], self.base)
        self.assertNotEqual(fila["gate_base"], main)
        self.assertEqual(fila["tests"],
                         {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0})

        # La base real es ascendiente de main y del head: M ∩ P = ∅ sin regate.
        self.assertEqual(dw_gate._gate_base_de(self.project, 7, head), self.base)
        self.assertEqual(dw_gate._via_sin_regate(self.project, 7, head, main),
                         (True, self.base, ""))

    def test_solape_real_sigue_rechazando_por_solapamiento(self):
        head, main = self._head_y_main(solape=True)
        fila = self._gate(head, main)

        # La base anotada sigue siendo la real, pero M ∩ P != ∅: no hay vía.
        self.assertEqual(fila["gate_base"], self.base)
        self.assertEqual(dw_gate._via_sin_regate(self.project, 7, head, main),
                         (False, "solapamiento", "mio.txt"))


if __name__ == "__main__":
    unittest.main()
