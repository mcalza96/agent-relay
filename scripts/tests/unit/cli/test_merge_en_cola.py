"""MERGE-EN-COLA · candados del merge encolado y del turno de la suite completa.

Todo con dobles (protocolo-tests M-49): ni git, gh, suites ni subprocesos
reales. Los cuatro candados del ticket se fijan aquí sobre el camino del worker.
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
import cli.dev_worktree as dev_worktree  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
PR = 7
PID = "MEC--PM-x--001"
COMPLETA = ["x", "python3", "-m", "unittest", "discover", "-s", "scripts/tests"]


class Base(unittest.TestCase):
    def setUp(self):
        self._sin_precheck = worktree_fixture.sin_precheck(self)
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        self.sha = "a" * 40
        self.directorio = str(base / ".scrum-worktrees" / "app" / PID)
        self.entry = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                      "base": "0" * 40, "gestion": str(self.gestion),
                      "directory": self.directorio, "session": "ses-mec",
                      "pm": "PM-x", "ticket": "MERGE-EN-COLA"}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        self._receipt(preview=None)
        for parche in (patch.object(gate_cola, "despertar", lambda g: None),
                       patch.object(gate_cola, "_despertar", lambda g: None),
                       patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p)),
                       patch.object(frontera, "cupo_carril", return_value=1),
                       patch.object(frontera, "reclamo_carril",
                                    side_effect=lambda pedidos, conc, carril, clave=None: next(
                                        iter(sorted((p for p in pedidos
                                                     if p.get("estado") == "encolado"),
                                                    key=clave or (lambda p: p.get("seq", 0)))), None))):
            parche.start()
            self.addCleanup(parche.stop)

    def _receipt(self, *, preview="__ausente__", pr=PR):
        datos = dict(self.entry, status="delivered", pr_head=self.sha,
                     rojo={"head": self.sha})
        if pr is not None:
            datos["pr"] = pr
        if preview != "__ausente__":
            datos["preview"] = preview
        (self.root / ".lanzar" / f"{PID}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        worktree_fixture.revisar_ok(self.root, PID, self.sha)
        return datos

    def _firmar(self, buzon):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, self.sha)

    def _pedidos(self, tipo="merge"):
        return [p for p in gate_cola._leer(str(self.gestion)) if p.get("tipo") == tipo]

    def _worker(self):
        return gate_cola.avanzar(str(self.gestion))

    def _cierra_en_worker(self):
        """Doble del cierre real: recibo `closed` y aviso `[encargo]` al PM."""
        def worker(root, request_id, pr, **kw):
            recibo = self.root / ".lanzar" / f"{PID}.delivery"
            datos = json.loads(recibo.read_text(encoding="utf-8"))
            datos["status"] = "closed"
            recibo.write_text(json.dumps(datos), encoding="utf-8")
            ruteo.enviar(root, "resultado", "mergear",
                         f"[encargo] MEC integrado: PR #{pr} mergeado en main; cerrado",
                         pm="PM-x")
            return {"status": "closed"}
        return worker


class EncolaTest(Base):
    def test_aprobar_no_lanza_suite_y_deja_pedido_merge_para_el_worker(self):
        # Rojo sin el fix: `aprobar` mergeaba en línea y lanzaba la suite.
        with patch.object(subprocess, "check_output",
                          side_effect=AssertionError("aprobar lanzó un proceso")), \
             patch.object(dw_cierre, "mergear",
                          side_effect=AssertionError("merge en línea")), \
             patch.object(dw_gate, "gate",
                          side_effect=AssertionError("suite en línea")), \
             patch.object(dw_gate, "_correr_en_temporal",
                          side_effect=AssertionError("suite en temporal")):
            fila = self._firmar("claude")
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        pedidos = self._pedidos()
        self.assertEqual(len(pedidos), 1)
        pedido = pedidos[0]
        self.assertEqual(pedido["tipo"], "merge")
        self.assertEqual(pedido["head"], self.sha)
        self.assertTrue(pedido["merge_auto"])
        self.assertEqual(pedido["origen"], {"request_id": PID, "pr": PR})
        self.assertEqual(pedido["estado"], "encolado")
        with patch.object(dw_cierre, "mergear", side_effect=self._cierra_en_worker()):
            self.assertEqual(self._worker(), [(pedido["id"], "ok")])
        self.assertEqual(json.loads(
            (self.root / ".lanzar" / f"{PID}.delivery").read_text())["status"], "closed")

    def test_mergear_cli_tambien_encola_sin_correr_la_suite(self):
        # Punto 3: `dev_worktree.py mergear --pr N` del PO encola; no queda
        # camino manual que corra la suite de merge sin turno.
        salida = io.StringIO()
        with patch.object(dw_cierre, "_entry", return_value=self.entry), \
             patch.object(dw_cierre, "_pedidos_de_pr", return_value=[PID]), \
             patch.object(dw_cierre, "mergear",
                          side_effect=AssertionError("merge en línea desde la CLI")), \
             contextlib.redirect_stdout(salida):
            self.assertEqual(dev_worktree.main(
                ["mergear", str(self.root), "--pr", str(PR), "--completo"]), 0)
        self.assertEqual(json.loads(salida.getvalue())["estado"], "merge-encolado")
        pedido = self._pedidos()[0]
        self.assertEqual(pedido["origen"], {"request_id": PID, "pr": PR})
        self.assertIsNone(pedido["head"])  # retoque del PO: sin head firmado


class TurnoTest(Base):
    def setUp(self):
        super().setUp()
        self.capturado = {}
        # El drenador del gate hereda la marca de turno: sin esto, este par de
        # unitarios heredaría su entorno y dejaría de medir «sin turno».
        limpio = {k: v for k, v in os.environ.items()
                  if k != gate_cola.TURNO_HIJO_ENV}
        parche = patch.dict(os.environ, limpio, clear=True)
        parche.start()
        self.addCleanup(parche.stop)

    def _capture(self, args, cwd, env, tope):
        self.capturado.update(env)
        return 0, ""

    def _correr(self):
        # `_correr_en_temporal` desbloquea el worktree con subprocess.run en el
        # `finally`; sin doble, el protocolo-tests lo ve como proceso real.
        with patch.object(dw_gate, "git", return_value=""), \
             patch.object(dw_gate.subprocess, "run",
                          return_value=subprocess.CompletedProcess([], 0)), \
             patch.object(dw_gate, "_correr_con_tope", side_effect=self._capture):
            return dw_gate._correr_en_temporal(
                str(self.project), self.sha, " ".join(COMPLETA[1:]))

    def test_sin_marca_la_suite_completa_no_lleva_marca_y_sale_por_el_guard(self):
        # Rojo sin el fix: `_correr_en_temporal` ponía la marca siempre.
        self.assertEqual(self._correr(), (0, ""))
        self.assertNotIn(gate_cola.TURNO_HIJO_ENV, self.capturado)
        with self.assertRaises(SystemExit) as ctx:
            gate_cola.reclamar_turno(COMPLETA, entorno=self.capturado)
        self.assertEqual(str(ctx.exception), gate_cola.MENSAJE_SUITE_MANUAL)

    def test_con_marca_la_hija_la_hereda_y_pasa_el_guard(self):
        with patch.dict(os.environ, {gate_cola.TURNO_HIJO_ENV: "1"}):
            self.assertEqual(self._correr(), (0, ""))
        self.assertEqual(self.capturado[gate_cola.TURNO_HIJO_ENV], "1")
        self.assertEqual(gate_cola.reclamar_turno(COMPLETA, entorno=self.capturado),
                         ("heredado", 0.0))


class PrioridadTest(Base):
    def test_merge_encolado_pasa_antes_que_entrega_encolada_antes(self):
        gate_cola.encolar(str(self.project), sha="b" * 40, tipo="entrega",
                          ticket="OTRO", root=str(self.root),
                          request_id="OTRO--PM-x--001")
        self._firmar("claude")
        self.assertEqual([p["tipo"] for p in self._pedidos()], ["merge"])
        elegido = gate_cola._reclamar(str(self.gestion))
        self.assertEqual(elegido["tipo"], "merge")
        self.assertEqual(elegido["id"], self._pedidos()[0]["id"])


class FlujoCompletoTest(Base):
    def test_registrar_aprobar_worker_cerrado_y_aviso(self):
        self._receipt(pr=None)  # registrar-pr todavía no puso el PR en el recibo
        observado = {"pr": PR, "pr_head": self.sha, "pr_repo": "owner/app",
                     "pr_branch": f"dev/{PID}"}
        dobles = [
            patch.object(dw_registro, "_entry", return_value=self.entry),
            patch.object(dw_registro, "_pr_registration", return_value=observado),
            patch.object(dw_registro, "git", side_effect=lambda repo, *a:
                         "git@github.com:owner/app.git\n" if a[:1] == ("config",) else ""),
            patch.object(dw_registro, "_traer_revision", return_value=None),
            patch.object(dw_registro, "_cambia_matriz_harness", return_value=False),
            patch.object(dw_registro, "_rechazo_congela", return_value=None),
            patch.object(dw_registro, "_exigir_frontera", return_value=None),
            patch.object(dw_registro, "_ancestor", return_value=True),
            patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
            patch("board.status.frenar", return_value=("ok", "")),
            patch("worktree.pr_watch.pull_identity", return_value=observado),
            patch("worktree.pr_watch._gh", side_effect=lambda repo, *a: "owner/app\n"
                  if a[:2] == ("repo", "view") else json.dumps([[]])),
            patch("worktree.deploy.cupo", return_value=0),
            patch("worktree.deploy.aviso", return_value=None),
            patch.object(dw_registro, "_avisar_pr_al_po", return_value=None),
        ]
        with contextlib.ExitStack() as pila:
            for parche in dobles:
                pila.enter_context(parche)
            dw_registro.register_pr(str(self.root), PID, PR, self.sha)
        self.assertEqual(self._pedidos(), [])
        with patch.object(subprocess, "check_output",
                          side_effect=AssertionError("sin subprocesos")):
            self._firmar("PO")
            fila = self._firmar("claude")
        pedido = self._pedidos()[0]
        self.assertEqual(fila["merge_auto"]["gate_pedido"], pedido["id"])
        enviados = []
        with patch.object(dw_cierre, "mergear", side_effect=self._cierra_en_worker()), \
             patch.object(inbox, "send",
                          side_effect=lambda r, to, fr, txt: enviados.append((to, txt)) or "M-1"):
            self.assertEqual(self._worker(), [(pedido["id"], "ok")])
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["status"], "closed")
        # El worker emite el `[encargo]` del cierre y el `[aviso]` del gate.
        self.assertEqual([to for to, _ in enviados], ["PM-x", "PM-x"])
        self.assertEqual(sum(txt.startswith("[encargo]") for _, txt in enviados), 1)
        self.assertEqual(sum(txt.startswith("[aviso]") for _, txt in enviados), 1)


if __name__ == "__main__":
    unittest.main()
