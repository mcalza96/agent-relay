import concurrent.futures
import datetime
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "adapters/opencode"))
import inbox
import wake


import wake_nucleo


def _bloqueos(root, buzon):
    return [m for m in inbox.messages(root, buzon) if m.text.startswith("[bloqueo]")]


class BloqueosTest(unittest.TestCase):
    def test_unico_por_pm_y_mensaje_concurrente_y_envio_fallido_reintentable(self):
        with tempfile.TemporaryDirectory() as root:
            inbox.send(root, "PM-a", "PO", '[aviso] tarea')
            msgs = inbox.messages(root, "PM-a")
            with patch.object(inbox, "send", side_effect=OSError("fallo")):
                wake_nucleo._notify_po_bloqueo(root, "PM-a", msgs, "sin sesión")
            # RUTEO-POR-CLASE: el bloqueo técnico va al PM de la línea, no al PO.
            self.assertEqual(_bloqueos(root, "PM-a"), [])
            with concurrent.futures.ThreadPoolExecutor(8) as pool:
                list(pool.map(lambda _: wake_nucleo._notify_po_bloqueo(root, "PM-a", msgs, "sin sesión"), range(12)))
            self.assertEqual(len(_bloqueos(root, "PM-a")), 1)
            self.assertIn("[bloqueo] PM-a M-1", _bloqueos(root, "PM-a")[0].text)
            inbox.send(root, "PM-b", "PO", '[aviso] otra tarea')
            wake_nucleo._notify_po_bloqueo(root, "PM-b", inbox.messages(root, "PM-b"), "sin sesión")
            self.assertEqual(len(_bloqueos(root, "PM-a")) + len(_bloqueos(root, "PM-b")), 2)
            self.assertEqual(len(Path(root, wake_nucleo.BLOQUEO_LOG).read_text().splitlines()), 2)
            wake_nucleo._notify_po_bloqueo(root, "PO", inbox.messages(root, "PO"), "sin sesión")
            self.assertEqual(len(_bloqueos(root, "PM-a")) + len(_bloqueos(root, "PM-b")), 2)
            # Buzones sin sesión opencode por diseño no escalan: era ruido para el PO.
            for buzon in ("claude-code", "pr-watch", "dev-T-1"):
                inbox.send(root, buzon, "PM-a", '[aviso] x')
                wake_nucleo._notify_po_bloqueo(root, buzon, inbox.messages(root, buzon), "skipped sin sesión")
            self.assertEqual(len(_bloqueos(root, "PM-a")) + len(_bloqueos(root, "PM-b")), 2)

    def test_umbral_no_alerta_reciente_si_alerta_antiguo(self):
        with tempfile.TemporaryDirectory() as root:
            inbox.send(root, "PM-a", "PO", '[aviso] reciente')
            msgs = inbox.messages(root, "PM-a")
            wake_nucleo._stale_bloqueos(root, "PM-a", msgs)
            self.assertEqual(_bloqueos(root, "PM-a"), [])
            old = (datetime.datetime.now().astimezone() - datetime.timedelta(minutes=20)).strftime(inbox.FMT)
            p = Path(inbox.path_of(root, "PM-a"))
            p.write_text(p.read_text().replace(msgs[0].sent, old))
            wake_nucleo._stale_bloqueos(root, "PM-a", inbox.messages(root, "PM-a"))
            self.assertEqual(len(_bloqueos(root, "PM-a")), 1)
            self.assertIn("sin leer >10min", _bloqueos(root, "PM-a")[0].text)
