"""Candados TICKET-PREVIO: aviso de margen bajo el tope y línea huérfana.

1. `lanzables()` agrega `alertas` (informativas, `motivo` intacto): una por
   archivo de Files listado en una entrada R5 de `frontera.txt` con margen bajo el umbral.
2. Al retirar el último pedido vivo de una línea (`descartar`/`abort`) sin PR
   abierta, la línea queda `discarded` con motivo «sin pedidos vivos», desde el
   mismo chokepoint; `pm_line` abre una línea nueva. Con pedido vivo no se toca.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent

import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import core.projects as proyectos  # noqa: E402
import repo_base  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from worktree import lines as dw_lineas  # noqa: E402
import harness  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _git(repo, *args):
    return repo_base.ejecutar(repo, *args)


@integracion
@lento("real `relay lanzables` binary: launchable readers have no unit double")
class MargenTopeTest(unittest.TestCase):
    """El aviso viaja en la fila única que consumen `check` y `lanzar`."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.repo = self.base / "app"
        self.repo.mkdir()
        (self.repo / "scripts").mkdir()
        self.gestion = self.base / "g"
        self.root = self.gestion / "inbox"
        self.root.mkdir(parents=True)
        (self.gestion / "epic-Q" / "tickets").mkdir(parents=True)
        self.casa = self.base / "home"
        self.casa.mkdir()
        self._env = mock.patch.dict(os.environ, {"AGENT_RELAY_DIR": str(self.casa)})
        self._env.start()
        self._cupo = mock.patch.object(wake_nucleo, "puede_lanzar", return_value=(True, ""))
        self._cupo.start()
        proyectos.registrar(str(self.repo), str(self.gestion), casa=str(self.casa))
        (self.root / ".pm-sessions.json").write_text(
            json.dumps({"PM-a": {"id": "ses-A", "harness": "opencode"}}))
        self._status([])

    def tearDown(self):
        self._cupo.stop()
        self._env.stop()
        self.tmp.cleanup()

    def _status(self, tickets):
        cab = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")
        filas = "".join(f"| {t} algo | pm/a | - | pending | - | - | 2026-11-26 12:00 |\n"
                        for t in tickets)
        (self.gestion / "epic-Q" / "STATUS.md").write_text("# STATUS Q\n\n" + cab + filas)

    def _ticket(self, ticket, archivos):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        (self.gestion / "epic-Q" / "tickets" / (ticket + ".md")).write_text(cuerpo)

    def _lineas(self, texto):
        (self.repo / "scripts" / "frontera.txt").write_text(texto)

    def _archivo(self, ruta, n):
        destino = self.repo / ruta
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text("".join(f"linea {i}\n" for i in range(n)))

    def _fila(self, ticket="QQ-A"):
        return {r["ticket"]: r for r in lanzables.lanzables(str(self.gestion))}[ticket]

    def test_archivo_a_diez_lineas_del_tope_produce_alerta_que_lo_nombra(self):
        self._lineas("R5 scripts/app.py:20  # T-1\n")
        self._archivo("scripts/app.py", 10)  # margen 10 < umbrales.margen_alerta
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        fila = self._fila()
        alertas = fila["alertas"]
        self.assertEqual(len(alertas), 1)
        self.assertIn("scripts/app.py", alertas[0])
        self.assertIn("10 lineas", alertas[0])
        self.assertIn("tope 20", alertas[0])
        self.assertEqual(fila["files"], ["scripts/app.py"])
        self.assertIsNone(fila["motivo"])

    def test_margen_amplio_no_alerta(self):
        self._lineas("R5 scripts/app.py:200  # T-1\n")
        self._archivo("scripts/app.py", 10)  # margen 190
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        self.assertEqual(self._fila()["alertas"], [])

    def test_archivo_fuera_de_tope_no_alerta(self):
        self._lineas("R5 scripts/otro.py:20  # T-1\n")
        self._archivo("scripts/app.py", 10)
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        self.assertEqual(self._fila()["alertas"], [])

    def test_sin_frontera_no_alerta_ni_rompe(self):
        self._archivo("scripts/app.py", 10)
        self._ticket("QQ-A", ["scripts/app.py"])
        self._status(["QQ-A"])
        self.assertEqual(self._fila()["alertas"], [])


@integracion
@lento("usa git real: worktrees y recibos de línea en un repo temporal")
class LineaHuerfanaTest(unittest.TestCase):
    """Retiro real con git local: worktree de línea, pedido y recibos mínimos."""

    PID = "T-1--PM-a--001"

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="ticket-previo-plantilla-")
        repo = Path(cls.tmp_plantilla.name) / "app"
        repo.mkdir()
        _git(repo, "init", "-q", "-b", "main")
        _git(repo, "config", "user.email", "t@example.test")
        _git(repo, "config", "user.name", "T")
        (repo / "base.txt").write_text("base\n")
        _git(repo, "add", ".")
        _git(repo, "commit", "-qm", "base")
        cls.tpl_repo = repo
        cls.tpl_main = _git(repo, "rev-parse", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.repo = self.base / "app"
        repo_base.clonar(self.repo, origen=self.tpl_repo)
        self.main = self.tpl_main
        self.root = str(self.base / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()

        self.linea_dir = str(self.base / "linea-x")
        _git(self.repo, "worktree", "add", "-b", "pm/x", self.linea_dir, self.main)
        _git(self.repo, "worktree", "lock", "--reason", "línea abierta", self.linea_dir)
        ln = {"id": "linea-x", "linea": "x", "pm": "PM-a", "project": str(self.repo),
              "branch": "pm/x", "base": self.main, "gestion": str(self.base),
              "directory": self.linea_dir}
        (Path(self.root) / ".lineas" / "x.json").write_text(json.dumps(ln) + "\n")
        gd = _git(self.linea_dir, "rev-parse", "--absolute-git-dir")
        Path(gd, "scrum-dev.json").write_text(json.dumps(ln) + "\n")

        self.wt = str(self.base / "wt")
        _git(self.repo, "worktree", "add", "-b", "dev/" + self.PID, self.wt, self.main)
        self.entry = {"id": self.PID, "project": str(self.repo), "ticket": "T-1",
                      "pm": "PM-a", "session": "ses_x", "gestion": str(self.base),
                      "directory": self.wt, "branch": "dev/" + self.PID, "base": self.main,
                      "linea": "x"}
        meta = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory")}
        wgd = _git(self.wt, "rev-parse", "--absolute-git-dir")
        Path(wgd, "scrum-dev.json").write_text(json.dumps(meta) + "\n")
        (Path(self.wt) / "entrega.txt").write_text("entrega\n")
        _git(self.wt, "add", "entrega.txt")
        _git(self.wt, "commit", "-qm", "entrega")
        self.sha = _git(self.wt, "rev-parse", "HEAD")

        self._log([self.entry])
        (Path(self.root) / ".lanzar" / ".aviso-dev").write_text("ses_x\n")
        self._entry_c = mock.patch.object(dw_cierre, "_entry", return_value=self.entry)
        self._entry_e = mock.patch.object(dw_entrega, "_entry", return_value=self.entry)
        self._entry_c.start()
        self._entry_e.start()
        self._harness = mock.patch.object(
            harness, "cargar", return_value=type(
                "Cargador", (), {"crear": lambda _s, _r: type(
                    "Puerto", (), {"estado": lambda _s, _sid: {"estado": "inactiva"}})()})())
        self._harness.start()

    def tearDown(self):
        self._harness.stop()
        self._entry_e.stop()
        self._entry_c.stop()
        self.tmp.cleanup()

    def _log(self, entries):
        ruta = Path(self.root) / ".lanzar" / "log"
        ruta.write_text("".join(json.dumps(e) + "\n" for e in entries))

    def _estado_linea(self):
        return json.loads((Path(self.root) / ".lineas" / "x.json").read_text()).get("motivo")

    def _motivo_linea(self):
        return json.loads((Path(self.root) / ".lineas" / "x.json").read_text()).get("motivo")

    def test_descartar_unico_pedido_deja_linea_discarded_y_nuevo_lanzar_abre_otra(self):
        recibo = dict(self.entry, commit=self.sha, status="delivered")
        (Path(self.root) / ".lanzar" / (self.PID + ".delivery")).write_text(json.dumps(recibo))

        resultado = dw_cierre.descartar(self.root, self.PID, "ya no va", "db")

        self.assertEqual(resultado["status"], "descartado")
        self.assertEqual(self._estado_linea(), "sin pedidos vivos")
        self.assertEqual(self._motivo_linea(), "sin pedidos vivos")
        with mock.patch.object(dw_lineas, "open_line", return_value={"linea": "nueva"}) as abrir:
            self.assertEqual(dw_lineas.pm_line(self.root, "PM-a", str(self.repo)), "nueva")
        abrir.assert_called_once()

    def test_abort_unico_pedido_tambien_descarta_la_linea(self):
        resultado = dw_entrega.abort(self.root, self.PID, "muerto sin entregar", "db")
        self.assertEqual(resultado["status"], "abortado")
        self.assertEqual(self._estado_linea(), "sin pedidos vivos")
        self.assertEqual(self._motivo_linea(), "sin pedidos vivos")

    def test_linea_con_pedido_vivo_no_se_toca(self):
        otro = dict(self.entry, id="T-2--PM-a--002", session="ses_y", status="pending")
        self._log([self.entry, otro])
        recibo = dict(otro, commit=self.main, status="delivered")
        (Path(self.root) / ".lanzar" / (otro["id"] + ".delivery")).write_text(json.dumps(recibo))

        dw_entrega.abort(self.root, self.PID, "muerto", "db")

        self.assertIsNone(self._estado_linea())
        self.assertIsNone(self._motivo_linea())


if __name__ == "__main__":
    unittest.main()
