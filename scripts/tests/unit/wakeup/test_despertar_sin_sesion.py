"""Candados DESPERTAR-SIN-SESION: el despertar sin sesion no arranca Python.

- `despertar.debe_despertar` decide con sesion en `.pm-sessions.json` +
  no-leidos en el `.md` (el watcher JS se borro con DESPERTAR-POR-EVENTO).
- La fila `despertar` del jsonl trae el `buzon` para atribuir por buzon.
"""
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import launcher.background_cost as costo_fondo  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402

class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def _registra(self, buzon, sid="ses-1", harness="opencode"):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(self.root, records)

    def _escribe_md(self, buzon, texto="hola"):
        path = os.path.join(self.root, f"{buzon}.md")
        with open(path, "a", encoding="utf-8") as f:
            f.write(texto + "\n")


class DebeDespertarTest(Base):
    def test_sin_sesion_no_despierta(self):
        self._escribe_md("PM-nadie")
        inbox.send(self.root, "PM-nadie", "PO", "[aviso] hola")
        self.assertFalse(despertar.debe_despertar(self.root, "PM-nadie"))

    def test_con_sesion_y_no_leido_si_despierta(self):
        self._registra("PM-a")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        self.assertTrue(despertar.debe_despertar(self.root, "PM-a"))

    def test_con_sesion_sin_no_leidos_no_despierta(self):
        self._registra("PM-a")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        for m in inbox.messages(self.root, "PM-a"):
            pass
        inbox.ack(self.root, "PM-a", [m.id for m in inbox.messages(self.root, "PM-a")])
        self.assertFalse(despertar.debe_despertar(self.root, "PM-a"))

    def test_sesion_plana_legada_vale(self):
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {"PM-p": "ses-plana"})
        inbox.send(self.root, "PM-p", "PO", "[encargo] M-1 haz X")
        self.assertTrue(despertar.debe_despertar(self.root, "PM-p"))

    def test_entrada_sin_id_no_despierta(self):
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {"PM-v": {"harness": "opencode"}})
        inbox.send(self.root, "PM-v", "PO", "[encargo] M-1 haz X")
        self.assertFalse(despertar.debe_despertar(self.root, "PM-v"))


class FilaBuzonTest(Base):
    def _filas(self):
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]

    def test_despertar_sin_sesion_deja_buzon(self):
        rc, _ = despertar.despertar(self.root, "PM-nadie", crear=None)
        self.assertEqual(rc, 0)
        filas = self._filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["tarea"], "despertar")
        self.assertEqual(filas[0]["buzon"], "PM-nadie")

    def test_despertar_sin_no_leidos_deja_buzon(self):
        self._registra("PM-a")
        import unittest.mock as mock
        h = mock.Mock()
        rc, linea = despertar.despertar(self.root, "PM-a",
                                        crear=lambda *_: h)
        self.assertEqual(rc, 0)
        self.assertEqual(linea, "nothing new unread")
        filas = self._filas()
        self.assertEqual(filas[0]["buzon"], "PM-a")

    def test_otras_tareas_sin_buzon(self):
        t0 = costo_fondo.ahora_ms()
        costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo")
        filas = self._filas()
        self.assertNotIn("buzon", filas[0])




if __name__ == "__main__":
    unittest.main()
