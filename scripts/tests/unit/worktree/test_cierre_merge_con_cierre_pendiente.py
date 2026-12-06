"""MERGE-CIERRE-NO-ROJO: merge en main con cierre fallido no es rojo de gate.

Todo con dobles: ni git, ni gh, ni procesos. Reproduce la fila G-2457/G-2459
(PR 948, head 6f257dd, main ea9812a3): el worktree del pedido tiene 29 entradas
`M ` en el índice, así que `close` falla en `_clean` aunque el merge ya entró.

Candados:
1. cierre sucio tras merge en main -> resultado `ok` + `cierre-pendiente`, un aviso con la lista literal;
2. segundo intento con worktree limpio -> cierra sin aviso nuevo;
3. dos pendientes del mismo (pr, head, main) -> un solo aviso;
4. fallo real del gate sigue `rojo`;
5. la causa nombra los archivos sucios.
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gate.queue as gate_cola
import core.config as modulo_gestion
import messaging.routing as ruteo
from worktree import close as dw_cierre
from worktree import state as nucleo
import worktree.state as state
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

PID = "AVISOS-SOLO-CON-ACCION--PM-ejecutable--20261201103828-72394"
TICKET = "AVISOS-SOLO-CON-ACCION"
HEAD = "6f257dd68eb70b211fbe950512b0efb8ace98eab"
MAIN = "ea9812a340f12e5edde5a9830245da5c6f93a38f"
ARCHIVOS = (".agent-relay/proyecto.toml, scripts/board/archive.py, "
            "scripts/gate/queue.py, scripts/worktree/register.py")
MOTIVO = "el worktree tiene cambios sin commit o archivos sin seguimiento: " + ARCHIVOS


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class CierreMergeConCierrePendiente(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.gestion = str(base / "gestion")
        self.root = str(Path(self.gestion) / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.project = str(base / "proj")
        self.entry = {"id": PID, "project": self.project, "ticket": TICKET,
                      "pm": "PM-ejecutable", "branch": f"dev/{PID}",
                      "directory": str(base / "wt"), "base": "c" * 40}
        self.data = {k: self.entry[k] for k in
                     ("id", "project", "branch", "base", "directory", "ticket", "pm")}
        self.data.update(status="delivered", commit=HEAD, pr_head=HEAD, pr=948)
        self.path = nucleo.receipt(self.root, PID)
        self._escribir(self.data)
        self.en_main = True
        self.fallo = ValueError(MOTIVO)
        self.avisos = []
        self.addCleanup(patch.stopall)
        patch.object(dw_cierre, "_entry", side_effect=lambda root, rid: dict(self.entry)).start()
        patch.object(dw_cierre, "receipt", side_effect=lambda root, rid: self.path).start()
        patch.object(dw_cierre, "_en_main", side_effect=lambda project, sha: self.en_main).start()
        patch.object(dw_cierre, "_barrido_tras_merge", lambda root: None).start()
        patch.object(dw_cierre, "close", side_effect=self._cerrar).start()
        patch.object(ruteo, "enviar", side_effect=self._avisar).start()

    def _escribir(self, datos):
        self.path.write_text(json.dumps(datos, ensure_ascii=False), encoding="utf-8")

    def _leer(self):
        return json.loads(self.path.read_text(encoding="utf-8"))

    def _cerrar(self, *args, **kwargs):
        if self.fallo:
            raise self.fallo
        return dict(self._leer(), status="closed")

    def _avisar(self, root, clase, remitente, texto, **kw):
        self.avisos.append((clase, texto, kw))
        return "M-1"

    def _intentar(self):
        """Devuelve (resultado, error): el fallo de la base es dato, no excepción."""
        try:
            resultado = dw_cierre.cerrar_merge_pedido(
                self.root, PID, dict(self.entry), dict(self.data), 948, MAIN, "db-falsa")
            return resultado, None
        except ValueError as exc:
            return None, str(exc)

    def _pendiente(self, resultado, error):
        self.assertIsNone(error, f"el cierre tras un merge en main no debe ser rojo: {error}")
        self.assertEqual(resultado["estado"], "ok")
        pendiente = resultado["cierre-pendiente"]
        self.assertEqual((pendiente["pr"], pendiente["head"], pendiente["main"]),
                         (948, HEAD, MAIN))
        self.assertIn(".agent-relay/proyecto.toml", pendiente["motivo"])
        self.assertIn("scripts/worktree/register.py", pendiente["motivo"])
        self.assertEqual(self._leer()["cierre-pendiente"], pendiente)
        self.assertEqual(self._leer()["status"], "delivered")  # lo reintenta el motor
        # El motor ya tiene la causa registrada como avisada: no abre un segundo aviso.
        self.assertEqual(self._leer()["excepcion"],
                         {"regla": "reconciliar", "motivo": pendiente["motivo"],
                          "commit": HEAD})
        self.assertIn("avisado_ts", self._leer())
        return pendiente

    # 1: veredicto ok + pendiente marcado, un aviso con la lista literal.
    def test_worktree_sucio_tras_merge_en_main_es_ok_con_cierre_pendiente(self):
        resultado, error = self._intentar()
        pendiente = self._pendiente(resultado, error)
        self.assertEqual(len(self.avisos), 1)
        clase, texto, kw = self.avisos[0]
        self.assertEqual(clase, "tecnico")
        self.assertIn(".agent-relay/proyecto.toml", texto)
        self.assertIn("scripts/gate/queue.py", texto)
        self.assertIn("cierre pendiente", texto)
        self.assertEqual(kw["pr"], 948)

    # 2: el reintento solo cierra; no hay aviso nuevo.
    def test_segundo_intento_con_worktree_limpio_cierra_sin_aviso_nuevo(self):
        self._pendiente(*self._intentar())
        self.fallo = None
        resultado, error = self._intentar()
        self.assertIsNone(error)
        self.assertEqual(resultado["status"], "closed")
        self.assertEqual(len(self.avisos), 1)

    # 3: dos pendientes del mismo (pr, head, main) comparten un solo aviso.
    def test_dos_cierres_pendientes_del_mismo_hecho_un_solo_aviso(self):
        self._pendiente(*self._intentar())
        self._pendiente(*self._intentar())
        self.assertEqual(len(self.avisos), 1)

    # 4: un fallo real del gate sigue rojo y no se marca como pendiente.
    def test_fallo_real_del_gate_sigue_rojo(self):
        marcado = self._pendiente(*self._intentar())  # el cambio no altera el fallo real
        self.en_main = False
        self.fallo = ValueError("el worktree avanzó después de entregar")
        resultado, error = self._intentar()
        self.assertIsNone(resultado)
        self.assertIn("merge hecho", error)
        self.assertIn("el worktree avanzó después de entregar", error)
        self.assertEqual(self._leer()["cierre-pendiente"], marcado)  # sin marca nueva
        self.assertEqual(len(self.avisos), 1)

    # 5: la causa literal nombra los archivos que ensucian el worktree.
    def test_lista_de_archivos_en_la_causa_literal(self):
        sucios = "\n".join(f"M  {ruta}" for ruta in ARCHIVOS.split(", "))
        with patch.object(state, "git", return_value=sucios):
            try:
                state._clean(str(self.entry["directory"]))
                error = None
            except ValueError as exc:
                error = str(exc)
        self.assertIsNotNone(error)
        for ruta in ARCHIVOS.split(", "):
            self.assertIn(ruta, error)

    # La fila queda ok con la marca aparte; el drenador no reenvía el aviso.
    def test_fila_de_la_cola_ok_con_cierre_pendiente_marcado(self):
        (Path(self.gestion) / ".sesiones").mkdir(parents=True, exist_ok=True)
        fila = {"id": "G-2457", "seq": 2457, "tipo": "merge", "estado": "corriendo",
                "pr": 948, "ticket": TICKET, "root": self.root, "sha": HEAD, "head": HEAD}
        ruta = Path(self.gestion) / ".sesiones" / "gate-cola.jsonl"
        ruta.write_text(json.dumps(fila, ensure_ascii=False) + "\n", encoding="utf-8")
        pedido = dict(fila, estado="corriendo")
        pendiente = {"pr": 948, "head": HEAD, "main": MAIN, "motivo": MOTIVO}

        def continuar(_pedido):
            return {"estado": "ok", "cierre-pendiente": pendiente}

        with patch.object(gate_cola, "continuar_merge", side_effect=continuar), \
             patch.object(gate_cola, "despertar", lambda gestion: None, create=True):
            estado, detalle = gate_cola.ejecutar_merge(pedido)
        self.assertEqual(estado, "ok")
        self.assertIn(".agent-relay/proyecto.toml", detalle)
        guardada = json.loads(ruta.read_text(encoding="utf-8").splitlines()[0])
        self.assertEqual(guardada["cierre-pendiente"], pendiente)

    # G-2459: un cierre pendiente no abre un segundo gate del mismo merge.
    def test_cierre_pendiente_no_reencola_otro_gate_del_merge(self):
        gestion = Path(self.gestion)
        (gestion / ".sesiones").mkdir(parents=True, exist_ok=True)
        fila = {"id": "G-2457", "seq": 2457, "tipo": "merge", "estado": "ok",
                "pr": 948, "ticket": TICKET, "root": self.root, "sha": HEAD, "head": HEAD,
                "cierre-pendiente": {"pr": 948, "head": HEAD, "main": MAIN,
                                     "motivo": MOTIVO}}
        ruta = gestion / ".sesiones" / "gate-cola.jsonl"
        ruta.write_text(json.dumps(fila, ensure_ascii=False) + "\n", encoding="utf-8")
        with patch.object(modulo_gestion, "raiz_gestion", return_value=self.gestion), \
             patch.object(gate_cola, "despertar", lambda gestion: None, create=True):
            nueva = gate_cola.encolar(self.project, sha=HEAD, tipo="merge",
                                      pr=948, ticket=TICKET, etapa="merge")
        self.assertEqual(nueva["id"], "G-2457")
        self.assertEqual(len(ruta.read_text(encoding="utf-8").splitlines()), 1)


if __name__ == "__main__":
    unittest.main()
