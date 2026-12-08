"""MERGE-AL-REGISTRAR · la firma que llega antes del registro también mergea.

Tres candados con dobles: ni git, gh, suites ni subprocesos reales. Reales son
`aprobar`, `merge_si_cumple`, `register_pr`/`completar`, `exigir` y los recibos.
"""
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import messaging.mailbox as inbox  # noqa: E402
import worktree_fixture  # noqa: E402
import firma_fixture  # noqa: E402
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
        for parche in (patch.object(gate_cola, "despertar", lambda g: None),
                       patch.object(gate_cola, "_despertar", lambda g: None),
                       patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p)),
                       patch.object(frontera, "cupo_carril", return_value=1)):
            parche.start()
            self.addCleanup(parche.stop)
        self._receipt()


    def _worker(self):
        return gate_cola.avanzar(str(self.gestion))

    def _buzones(self):
        return {b.stem: [m.text for m in inbox.messages(str(self.root), b.stem)]
                for b in self.root.glob("*.md")}


    def _receipt(self):
        """Entrega pendiente, aún sin `pr`: registrar-pr todavía no corrió."""
        path = self.root / ".lanzar" / f"{PID}.delivery"
        path.write_text(json.dumps(dict(self.entry, status="delivered")), encoding="utf-8")
        worktree_fixture.revisar_ok(self.root, PID, HEAD)
        return path

    def _firmar(self, buzon):
        return firma_fixture.firmar(self.root, self.gestion, PR, HEAD, {"PO": "po", "claude": "tecnica"}[buzon])




@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class MergeAlRegistrarTest(Base):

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
            antes = self._buzones()
            with patch.object(dw_cierre, "mergear", side_effect=ValueError("boom")):
                self._worker()
        # EVENTOS-T1c: the binary writes the alarm into the real mailboxes.
        enviados = [(b, txt) for b, filas in self._buzones().items()
                    for txt in filas[len(antes.get(b, [])):]]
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
