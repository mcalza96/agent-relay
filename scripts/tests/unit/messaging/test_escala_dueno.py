"""Candados ESCALA-DUENO: escalación al dueño y atasco-bloqueo (rework claude M-605).

1. `send` con `[decisión-dueño]` entrega SIEMPRE en el buzón de claude y
   `check` (diagnóstico) lista con antigüedad los mensajes que exigen
   respuesta (`[decisión-dueño]` o `[bloqueo]`, leídos o no) hasta responderse
   con cita inequívoca (buzón+ID) o cita del ID en su propio buzón; un número
   pelado en otro buzón no responde (IDs repetidos entre buzones). Pasados
   60 min (`dp_po_tecnica_min`, el umbral que avisa al técnico) sin respuesta,
   el pendiente llega al buzón de claude como [aviso], sin duplicar.
2. PM con `[bloqueo]` ENVIADO por él y sin responder en CUALQUIER buzón
   (el suyo vive en el del PO) está «bloqueado por», no ATASCO; uno recibido
   no exime. El ack (leído) no levanta el pendiente: solo la cita responde.
3. M-598: pasado N reenvíos (wakes) de un mismo sin-leer sin ack, `wake`
   entrega resumen («tienes K pendientes: M-.., haz ack») en vez del cuerpo
   y `check` marca ATASCO aunque la sesión esté activa (N = dp_tope_reenvios
   en umbrales.POR_DEFECTO).
4. R4 (rework claude M-629): responde también el número pelado citado en el
   buzón del remitente (el PO responde M-597 en el buzón del PM); solo
   cuentan los mensajes desde el corte de arranque (2026-11-19): la primera
   corrida sobre historia previa no inunda.
5. R5 (rework claude M-679): el corte es el momento de la primera corrida,
   guardado como estado (primera escala 0 de lo previo); solo exigen
   [bloqueo]/[decisión-dueño] escritos por un PM o el PO y el sistema
   (wake/check/barrido/lanzador) ni exige ni responde; UN resumen por
   corrida hacia claude, con la lista.
"""

import datetime
import json
import os
import sqlite3
import sys
import tempfile
import unittest

import messaging.mailbox as inbox  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)
T0 = "2026-11-19 10:00 -0300"
T61 = (HOY - datetime.timedelta(minutes=61)).strftime(inbox.FMT)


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


class EscalaDuenoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.db = os.path.join(self.tmp.name, "opencode.db")
        # R5: el corte vive en estado; los tests históricos simulan un
        # sistema instalado antes de T0 (corte 00:00, como la fecha fija R4):
        # lo posterior cuenta igual que antes. El test de primera corrida
        # borra el estado para simular el nunca-corrido.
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

    def test_tope_reenvios_resumen_y_atasco(self):
        tope = inbox.umbrales.POR_DEFECTO["dp_tope_reenvios"]
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 0, 1)])  # activa sin ack
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(tope + 1)))
        # pasado el tope: resumen en vez del cuerpo (el ATASCO por buzón se
        # retiró con `_diagnostico_buzon`; la escalación vive en `escala` y el
        # resumen de reenvíos en `resumen_wake`, cubierto por kept
        # `test_despertar_con_mensajes`).
        self.assertEqual(inbox.resumen_wake(self.root, "PM-a"),
                         "tienes 1 pendientes: M-1, haz ack")
        # bajo el tope: sin resumen con sesión activa
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(2)))
        self.assertIsNone(inbox.resumen_wake(self.root, "PM-a"))


    def test_bloqueo_respondido_con_buzon_id_desaparece(self):
        # (2) con respuesta que cita buzón+ID el pendiente desaparece y el PM
        # deja de estar bloqueado.
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base ¿?", T0)
        inbox.send(self.root, "PO", "PO", '[aviso] respondo PO M-1: dale', T0)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente:" in l], [])
        self.assertEqual([f for f in flags if "bloque" in f.lower()], [])

    def test_bloqueo_respondido_en_buzon_del_remitente_con_numero_pelado(self):
        # R4 fix 1: el PO responde M-1 en el buzón del PM (remitente del
        # bloqueo) con el número pelado: ya no está pendiente ni bloquea.
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base ¿?", T0)
        inbox.send(self.root, "PM-a", "PO", '[aviso] respondo M-1: dale',
                   "2026-11-19 10:05 -0300")
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente:" in l], [])
        self.assertEqual([f for f in flags if "bloque" in f.lower()], [])

    def test_bloqueo_respondido_mismo_minuto_otro_buzon_no_escala(self):
        # CHECK-MISMO-MINUTO: entre buzones t2 >= t1 cuenta como respuesta;
        # un bloqueo respondido en el mismo minuto desde otro buzón no queda
        # pendiente ni escala (a HOY el bloqueo lleva 2 h, sobre el umbral).
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base ¿?", T0)
        inbox.send(self.root, "PM-a", "PO", '[aviso] respondo M-1: dale', T0)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente:" in l], [])
        self.assertEqual([f for f in flags if "bloque" in f.lower()], [])
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(escalados, [])

    def test_send_claude_no_eco_a_claude_y_pm_si_escala(self):
        # SEND-SIN-ECO: send de claude con [decisión-dueño] no deja filas
        # nuevas en claude.md (restauración byte-igual); send de PM con
        # [decisión-dueño] sigue llegando a claude (no regresión ESCALA-DUENO).
        caja = os.path.join(self.root, "claude.md")
        antes = open(caja, "rb").read() if os.path.exists(caja) else b""
        inbox.send(self.root, "PO", "claude", "[decisión-dueño] aprobado", T0)
        despues = open(caja, "rb").read() if os.path.exists(caja) else b""
        self.assertEqual(despues, antes)
        self.assertTrue(any("[decisión-dueño]" in m.text
                            for m in inbox.messages(self.root, "PO")))
        inbox.send(self.root, "PO", "PM-a", "[decisión-dueño] subir el cupo", T0)
        claude = inbox.messages(self.root, "claude")
        self.assertEqual(len(claude), 1)
        self.assertIn("[decisión-dueño]", claude[0].text)

    def test_primera_corrida_sobre_historia_previa_al_corte(self):
        # R4 fix 2: historia previa al corte de arranque (2026-11-19): nada
        # cuenta como pendiente y la primera corrida no escala nada a claude.
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base ¿?",
                   "2026-11-18 10:00 -0300")
        inbox.send(self.root, "PM-a", "dev-X", "[decisión-dueño] subir el cupo",
                   "2026-11-18 11:00 -0300")
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "pendiente:" in l], [])
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(escalados, [])


    def test_primera_corrida_no_escala_previos_y_segunda_maximo_un_resumen(self):
        # R5 fix 1 (candado del ticket): buzón con N pendientes previos a la
        # primera corrida: 0 escalados en la primera (el corte se fija a su
        # momento, todo lo previo queda bajo el corte) y como máximo 1
        # resumen en total después.
        os.remove(os.path.join(self.root, inbox.ESTADO_CHECK))  # nunca corrido
        for _ in range(3):
            inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base ¿?", T0)
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "pendiente:" in l], [])
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(escalados, [])
        # el corte quedó guardado al momento de la primera corrida
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), encoding="utf-8") as f:
            self.assertEqual(json.load(f)["corte_arranque"], HOY.strftime(inbox.FMT))
        # segunda corrida: nada nuevo hacia claude (máximo 1 resumen en total)
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        escalados2 = [m for m in inbox.messages(self.root, "claude")
                      if m.sender == "check" and "escalar a claude" in m.text]
        self.assertLessEqual(len(escalados2), 1)


if __name__ == "__main__":
    unittest.main()
