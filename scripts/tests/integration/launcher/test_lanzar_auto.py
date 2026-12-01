"""Candados LANZAR-AUTO (F2 de CUPO-OCIOSO): el lanzador lanza solo lo lanzable.

- Con cupo, PM inactivo y lanzable, el tick encola exactamente 1 pedido con `auto: true`.
- Con solape, dependencia abierta, «NO lanzar», `.pausa` o `.lanzar-auto-off`, no encola.
- No se encola dos veces el mismo ticket con pedido en vuelo.
- `lanzar.py` no tiene regla de elegibilidad propia: todo pasa por `lanzables()`.
"""
import glob
import json
import os
import sys
import unittest
from unittest import mock

from integracion import salta_en_rapido

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
from worktree.state import lanzar_modulo  # noqa: E402
lanzar = lanzar_modulo()  # noqa: E402
import board.launchable as lanzables  # noqa: E402
from integration.launcher import test_lanzar  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
STREAM_CODEX = (json.dumps({"type": "thread.started", "thread_id": "hilo-auto"}) + "\n"
                + json.dumps({"type": "turn.started"}) + "\n")


@salta_en_rapido
@lento('tick de auto sobre el worktree real del fixture de LanzarTest')
class LanzarAutoTest(unittest.TestCase):
    setUp, tearDown = test_lanzar.LanzarTest.setUp, test_lanzar.LanzarTest.tearDown
    _prompt = test_lanzar.LanzarTest._prompt
    _runner_once = test_lanzar.LanzarTest._runner_once

    def _gestion(self):
        return self.tmp.name  # el proyecto ES la gestión (sin .scrum.toml: raiz = proyecto)

    def _fila(self, ticket, lane="pm/a", dep="-", state="pending"):
        return f"| {ticket} algo | {lane} | {dep} | {state} | - | - | 2026-11-23 |\n"

    def _status(self, *filas):
        epic = os.path.join(self._gestion(), "epic-Q")
        os.makedirs(os.path.join(epic, "tickets"), exist_ok=True)
        with open(os.path.join(epic, "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def _ticket(self, ticket, archivos, prompt=True):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        if prompt:  # LANZAR-SIN-TURNO-PM: el ticket trae su propio prompt lanzable
            cuerpo += (f"\n## Prompt dev\n\nTO: dev-{ticket}\n\n"
                       f"Lee {ticket}.md, haz el trabajo y escribe "
                       f"epic-Q/reports/{ticket}.md con el SHA (D-26b).\n")
        with open(os.path.join(self._gestion(), "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def _auto(self, **kw):
        kw.setdefault("project", self.project)
        return lanzar.lanzar_auto(self.root, **kw)

    def _encolados(self):
        return sorted(glob.glob(os.path.join(self.root, ".lanzar", "*.json")))

    def _avisos(self, buzon):
        return [m.text for m in inbox.messages(self.root, buzon)]

    def test_con_cupo_pm_inactivo_y_lanzable_encola_exactamente_uno_con_auto(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        qids = self._auto()
        self.assertEqual(len(qids), 1)
        (ruta,) = self._encolados()
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertTrue(pedido["auto"])
        self.assertEqual((pedido["pm"], pedido["ticket"]), ("PM-a", "QQ-1"))
        self.assertEqual(pedido["expected"], "epic-Q/reports/QQ-1.md")
        self.assertTrue(os.path.isfile(pedido["prompt"]))
        with open(pedido["prompt"], encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("TO: dev-QQ-1", texto.splitlines()[0])
        self.assertIn("QQ-1.md", texto)  # ruta del ticket
        self.assertIn("epic-Q/reports/QQ-1.md", texto)  # reporte esperado
        self.assertIn("D-26b", texto)
        avisos_pm = self._avisos("PM-a")
        avisos_po = self._avisos("PO")
        # LANZAR-SIN-TURNO-PM: el PM solo recibe el informativo `lanzado solo`.
        self.assertTrue(any("lanzado solo:" in a for a in avisos_pm), avisos_pm)
        self.assertFalse(any("lanzamiento automático" in a for a in avisos_pm), avisos_pm)
        self.assertFalse(any("QQ-1" in a and "lanzable" in a for a in avisos_po), avisos_po)

    def test_maximo_uno_por_tick_por_defecto_y_dos_si_el_umbral_lo_pide(self):
        self._status(self._fila("QQ-1"), self._fila("QQ-2"))
        self._ticket("QQ-1", ["scripts/a.py"])
        self._ticket("QQ-2", ["scripts/b.py"])
        self.assertEqual(len(self._auto()), 1)
        for p in self._encolados():
            os.remove(p)
        # MOTOR-RECIBO-UNICO: el recibo nace al encolar y es la fuente del estado;
        # retirar el pedido es quitar también su recibo (ticket, Alcance 4).
        for p in glob.glob(os.path.join(self.root, ".lanzar", "*.delivery")):
            os.remove(p)
        with mock.patch.object(umbrales, "lanzar_auto_por_tick", 2):
            self.assertEqual(len(self._auto()), 2)
        self.assertEqual(len(self._encolados()), 2)

    def test_sin_regla_propia_todo_pasa_por_lanzables(self):
        # STATUS con marca «NO lanzar», pero la única lista dice lanzable:
        # el automático obedece a lanzables(), no a su propio filtro.
        self._status(self._fila("QQ-1", state="pending (NO lanzar hasta OK dueño)"))
        self._ticket("QQ-1", ["scripts/a.py"])
        with mock.patch.object(lanzables, "lanzables",
                               return_value=[{"ticket": "QQ-1", "pm": "PM-a",
                                              "files": ["scripts/a.py"], "motivo": None}]):
            self.assertEqual(len(self._auto()), 1)
        for p in self._encolados():
            os.remove(p)
        # Y al revés: STATUS limpio, pero lanzables() veta → no se encola.
        self._status(self._fila("QQ-1"))
        with mock.patch.object(lanzables, "lanzables",
                               return_value=[{"ticket": "QQ-1", "pm": "PM-a",
                                              "files": ["scripts/a.py"],
                                              "motivo": "solapa con QQ-9 en curso"}]):
            self.assertEqual(self._auto(), [])
        self.assertEqual(self._encolados(), [])

    def test_con_solape_no_encola(self):
        # Linea abierta con trabajo sin integrar: frena aunque la fila diga
        # pending (QQ-4 se solapa consigo mismo, QQ-3 con QQ-4).
        self._status(self._fila("QQ-3"), self._fila("QQ-4"))
        self._ticket("QQ-3", ["scripts/s.py"])
        self._ticket("QQ-4", ["scripts/s.py"])
        # PEDIDO-SIN-RECIBO: sin recibo solo cuenta si el dev sigue vivo según
        # el cupo. El pedido de este fixture es un dev vivo (doble del puerto),
        # para que el solape siga frenando; un dev muerto sin recibo se prueba
        # en test_pedido_sin_recibo.
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        parche = mock.patch.object(lanzar, "_puerto", return_value=doble)
        parche.start()
        self.addCleanup(parche.stop)
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", "l-4.json"), "w", encoding="utf-8") as f:
            json.dump({"linea": "l-4", "pm": "PM-a", "branch": "pm/l-4", "status": "open"}, f)
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": "ped-4", "pm": "PM-a", "ticket": "QQ-4",
                                "session": "ses-4", "status": "pending", "linea": "l-4"}) + "\n")
        self.assertEqual(self._auto(), [])
        self.assertEqual(self._encolados(), [])

        # Fila «in progress» sin línea abierta ya no frena: QQ-3 se encola.
        os.remove(os.path.join(self.root, ".lineas", "l-4.json"))
        self._status(self._fila("QQ-3"), self._fila("QQ-4", state="in progress"))
        self.assertEqual(len(self._auto()), 1)
        with open(self._encolados()[0], encoding="utf-8") as f:
            self.assertEqual(json.load(f)["ticket"], "QQ-3")

    def test_con_dependencia_abierta_no_encola(self):
        self._status(self._fila("QQ-A"), self._fila("QQ-B", dep="depende: QQ-A"))
        self._ticket("QQ-A", ["scripts/a.py"])
        self._ticket("QQ-B", ["scripts/b.py"])
        qids = self._auto()
        self.assertEqual(len(qids), 1)  # solo QQ-A es lanzable
        with open(os.path.join(self.root, ".lanzar", qids[0] + ".json"), encoding="utf-8") as f:
            self.assertEqual(json.load(f)["ticket"], "QQ-A")

    def test_con_no_lanzar_no_encola(self):
        self._status(self._fila("QQ-1", state="pending (NO lanzar hasta OK dueño)"))
        self._ticket("QQ-1", ["scripts/a.py"])
        self.assertEqual(self._auto(), [])
        self.assertEqual(self._encolados(), [])
        self.assertEqual(self._avisos("PM-a"), [])
        self.assertEqual(self._avisos("PO"), [])

    def test_con_pausa_no_encola(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        with open(os.path.join(self.root, ".pausa"), "w", encoding="utf-8") as f:
            f.write("PM-a QQ-9\n")
        self.assertEqual(self._auto(), [])
        self.assertEqual(self._encolados(), [])

    def test_con_auto_off_no_encola(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        open(os.path.join(self.root, lanzar.AUTO_OFF), "w").close()
        self.assertEqual(self._auto(), [])
        self.assertEqual(self._encolados(), [])

    def test_sin_cupo_no_encola(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        with mock.patch.object(lanzar, "MAX_GLOBAL", 0):
            self.assertEqual(self._auto(), [])
        self.assertEqual(self._encolados(), [])

    def test_no_duplica_ticket_con_pedido_en_vuelo(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        self.assertEqual(len(self._auto()), 1)
        self.assertEqual(self._auto(), [])  # en cola: no reintenta
        self.assertEqual(len(self._encolados()), 1)
        lanzar.try_launch_one(self.root, runner=self._runner_once("ses_auto"))
        self.assertEqual(self._auto(), [])  # en vuelo: tampoco
        self.assertEqual(len(self._encolados()), 0)

    def test_fila_log_con_auto_true_tras_lanzar(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        self.assertEqual(len(self._auto()), 1)
        self.assertEqual(lanzar.try_launch_one(self.root, runner=self._runner_once("ses_auto")),
                         "ses_auto")
        registros = inbox.launch_records(self.root)
        self.assertEqual(len(registros), 1)
        self.assertTrue(registros[0]["auto"])
        self.assertEqual((registros[0]["ticket"], registros[0]["session"]), ("QQ-1", "ses_auto"))

    def test_prompt_propio_en_prompts_gana_al_canonico(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        propio = os.path.join(self._gestion(), "epic-Q", "prompts", "QQ-1-dev.md")
        os.makedirs(os.path.dirname(propio), exist_ok=True)
        with open(propio, "w", encoding="utf-8") as f:
            f.write("TO: dev-QQ-1\nprompt propio del PM\n")
        self.assertEqual(len(self._auto()), 1)
        (ruta,) = self._encolados()
        with open(ruta, encoding="utf-8") as f:
            pedido = json.load(f)
        self.assertEqual(pedido["prompt"], propio)
        self.assertEqual(pedido["expected"], "epic-Q/reports/QQ-1.md")

    def test_harness_vigente_del_rol(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        registros = {pm: {"id": f"ses_{pm}", "harness": "codex"} for pm in ("PM-a",)}
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump(registros, f)
        self.assertEqual(len(self._auto()), 1)
        (ruta,) = self._encolados()
        with open(ruta, encoding="utf-8") as f:
            self.assertEqual(json.load(f)["harness"], "codex")

    def test_tick_encola_antes_de_despachar(self):
        self._status(self._fila("QQ-1"))
        self._ticket("QQ-1", ["scripts/a.py"])
        with mock.patch.object(lanzar, "lanzar_auto", wraps=lanzar.lanzar_auto) as auto, \
                mock.patch.object(lanzar, "try_launch_one", return_value=None) as despacho:
            lanzar.main([self.root, "--repo", self.project])
        auto.assert_called_once()
        despacho.assert_called_once()


if __name__ == "__main__":
    unittest.main()
