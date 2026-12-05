"""PANEL-RAPIDO: cada fuente se lee una vez por refresco.

Con N pedidos y L líneas de fixture: recibos y gate-cola O(1) por refresco,
`git` O(líneas), nunca O(pedidos). Rojo en main: el motor relee recibos y la
cola por pedido y `_linea_en_main` lanza git por pedido. Sin sesión ni capturas.
"""
import json
import os
import subprocess
import tempfile
import unittest
from subprocess import CompletedProcess
from unittest import mock

import tests  # noqa: F401 — aísla el candado global y el turno de suite
import gate.queue as gate_cola  # noqa: E402
import observe.pulse as pulso  # noqa: E402
from core import main as refmain  # noqa: E402
from messaging import store as motor  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402  # RUST-52: launchable readers go to the binary

N, L = 24, 3
SHA, BASE = "a" * 40, "b" * 40
AHORA = None


@integracion
@lento("real `relay lanzables` binary: launchable readers have no unit double")
class PanelRapidoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.sesiones = os.path.join(self.gestion, ".sesiones")
        self.proyecto = os.path.join(tmp.name, "proyecto")
        for ruta in (os.path.join(self.root, ".lanzar"),
                     os.path.join(self.root, ".lineas"), self.sesiones,
                     os.path.join(self.gestion, "epic-x", "tickets"), self.proyecto):
            os.makedirs(ruta, exist_ok=True)
        with open(os.path.join(self.root, "PM-a.md"), "w", encoding="utf-8") as f:
            f.write("# PM-a\n")
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PO": {"id": "s-po", "harness": "codex"},
                       "PM-a": {"id": "s-pm", "harness": "codex"}}, f)
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")
        self.heads = {}
        self.merged = set()
        with open(os.path.join(self.qdir, "log"), "w", encoding="utf-8") as log, \
             open(os.path.join(self.sesiones, "gate-cola.jsonl"), "w", encoding="utf-8") as cola:
            for i in range(N):
                pid, ticket = f"P-{i:03d}", f"T-{i:03d}"
                entrada = {"id": pid, "ticket": ticket, "pm": "PM-a",
                           "status": "launching", "project": self.proyecto}
                if i % 2:
                    entrada["linea"] = f"linea-{i % L}"
                log.write(json.dumps(entrada) + "\n")
                if i % 2:
                    cola.write(json.dumps({"id": f"G-{i}", "tipo": "entrega",
                                           "request_id": pid, "ticket": ticket,
                                           "estado": "encolado"}) + "\n")
                else:
                    with open(os.path.join(self.qdir, pid + ".delivery"), "w",
                              encoding="utf-8") as f:
                        json.dump({"id": pid, "ticket": ticket,
                                   "status": "delivered"}, f)
        for j in range(L):
            rama = f"pm/linea-{j}"
            self.heads[rama] = f"{j + 1:040d}"
            if j % 2 == 0:
                self.merged.add(rama)
            with open(os.path.join(self.root, ".lineas", f"linea-{j}.json"), "w",
                      encoding="utf-8") as f:
                json.dump({"linea": f"linea-{j}", "rama": rama, "pm": "PM-a",
                           "branch": rama, "project": self.proyecto,
                           "base": BASE}, f)

    @property
    def qdir(self):
        return os.path.join(self.root, ".lanzar")

    def _git_falso(self, args, **kwargs):
        if not args or args[0] != "git":
            return self._real_run(args, **kwargs)
        self.git_llamadas.append(tuple(args))
        cmds = list(args)
        cmd = cmds[3] if len(cmds) > 3 else ""
        if cmd == "rev-parse":
            ref = cmds[-1]
            if ref == refmain.COMMIT:
                return CompletedProcess(args, 0, SHA + "\n", "")
            head = self.heads.get(ref)
            return CompletedProcess(args, 0 if head else 128, (head or "") + "\n", "")
        if cmd == "merge-base":
            return CompletedProcess(args,
                                    0 if cmds[-2] in self.merged else 1, "", "")
        if cmd == "for-each-ref":
            merged = any(a.startswith("--merged=") for a in cmds)
            salida = ("".join(f"{r}\n" for r in self.merged) if merged else
                      "".join(f"{r} {h}\n" for r, h in self.heads.items()))
            return CompletedProcess(args, 0, salida, "")
        return CompletedProcess(args, 0, "", "")

    def tomar_foto(self):
        self.git_llamadas = []
        self._real_run = subprocess.run
        recibos = mock.patch.object(motor, "_recibos_de",
                                    wraps=motor._recibos_de)
        cola = mock.patch.object(gate_cola, "_leer", wraps=gate_cola._leer)
        git = mock.patch("subprocess.run", side_effect=self._git_falso)
        with recibos as r, cola as c, git:
            foto = pulso.foto(self.gestion, ahora=AHORA)
        self.assertEqual(foto["esquema"], 1)
        return r.call_count, c.call_count, len(self.git_llamadas)

    def test_una_lectura_por_refresco_con_veinticuatro_pedidos(self):
        recibos, cola, git = self.tomar_foto()
        self.assertTrue(
            recibos <= 4 and cola <= 4 and git <= 2 * L + 4,
            f"recibos={recibos} gate-cola={cola} git={git} "
            f"({N} pedidos, {L} líneas): {len(self.git_llamadas)} llamadas")


if __name__ == "__main__":
    unittest.main()
