"""EVENTOS-ESPERA-B: un solo aviso por hecho, de tres emisores distintos.

Buzones reales en un `TemporaryDirectory`, como `test_un_mensaje_por_hecho`.
Dobles de `close` y `continuar_merge`; ni `subprocess` ni git directo (T1).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(HERE)
sys.path.insert(0, SCRIPTS)

import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402

X, Y, MERGE = "a" * 40, "b" * 40, "m" * 40
PR, PM = 703, "PM-703"
DETALLE = "candados: sin autorización"


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.proyecto = Path(self.tmp.name)
        (self.proyecto / ".agent-relay").mkdir()
        self.root = self.proyecto / "inbox"
        self.root.mkdir()
        (self.root / ".lanzar").mkdir()
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            '[roles.po]\nbuzon = "PO"\n[roles.tecnica]\nbuzon = "claude"\n',
            encoding="utf-8")
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)
        cierre = mock.patch.object(dw_cierre, "close", side_effect=self._close)
        self.close = cierre.start()
        self.addCleanup(cierre.stop)
        seguir = mock.patch.object(gate_cola, "continuar_merge", return_value={})
        seguir.start()
        self.addCleanup(seguir.stop)
        despierta = mock.patch.object(motor, "despertar")
        despierta.start()
        self.addCleanup(despierta.stop)

    def _close(self, root, request_id, sha, db_path, synchronize=False):
        return {"status": "closed", "despliegue": {"estado": "ok"}}

    def filas(self, buzon):
        return inbox.messages(str(self.root), buzon)

    def hechos(self):
        ruta = self.root / ".hechos.jsonl"
        return [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines()] \
            if ruta.exists() else []

    def alarma(self, head=X, detalle=DETALLE, mid="G-a"):
        pedido = {"id": mid, "tipo": "merge", "pr": PR, "head": head,
                  "sha": MERGE, "quien": PM, "merge_auto": True}
        return aprobaciones.alarma_merge_rojo(str(self.root), pedido, "rechazado", detalle)

    def cerrar(self, head=X, sha=MERGE, pid="T-703"):
        data = {"id": pid, "status": "delivered", "pr_head": head}
        entry = {"id": pid, "pm": PM}
        return dw_cierre._cerrar_merge_pedido(
            str(self.root), pid, entry, data, PR, sha, "db-falsa")

    def avisar(self, head=X, sha=MERGE, mid="G-a"):
        pedido = {"id": mid, "tipo": "merge", "pr": PR, "head": head,
                  "sha": sha, "quien": PM}
        return gate_cola._avisar(str(self.root), pedido, "ok", sha)

    def _assert_dos_filas(self, head=X):
        filas = self.filas(PM)
        self.assertEqual(len(filas), 2)
        vivos = [m for m in filas if m.unread]
        self.assertEqual(len(vivos), 1)
        leida = next(m for m in filas if not m.unread)
        self.assertIn("[bloqueo]", leida.text)
        self.assertIn("(sistema: reemplazado por M-", leida.text)
        self.assertIn(f"PR #{PR}", vivos[0].text)
        self.assertFalse(any(h["buzon"] == PM and h["head"] == f"{head} · {DETALLE}"
                             for h in self.hechos()))


class UnAvisoPorHecho(Base):
    # Criterio 1: rojo -> ok de cierre -> ok de gate.
    def test_01_secuencia_703(self):
        self.alarma()
        self.cerrar()
        self.avisar()
        self._assert_dos_filas()
        claves = [(h["clase"], h["objeto"], h["head"]) for h in self.hechos()]
        self.assertIn(("merge", f"PR {PR}", f"{X} · ok"), claves)

    # Criterio 1: el orden inverso de los dos ok da el mismo resultado.
    def test_01b_orden_inverso_de_los_ok(self):
        self.alarma()
        self.avisar()
        self.cerrar()
        self._assert_dos_filas()
        self.assertEqual(len([h for h in self.hechos() if h["head"] == f"{X} · ok"]), 1)

    # Criterio 2: dos rojos iguales dejan una fila; otro detalle reemplaza.
    def test_02_rojos_iguales_y_detalle_nuevo(self):
        self.alarma(mid="G-a")
        self.alarma(mid="G-b")
        self.assertEqual(len(self.filas(PM)), 1)
        self.assertEqual(len([m for m in self.filas(PM) if m.unread]), 1)
        self.alarma(detalle="otro motivo", mid="G-c")
        filas = self.filas(PM)
        self.assertEqual(len(filas), 2)
        self.assertEqual(len([m for m in filas if m.unread]), 1)
        self.assertIn("reemplazado por M-", filas[0].text)

    # Criterio 3: un head nuevo no deduplica contra el ok anterior.
    def test_03_head_nuevo_reemplaza_al_ok_viejo(self):
        self.cerrar(head=X, sha=MERGE)
        self.cerrar(head=Y, sha="n" * 40)
        filas = self.filas(PM)
        self.assertEqual(len(filas), 2)
        self.assertEqual(len([m for m in filas if m.unread]), 1)
        self.assertIn("reemplazado por M-", filas[0].text)
        claves = [(h["clase"], h["objeto"], h["head"]) for h in self.hechos()]
        self.assertIn(("merge", f"PR {PR}", f"{Y} · ok"), claves)
        self.assertNotIn(("merge", f"PR {PR}", f"{X} · ok"), claves)

    # Criterio 4: el motor reemplaza el [encargo] del commit viejo.
    def test_04_motor_encargo_por_commit(self):
        pid = "T-703--PM-703--001"
        entry = {"id": pid, "pm": PM, "ticket": "T-703"}
        ruta = dw_nucleo.receipt(str(self.root), pid)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        datos = {"id": pid, "status": "delivered", "project": str(self.proyecto)}
        ruta.write_text(json.dumps(datos), encoding="utf-8")

        motor._excepcion(str(self.root), entry, dict(datos, commit=X),
                         "registrar", "fallo X")
        vigente = json.loads(ruta.read_text(encoding="utf-8"))
        motor._excepcion(str(self.root), entry, dict(vigente, commit=Y),
                         "registrar", "fallo Y")
        vigente = json.loads(ruta.read_text(encoding="utf-8"))
        self.assertFalse(motor._excepcion(
            str(self.root), entry, dict(vigente, commit=Y), "registrar", "fallo Y"))

        filas = self.filas(PM)
        self.assertEqual(len(filas), 2)
        vivos = [m for m in filas if m.unread]
        self.assertEqual(len(vivos), 1)
        self.assertIn("fallo Y", vivos[0].text)
        leida = next(m for m in filas if not m.unread)
        self.assertIn("fallo X", leida.text)
        self.assertIn("reemplazado por M-", leida.text)
        self.assertEqual([h["head"] for h in self.hechos()], [Y])

    # Criterio 5: sin `hecho`, `enviar` se comporta exactamente como hoy.
    def test_05_sin_hecho_como_hoy(self):
        ruteo.enviar(str(self.root), "tecnico", "check", "[aviso] uno",
                     pm=PM, objeto="O", head="H")
        ruteo.enviar(str(self.root), "tecnico", "check", "[aviso] dos",
                     pm=PM, objeto="O", head="H")
        self.assertEqual(len(self.filas(PM)), 1)  # RUTEO-DEDUP-TECNICO ya en main
        ruteo.enviar(str(self.root), "firma", "check", "[aviso] firma x",
                     pm=PM, objeto="O", head="H")
        ruteo.enviar(str(self.root), "resultado", "check", "[aviso] resultado x",
                     pm=PM, objeto="O", head="H")
        self.assertEqual([(h["clase"], h["objeto"], h["head"])
                          for h in self.hechos()],
                         [("tecnico", "O", "H"), ("firma", "O", "H"),
                          ("resultado", "O", "H")])
        antes = len(self.hechos())
        ruteo.enviar(str(self.root), "estado", "check", "estado x",
                     objeto="O", head="H")
        self.assertEqual(len(self.hechos()), antes)


if __name__ == "__main__":
    unittest.main()
