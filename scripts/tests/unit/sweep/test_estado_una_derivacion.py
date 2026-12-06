#!/usr/bin/env python3
"""ESTADO-UNA-DERIVACION: one derivation per row per fondo pass.

Lock: a counter on `status._derivado_con_motivo` and a 30-row gestion; one
`barrido._pasada_barrido_fondo` pass calls it at most 30 times. RUST-70 moved
the row decision into the binary, so counting `status.estado_derivado` went
vacuous (0 calls per pass): the single per-row derivation site is now
`_derivado_con_motivo` (one call per row; each fans out to two
`status.derivar` bridge round-trips, gather + retry with cierre facts, plus
one `status.estado_de` parse and one `status.texto_auto` per changed row).
Before the change the pass derived 120 times (`sincronizar` 30, tick to
`lanzables` 30, `check` via `_filas_status` 30 + `lanzables` 30). Second
assert: the `lanzables` list read inside the fondo equals the one outside.

The `con_fondo` scope is set by `barrido_maquina.en_celda`, which wraps the
pass (M-907/M-921: the new logic lives in the new module, `barrido.py` does
not grow).

Git and the commit are doubles: no test launches a real process. `check` is
represented by its two reads over the gestion (`_filas_status` and
`lanzables`), which are the ones holding the counter; its CLI is not run.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import sweep.sweep as barrido  # noqa: E402
import sweep.machine_sweep as barrido_maquina  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import observe.observe_devs as observa_devs  # noqa: E402
import core.projects as proyectos  # noqa: E402
import board.status as status  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
FILAS = 30


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `lanzables` es el binario real


@integracion
@worktree_fixture.lento("binario `relay lanzables` real (deriva una fila dentro y fuera del fondo)")
class EstadoUnaDerivacionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self.repo = os.path.join(self.tmp.name, "proj")
        os.makedirs(os.path.join(self.repo, ".git"))
        self.gestion = os.path.join(self.tmp.name, "ges")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.root, ".lineas"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        proyectos.registrar(self.repo, self.gestion, casa=self.casa)
        self.tickets = [f"T-{i:02d}" for i in range(FILAS)]
        self.tablero([f"| {t} título | pm/x | — | in progress | PM-x | - | 2026-11-25 |"
                      for t in self.tickets])
        for t in self.tickets:
            with open(os.path.join(self.gestion, "epic-x", "tickets", t + ".md"),
                      "w", encoding="utf-8") as f:
                f.write(f"# {t}\n\n## Files\n\n- `scripts/{t.lower()}.py`\n")
        with open(os.path.join(self.root, "PM-x.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-x"))
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)
        with open(os.path.join(self.root, ".lineas", "l-0.json"), "w", encoding="utf-8") as f:
            json.dump({"linea": "l-0", "pm": "PM-x", "branch": "pm/l-0",
                       "status": "open"}, f)

        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        git = mock.patch.object(status.subprocess, "run", return_value=type(
            "R", (), {"returncode": 1, "stdout": ""})())
        git.start()
        self.addCleanup(git.stop)
        for objetivo, nombre in ((status.gmod, "commitear"),
                                 (barrido.costo_fondo, "anotar"),
                                 (observa_devs, "muestrear_tokens")):
            parche = mock.patch.object(objetivo, nombre, return_value=[])
            parche.start()
            self.addCleanup(parche.stop)
        parche = mock.patch("wakeup.wake_loop.puede_lanzar", return_value=(True, None))
        parche.start()
        self.addCleanup(parche.stop)
        parche = mock.patch("worktree.pr_watch.pedidos_vivos_por_linea", return_value={})
        parche.start()
        self.addCleanup(parche.stop)

        real = status._derivado_con_motivo
        self.llamadas = 0

        def contar(*args, **kwargs):
            self.llamadas += 1
            return real(*args, **kwargs)

        parche = mock.patch.object(status, "_derivado_con_motivo", contar)
        parche.start()
        self.addCleanup(parche.stop)

        def falso_tick(root, project=None):
            self.dentro = lanzables.lanzables(self.gestion)
            return None

        def falso_barrer(repo):
            # Las dos lecturas que `inbox check` hace de la gestión.
            inbox._filas_status(self.gestion)
            inbox.lanzables(self.gestion)
            return []

        for objetivo, nombre, efecto in ((lanzar, "tick", falso_tick),
                                         (barrido, "barrer", falso_barrer)):
            parche = mock.patch.object(objetivo, nombre, side_effect=efecto)
            parche.start()
            self.addCleanup(parche.stop)

    def tablero(self, filas):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")

    def test_una_pasada_llama_a_estado_derivado_a_lo_mas_30_veces(self):
        barrido_maquina.en_celda(barrido._pasada_barrido_fondo, self.casa)
        self.assertLessEqual(self.llamadas, FILAS)
        # RUST-70: la pasada deriva en el binario (`relay status` +
        # `relay lanzables`); Python no deriva ninguna fila.
        # Replacement: crates/relay-cli/tests/status_cli.rs::migrar_informa_desfase_con_motivo
        # + crates/relay-cli/src/cmd/status_eval.rs::pruebas::una_lectura_por_repo_y_por_evaluacion.
        self.assertEqual(self.llamadas, 0)

    def test_lanzables_dentro_del_fondo_es_igual_que_fuera(self):
        barrido_maquina.en_celda(barrido._pasada_barrido_fondo, self.casa)
        fuera = lanzables.lanzables(self.gestion)
        self.assertEqual(len(fuera), FILAS)
        self.assertEqual(self.dentro, fuera)

    def test_check_a_mano_sigue_derivando_la_celda_atrasada(self):
        self.tablero(["| T-00 título | pm/x | — | in progress | PM-x | - | 2026-11-25 |"])
        pid = "T-00--PM-x--20261126000000-1"
        datos = {"id": pid, "ticket": "T-00", "project": self.repo,
                 "commit": "a" * 40, "status": "delivered", "gestion": self.gestion}
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)
        with mock.patch.object(status, "en_main", return_value=True):
            filas = {t: c[3] for _, t, c in inbox._filas_status(self.gestion)}
        self.assertTrue(filas["T-00"].startswith("closed"), filas["T-00"])

    def test_estado_derivado_con_celda_no_relee_status(self):
        with mock.patch.object(status, "_filas_derivadas",
                               side_effect=AssertionError("releyó STATUS")):
            estado = status.estado_derivado(
                "T-00", self.gestion, celda="reported (auto: x) 2026-11-25")
        self.assertEqual(estado, "reported")


if __name__ == "__main__":
    unittest.main()
