"""Candados SOLAPE-ETERNO R3: `_solapado_con_otro_pr` solo bloquea un PR en vuelo.

Un PR devuelto y abierto (o uno con gate rojo) bloqueaba para siempre a los
que solapaban (PR 141: abierto mas de 40 min entre devoluciones). Ahora solo
bloquea si para el head actual del otro PR hay un gate ok y NINGUNA fila del
tablero de sus tickets está en `returned` (M-1670: la devolución se lee del
tablero con `status.estado_de`, no de revisiones.jsonl; M-1720: cualquiera
devuelto saca al PR de vuelo — el PR 175 combinado tiene 2 deliveries y uno
devuelto ya no bloquea). Todo con dobles, sin procesos reales
(protocolo-tests M-49): `dw_registro.git`, `dw_registro._traer_revision` y
`pr_watch.pull_identity` son falsos; reales son `_solapado_con_otro_pr`,
`_estado_gate_head`, `_devuelto_en_tablero` y los archivos gates.jsonl /
STATUS.md.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import registro as dw_registro  # noqa: E402
import pr_watch  # noqa: E402


class SolapeEternoTest(unittest.TestCase):
    """Unitarios con dobles: ni git ni gh reales."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        self.gestion = str(base / "gestion")
        os.makedirs(self.project)
        os.makedirs(self.gestion)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % self.gestion)
        self.root = str(base / "root")
        os.makedirs(Path(self.root) / ".lanzar")
        self.head_mio = "a" * 40
        self.head_otro = "b" * 40
        self.main = "c" * 40
        self.base_propia = "d" * 40
        self.base_otra = "e" * 40
        self.nombre = os.path.basename(os.path.abspath(self.project))
        self._entrega("T-MIO-1", 1)
        self._entrega("T-OTRO-1", 2)
        self._fila_tablero("T-OTRO-1", "reported 2026-11-21")
        self.entry = {"id": "T-MIO-1", "linea": None}
        git = patch.object(dw_registro, "git", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)
        traer = patch.object(dw_registro, "_traer_revision", return_value=None)
        traer.start()
        self.addCleanup(traer.stop)
        identidad = patch.object(pr_watch, "pull_identity", side_effect=self._identidad)
        identidad.start()
        self.addCleanup(identidad.stop)

    def _entrega(self, pedido, pr, ticket=None):
        data = {"id": pedido, "project": self.project, "status": "delivered", "pr": pr}
        if ticket is not None:
            data["ticket"] = ticket
        Path(self.root, ".lanzar", pedido + ".delivery").write_text(json.dumps(data))

    def _fila_tablero(self, ticket, estado):
        d = Path(self.gestion) / "epic-x"
        d.mkdir(parents=True, exist_ok=True)
        with open(d / "STATUS.md", "a", encoding="utf-8") as f:
            f.write("| %s | x | y | %s | PM-urgencias |\n" % (ticket, estado))

    def _git(self, repo, *args):
        a = list(args)
        if a == ["merge-base", self.main, self.head_mio]:
            return self.base_propia
        if a == ["merge-base", self.main, self.head_otro]:
            return self.base_otra
        if a == ["diff", "--name-only", "--no-renames", self.base_propia, self.head_mio]:
            return "scripts/inbox.py\n"
        if a == ["diff", "--name-only", "--no-renames", self.base_otra, self.head_otro]:
            return "scripts/inbox.py\n"
        raise AssertionError(f"git inesperado en el candado: {a!r}")

    def _identidad(self, repo, number, *, require_open=False):
        self.assertEqual((repo, number), (self.project, 2))
        return {"pr_head": self.head_otro, "pr_branch": "rama-otra", "pr_repo": "o/r"}

    def _fila_gate(self, pr, sha, resultado, etapa=None):
        fila = {"inicio": "2026-11-21T00:00:00-03:00", "proyecto": self.nombre,
                "ticket": "T-OTRO-1", "pr": pr, "sha": sha, "resultado": resultado}
        if etapa is not None:
            fila["etapa"] = etapa
        ses = Path(self.gestion) / ".sesiones"
        ses.mkdir(parents=True, exist_ok=True)
        with open(ses / "gates.jsonl", "a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")

    def _solapado(self):
        return dw_registro._solapado_con_otro_pr(
            self.root, self.entry, self.project, 1, self.head_mio, self.main)

    def test_gate_ok_y_reported_bloquea(self):
        self._fila_gate(2, self.head_otro, "ok")
        self.assertEqual(self._solapado(), (2, ["scripts/inbox.py"]))
        # El incremental tambien es vuelo: misma fila en ok-incremental bloquea.
        (Path(self.gestion) / ".sesiones" / "gates.jsonl").unlink()
        self._fila_gate(2, self.head_otro, "ok-incremental", etapa="incremental")
        self.assertEqual(self._solapado(), (2, ["scripts/inbox.py"]))

    def test_gate_rojo_no_bloquea(self):
        self._fila_gate(2, self.head_otro, "rojo")
        self.assertIsNone(self._solapado())

    def test_head_nuevo_sin_gate_no_bloquea(self):
        self._fila_gate(2, "f" * 40, "ok")  # gate ok sobre un head viejo, no el actual
        self.assertIsNone(self._solapado())

    def test_devuelto_en_tablero_no_bloquea(self):
        self._fila_gate(2, self.head_otro, "ok")
        (Path(self.gestion) / "epic-x" / "STATUS.md").unlink()
        self._fila_tablero("T-OTRO-1", "returned 2026-11-21")
        self.assertIsNone(self._solapado())

    def test_dos_deliveries_uno_devuelto_no_bloquea(self):
        # M-1720: cualquiera devuelto saca al PR de vuelo (caso PR 175).
        self._fila_gate(2, self.head_otro, "ok")
        self._entrega("T-OTRA-2", 2)
        self._fila_tablero("T-OTRA-2", "returned 2026-11-21")
        self.assertIsNone(self._solapado())

    def test_dos_deliveries_ambos_reported_bloquea(self):
        self._fila_gate(2, self.head_otro, "ok")
        self._entrega("T-OTRA-2", 2)
        self._fila_tablero("T-OTRA-2", "reported 2026-11-21")
        self.assertEqual(self._solapado(), (2, ["scripts/inbox.py"]))

    def test_sin_fila_en_tablero_bloquea(self):
        # Sin fila del ticket: no hay devolucion que leer, sigue bloqueando.
        self._fila_gate(2, self.head_otro, "ok")
        (Path(self.gestion) / "epic-x" / "STATUS.md").unlink()
        self.assertEqual(self._solapado(), (2, ["scripts/inbox.py"]))


if __name__ == "__main__":
    unittest.main()
