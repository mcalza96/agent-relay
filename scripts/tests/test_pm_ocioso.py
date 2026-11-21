"""PM-OCIOSO (dueño 2026-11-20, M-1381): detector en el barrido de un PM
gestionado idle con fila lanzable.

Candados unitarios con dobles de DB y buzón en disco (protocolo M-49: ningún
proceso real): la base es un sqlite temporal y `inbox.send` solo escribe
archivos, así que ningún test necesita @integracion.
"""
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "adapters" / "opencode"))
import inbox  # noqa: E402
import wake  # noqa: E402


class PmOciosoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "PM-ejecutable"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.ahora = 1795217600000  # ms fijos: el aviso no depende del reloj real

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def sesion(self, sid, hace_min, busy=False):
        base = self.ahora - int(hace_min * 60 * 1000)
        b, i = (self.ahora, base) if busy else (1, base)
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                        (sid, None, "PM-ejecutable", self.project, None, b, i, base))
        self.db.commit()
        wake.pm_sessions.save(self.root, {"PM-ejecutable": {"id": sid}})
        return base

    def fila(self, ticket, estado, lane="pm/ejecutable"):
        d = os.path.join(self.project, "epic-oci")
        os.makedirs(d, exist_ok=True)
        p = os.path.join(d, "STATUS.md")
        if not os.path.isfile(p):
            with open(p, "w") as f:
                f.write("# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                        "|---|---|---|---|---|---|---|\n")
        with open(p, "a") as f:
            f.write(f"| {ticket} | {lane} | — | {estado} | dev | rep | 2026-11-20 |\n")

    def avisos(self, box):
        return [m.text for m in inbox.messages(self.root, box) if m.unread]

    def correr(self, **kw):
        return wake.avisar_pm_ocioso(self.project, wake.DB, ahora_ms=self.ahora, **kw)

    def marca(self):
        try:
            with open(os.path.join(self.root, wake.PM_OCIOSO_MARCA), encoding="utf-8") as f:
                return [line.strip() for line in f if line.strip()]
        except FileNotFoundError:
            return []

    def test_idle_16_con_fila_lanzable_avisa_al_pm_y_al_po(self):
        self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "pending")
        lines = self.correr()
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("OCI-1", lines[0])
        pm = self.avisos("PM-ejecutable")
        self.assertEqual(len(pm), 1, pm)
        self.assertIn("[aviso]", pm[0])
        self.assertIn("OCI-1", pm[0])
        po = self.avisos("PO")
        self.assertEqual(len(po), 1, po)
        self.assertIn("[aviso]", po[0])
        self.assertIn("OCI-1", po[0])

    def test_idle_sin_filas_lanzables_no_avisa(self):
        self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "closed 2026-11-19 (merge abc)")
        self.assertEqual(self.correr(), [])
        self.assertEqual(self.avisos("PM-ejecutable"), [])
        self.assertEqual(self.avisos("PO"), [])

    def test_segunda_pasada_en_el_mismo_periodo_no_repite(self):
        self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "pending")
        self.assertEqual(len(self.correr()), 1)
        self.assertEqual(self.correr(), [])
        self.assertEqual(len(self.marca()), 1)
        self.assertEqual(len(self.avisos("PM-ejecutable")), 1)
        self.assertEqual(len(self.avisos("PO")), 1)

    def test_pm_busy_no_avisa_y_poda_la_marca(self):
        with open(os.path.join(self.root, wake.PM_OCIOSO_MARCA), "w") as f:
            f.write("PM-ejecutable 1795210000000\n")
        self.sesion("ses_pm", hace_min=16, busy=True)
        self.fila("OCI-1", "pending")
        self.assertEqual(self.correr(), [])
        self.assertEqual(self.avisos("PM-ejecutable"), [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.marca(), [])

    def test_con_dev_vivo_no_avisa(self):
        self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "pending")
        base = self.ahora - 5 * 60 * 1000
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                        ("ses_dev", "ses_pm", "dev OCI-1", self.project, None,
                         self.ahora, base, base))
        self.db.commit()
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "w") as f:
            f.write(json.dumps({"session": "ses_dev", "ticket": "OCI-1",
                                "pm": "PM-ejecutable"}) + "\n")
        self.assertEqual(self.correr(), [])
        self.assertEqual(self.avisos("PM-ejecutable"), [])
        self.assertEqual(self.avisos("PO"), [])

    def test_con_pedido_pendiente_no_avisa(self):
        self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "pending")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "OCI-1--PM-ejecutable--x.json"), "w") as f:
            json.dump({"ticket": "OCI-1", "pm": "PM-ejecutable", "status": "pending"}, f)
        self.assertEqual(self.correr(), [])
        os.remove(os.path.join(self.root, ".lanzar", "OCI-1--PM-ejecutable--x.json"))
        with open(os.path.join(self.root, ".lanzar", "OCI-1--PM-ejecutable--y.json.claim"), "w") as f:
            json.dump({"ticket": "OCI-1", "pm": "PM-ejecutable", "status": "pending"}, f)
        self.assertEqual(self.correr(), [])
        self.assertEqual(self.avisos("PM-ejecutable"), [])
        self.assertEqual(self.avisos("PO"), [])

    def test_en_seco_anuncia_sin_escribir_ni_avis(self):
        self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "pending")
        lines = self.correr(en_seco=True)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("OCI-1", lines[0])
        self.assertEqual(self.avisos("PM-ejecutable"), [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(self.marca(), [])

    def test_nuevo_periodo_tras_busy_rearma_el_aviso(self):
        base = self.sesion("ses_pm", hace_min=16)
        self.fila("OCI-1", "pending")
        self.assertEqual(len(self.correr()), 1)
        # El PM vuelve a busy: la marca se poda.
        self.db.execute("update session_v2 set time_busy = ?, time_idle = ?"
                        " where id = 'ses_pm'", (self.ahora, base))
        self.db.commit()
        self.assertEqual(self.correr(), [])
        self.assertEqual(self.marca(), [])
        # Nuevo período idle (otro inicio): rearma el aviso.
        base2 = base - 60 * 1000
        self.db.execute("update session_v2 set time_busy = 1, time_idle = ?, time_created = ?"
                        " where id = 'ses_pm'", (base2, base2))
        self.db.commit()
        lines = wake.avisar_pm_ocioso(self.project, wake.DB,
                                      ahora_ms=base2 + 16 * 60 * 1000 + 1000)
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(len(self.avisos("PM-ejecutable")), 2)
        self.assertEqual(len(self.avisos("PO")), 2)


if __name__ == "__main__":
    unittest.main()
