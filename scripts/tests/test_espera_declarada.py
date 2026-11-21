"""Candados ESPERA-DECLARADA: el PM declara qué espera y su disparador (CUELLOS 2026-11-20).

1. Declarar exige disparador concreto: vacío o «próximo wake» solo se rechaza
   (sigue siendo ATASCO); válido se guarda y `espera_cubre` lo cubre.
2. Mientras sigue pendiente, `diagnostico` no marca ATASCO lo cubierto
   (veredicto «espera declarada», sin flag) y no lo escala a claude.
3. `send` con remitente wake que escala un cubierto se rechaza (wake no escala
   bloqueo); sin espera o sin cubrir, envía normal.
4. `cumplir_espera` avisa al PM con los IDs esperados y limpia: después de
   cumplir, lo mismo vuelve a ser ATASCO.
"""

import contextlib
import datetime
import io
import json
import os
import sqlite3
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import inbox  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)
T0 = "2026-11-19 10:00 -0300"


def tc_ago(minutes):
    return int(HOY.timestamp() * 1000 - minutes * 60000)


def make_db(path, sessions):
    db = sqlite3.connect(path)
    db.executescript(
        "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
        " time_busy int, time_idle int);"
        "create table session_message (session_id text, type text, time_created int, data text);")
    for sid, tc, busy, idle in sessions:
        db.execute("insert into session_v2 values (?,?,?,null,?,?)",
                   (sid, None, "/tmp", busy, idle))
    for sid, tc, _, _ in sessions:
        if tc is not None:
            db.execute("insert into session_message values (?,'assistant',?,?)",
                       (sid, tc, '{"a":1}'))
    db.commit()
    db.close()


def run(argv):
    out, err, old = io.StringIO(), io.StringIO(), sys.stdin
    sys.stdin = io.StringIO("")
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = inbox.main(argv)
    finally:
        sys.stdin = old
    return code, out.getvalue()


class EsperaDeclaradaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.db = os.path.join(self.tmp.name, "opencode.db")
        # corte previo a T0, como un sistema instalado antes de los mensajes.
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": "2026-11-19 00:00 -0300"}, f)

    def tearDown(self):
        self.tmp.cleanup()

    def registro(self, **pms):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({pm: {"id": sid, "harness": "opencode"} for pm, sid in pms.items()}, f)

    def wakes(self, *lineas):
        with open(os.path.join(self.root, ".wakes.log"), "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def atasco_fixture(self):
        """M-1 sin leer, sesión inactiva 30 min, 3 wakes: ATASCO sin espera."""
        inbox.send(self.root, "PM-a", "PO", "uno", T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(30), 0, 1)])
        self.wakes(*["2026-11-19 11:58 -0300 PM-a woke ses-A for M-1"] * 3)

    # 1. declarar exige disparador concreto
    def test_declarar_exige_disparador_y_proximo_wake_solo_no_vale(self):
        for malo in ("", "   ", "próximo wake", "proximo wake", "al próximo wake",
                     "EL PRÓXIMO WAKE"):
            with self.assertRaises(ValueError, msg=malo):
                inbox.declarar_espera(self.root, "PM-a", ["M-1"], malo)
        reg = inbox.declarar_espera(self.root, "PM-a", ["M-1"], "gate de CORTE-DW")
        self.assertEqual(reg["ids"], ["M-1"])
        self.assertIn("CORTE-DW", reg["disparador"])
        self.assertTrue(inbox.espera_cubre(self.root, "PM-a", "M-1"))
        self.assertFalse(inbox.espera_cubre(self.root, "PM-a", "M-2"))
        self.assertFalse(inbox.espera_cubre(self.root, "PM-b", "M-1"))
        # redeclarar reemplaza
        inbox.declarar_espera(self.root, "PM-a", ["M-2"], "otro gate")
        self.assertFalse(inbox.espera_cubre(self.root, "PM-a", "M-1"))
        self.assertTrue(inbox.espera_cubre(self.root, "PM-a", "M-2"))

    def test_declarar_exige_ids_y_buzon(self):
        with self.assertRaises(ValueError):
            inbox.declarar_espera(self.root, "PM-a", [], "gate X")
        with self.assertRaises(ValueError):
            inbox.declarar_espera(self.root, "PM-a", ["M-x"], "gate X")
        with self.assertRaises(ValueError):
            inbox.declarar_espera(self.root, "buzon malo", ["M-1"], "gate X")

    # 2. check no marca ATASCO lo cubierto
    def test_atasco_sin_espera_y_espera_declarada_sin_atasco(self):
        self.atasco_fixture()
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("ATASCO" in f for f in flags), flags)
        inbox.declarar_espera(self.root, "PM-a", ["M-1"], "gate de CORTE-DW")
        lineas2, flags2 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([f for f in flags2 if "ATASCO" in f], [])
        linea = next(line for line in lineas2 if line.startswith("PM-a:"))
        self.assertIn("espera declarada: M-1 (disparador: gate de CORTE-DW)", linea)
        # el sin-leer sigue visible como evidencia
        self.assertIn("M-1 (3 wakes)", linea)

    def test_mixta_solo_descubierto_es_atasco(self):
        self.atasco_fixture()
        inbox.send(self.root, "PM-a", "PO", "dos", T0)
        self.wakes(*["2026-11-19 11:58 -0300 PM-a woke ses-A for M-1 M-2"] * 3)
        inbox.declarar_espera(self.root, "PM-a", ["M-1"], "gate de CORTE-DW")
        _, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        atascos = [f for f in flags if "ATASCO" in f]
        self.assertEqual(len(atascos), 1)
        self.assertIn("M-2", atascos[0])
        self.assertNotIn("M-1", atascos[0])

    # 2b. pendiente cubierto no escala a claude
    def test_pendiente_descubierto_escala(self):
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("bloqueo pendiente: PO M-1 " in l for l in lineas))
        self.assertTrue(any("bloqueo M-1 pendiente" in f for f in flags))
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(len(escalados), 1)

    def test_pendiente_cubierto_no_escala(self):
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        inbox.declarar_espera(self.root, "PO", ["M-1"], "respuesta del dueño")
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente: PO M-1 " in l], [])
        self.assertEqual([f for f in flags if "M-1 pendiente" in f], [])
        self.assertTrue(any("espera declarada: PO M-1" in l and "respuesta del dueño" in l
                            for l in lineas))
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(escalados, [])

    # 3. wake no escala bloqueo cubierto
    def test_wake_no_escala_bloqueo_cubierto(self):
        inbox.declarar_espera(self.root, "PM-a", ["M-1"], "gate de CORTE-DW")
        with self.assertRaises(ValueError) as ctx:
            inbox.send(self.root, "PO", "wake",
                       "[bloqueo] PM-a M-1 sin leer >10min (2026-11-19 10:00 -0300). "
                       "Revisa su sesión o reasigna el mensaje.", T0)
        self.assertIn("espera declarada pendiente", str(ctx.exception))
        self.assertIn("CORTE-DW", str(ctx.exception))
        # sin espera (u otro id) la escalada pasa igual que antes
        inbox.send(self.root, "PO", "wake",
                   "[bloqueo] PM-a M-2 sin leer >10min (2026-11-19 10:00 -0300). "
                   "Revisa su sesión o reasigna el mensaje.", T0)
        self.assertTrue(any("M-2" in m.text for m in inbox.messages(self.root, "PO")))
        # otro remitente con el mismo texto no se toca
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] PM-a M-1 sin leer", T0)
        self.assertTrue(any(m.sender == "PM-a" for m in inbox.messages(self.root, "PO")))

    # 4. cumplir avisa con los IDs y limpia
    def test_cumplir_avisa_con_ids_y_limpia(self):
        inbox.send(self.root, "PM-a", "PO", "uno", T0)
        inbox.declarar_espera(self.root, "PM-a", ["M-1"], "gate de CORTE-DW")
        mid = inbox.cumplir_espera(self.root, "PM-a", T0)
        avisos = [m for m in inbox.messages(self.root, "PM-a") if m.id == mid]
        self.assertEqual(len(avisos), 1)
        self.assertIn("[aviso]", avisos[0].text)
        self.assertIn("M-1", avisos[0].text)
        self.assertIn("CORTE-DW", avisos[0].text)
        self.assertIsNone(inbox.espera_de(self.root, "PM-a"))
        self.assertFalse(inbox.espera_cubre(self.root, "PM-a", "M-1"))
        with self.assertRaises(ValueError):
            inbox.cumplir_espera(self.root, "PM-a", T0)

    def test_cumplir_reabre_atasco(self):
        self.atasco_fixture()
        inbox.declarar_espera(self.root, "PM-a", ["M-1"], "gate de CORTE-DW")
        _, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([f for f in flags if "ATASCO" in f], [])
        inbox.cumplir_espera(self.root, "PM-a", T0)
        _, flags2 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("ATASCO" in f for f in flags2), flags2)

    # CLI
    def test_cli_esperar_y_cumplida(self):
        code, out = run(["esperar", self.root, "--pm", "PM-a", "--id", "M-1",
                         "--disparador", "gate de CORTE-DW"])
        self.assertEqual(code, 0)
        self.assertIn("espera declarada: PM-a M-1", out)
        code, _ = run(["esperar", self.root, "--pm", "PM-a", "--id", "M-1",
                       "--disparador", "próximo wake"])
        self.assertEqual(code, 2)
        self.assertTrue(inbox.espera_cubre(self.root, "PM-a", "M-1"))
        code, out = run(["espera-cumplida", self.root, "--pm", "PM-a"])
        self.assertEqual(code, 0)
        self.assertFalse(inbox.espera_cubre(self.root, "PM-a", "M-1"))
        code, _ = run(["espera-cumplida", self.root, "--pm", "PM-a"])
        self.assertEqual(code, 2)


if __name__ == "__main__":
    unittest.main()
