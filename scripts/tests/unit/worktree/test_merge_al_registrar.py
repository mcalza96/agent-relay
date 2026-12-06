"""MERGE-AL-REGISTRAR · la firma que llega antes del registro también mergea.

Tres candados con dobles: ni git, gh, suites ni subprocesos reales. Reales son
`aprobar`, `merge_si_cumple`, `register_pr`/`completar`, `exigir` y los recibos.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import messaging.mailbox as inbox  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MAR--PM-x--001"
HEAD = "a" * 40


class Base(unittest.TestCase):
    def setUp(self):
        worktree_fixture.sin_precheck(self)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        directorio = str(base / ".scrum-worktrees" / "app" / PID)
        self.entry = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                      "base": "0" * 40, "gestion": str(self.gestion),
                      "directory": directorio, "session": "ses-mar"}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        # RUST-41 R6: el cupo lo sirve `relay gate`; estos candados prueban
        # el flujo de firmas, no la regla (Rust `carril.rs`): el seam se dobla
        # con el primero encolado, sin procesos. `despertar` es el nombre que
        # usa `encolar`; `_despertar`, el alias vecino.
        def _primero(pedidos, conc, carril, clave=None):
            ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                               key=clave or (lambda p: p.get("seq", 0)))
            return ordenados[0] if ordenados else None
        for parche in (patch.object(gate_cola, "despertar", lambda g: None),
                       patch.object(gate_cola, "_despertar", lambda g: None),
                       patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p)),
                       patch.object(frontera, "cupo_carril", return_value=1),
                       patch.object(frontera, "reclamo_carril", side_effect=_primero)):
            parche.start()
            self.addCleanup(parche.stop)
        self._receipt()

    def _pedidos_merge(self):
        return [p for p in gate_cola._leer(str(self.gestion)) if p.get("tipo") == "merge"]

    def _worker(self):
        return gate_cola.avanzar(str(self.gestion))

    def _mergear_en_worker(self):
        """Completa el pedido encolado por el camino del worker y devuelve el doble."""
        pedido = self._pedidos_merge()[-1]
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as mergear:
            gate_cola.continuar_merge(pedido)
        return mergear

    def _receipt(self):
        """Entrega pendiente, aún sin `pr`: registrar-pr todavía no corrió."""
        path = self.root / ".lanzar" / f"{PID}.delivery"
        path.write_text(json.dumps(dict(self.entry, status="delivered")), encoding="utf-8")
        worktree_fixture.revisar_ok(self.root, PID, HEAD)
        return path

    def _firmar(self, buzon):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, HEAD)

    def _dobles_gate(self):
        """Registrar-pr real hasta `completar`, sin red, git, suite ni cola."""
        observado = {"pr": PR, "pr_head": HEAD, "pr_repo": "owner/app",
                     "pr_branch": self.entry["branch"]}
        return [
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

    def _registrar(self):
        with contextlib.ExitStack() as pila:
            for parche in self._dobles_gate():
                pila.enter_context(parche)
            return dw_registro.register_pr(str(self.root), PID, PR, HEAD)


@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class MergeAlRegistrarTest(Base):
    def test_firma_antes_de_registrar_encola_una_sola_vez(self):
        # Rojo sin el fix: `aprobar` no ve pedidos y nadie reevaluaba después.
        # MERGE-EN-COLA: el merge lo hace el worker sobre el pedido encolado.
        self._firmar("PO")
        self._firmar("claude")
        self.assertEqual(self._pedidos_merge(), [])
        self._registrar()
        self.assertEqual(len(self._pedidos_merge()), 1)
        mergear = self._mergear_en_worker()
        mergear.assert_called_once()
        self.assertEqual(mergear.call_args.args[:3], (str(self.root), PID, PR))
        self.assertEqual(mergear.call_args.kwargs["head"], HEAD)

    def test_registro_antes_de_firma_encola_una_sola_vez(self):
        self._registrar()
        self.assertEqual(self._pedidos_merge(), [])
        self._firmar("PO")
        self._firmar("claude")
        self.assertEqual(len(self._pedidos_merge()), 1)
        mergear = self._mergear_en_worker()
        mergear.assert_called_once()
        self.assertEqual(mergear.call_args.args[:3], (str(self.root), PID, PR))
        self.assertEqual(mergear.call_args.kwargs["head"], HEAD)

    def test_sin_firma_completa_registrar_no_encola(self):
        self._firmar("PO")
        self._registrar()
        self.assertEqual(self._pedidos_merge(), [])

    def test_registrar_no_duplica_el_aviso_si_falla_el_merge(self):
        # registrar-pr ya envió «PR listo»: la firma/registro solo encola, sin
        # aviso en línea; el aviso único lo manda el worker al drenar.
        self._firmar("PO")
        self._firmar("claude")
        path = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(path.read_text(encoding="utf-8"))
        datos["pr"] = PR
        datos["pr_head"] = HEAD
        path.write_text(json.dumps(datos), encoding="utf-8")
        with patch.object(aprobaciones, "alarma_merge_rojo",
                          wraps=aprobaciones.alarma_merge_rojo) as aviso:
            resultado = aprobaciones.merge_si_cumple(
                str(self.root), PR, HEAD, avisar=False)
            aviso.assert_not_called()
            self.assertEqual(resultado["estado"], "merge-encolado")
            enviados = []
            with patch.object(dw_cierre, "mergear", side_effect=ValueError("boom")), \
                 patch.object(inbox, "send",
                              side_effect=lambda r, to, fr, txt: enviados.append((to, txt)) or "M-1"):
                self._worker()
        self.assertTrue(enviados)
        self.assertEqual(len(enviados), len(set(enviados)))  # una vez por buzón
        # Sin PM resoluble el rojo va por al-dueño (RUTEO-POR-CLASE, candado 8).
        self.assertTrue(all(("[bloqueo]" in txt or "[al-dueño]" in txt)
                            for _, txt in enviados))

    def test_aprobar_si_avisa_desde_el_worker_cuando_falla_el_merge(self):
        # La vía de la firma conserva su aviso: ahora sale del worker, una vez.
        path = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(path.read_text(encoding="utf-8"))
        datos["pr"] = PR
        datos["pr_head"] = HEAD
        path.write_text(json.dumps(datos), encoding="utf-8")
        with patch.object(aprobaciones, "alarma_merge_rojo",
                          wraps=aprobaciones.alarma_merge_rojo) as aviso:
            self._firmar("PO")
            self._firmar("claude")
            aviso.assert_not_called()  # aprobar solo encola
            with patch.object(dw_cierre, "mergear", side_effect=ValueError("boom")):
                self._worker()
        aviso.assert_called_once()


if __name__ == "__main__":
    unittest.main()
