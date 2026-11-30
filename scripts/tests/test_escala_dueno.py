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

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import inbox  # noqa: E402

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

    def test_decision_escalada_visible_en_claude_y_check_hasta_responderse(self):
        mid = inbox.send(self.root, "PO", "PM-a", "[decisión-dueño] subir el cupo", T0)
        self.assertEqual(mid, "M-1")
        # visible en el buzón pedido y SIEMPRE en el de claude, venga de quien venga
        self.assertTrue(any("[decisión-dueño]" in m.text
                            for m in inbox.messages(self.root, "PO")))
        claude = inbox.messages(self.root, "claude")
        self.assertEqual(len(claude), 1)
        self.assertIn("[decisión-dueño]", claude[0].text)
        # sin etiqueta no se duplica a claude
        inbox.send(self.root, "PM-a", "dev-X", "[aviso] todo bien", T0)
        self.assertEqual(len(inbox.messages(self.root, "claude")), 1)
        # check la lista con antigüedad: exige el PM, no el PO (enmienda #797)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        dec = [l for l in lineas if l.startswith("decisión pendiente:")]
        self.assertTrue(any("PO M-1" in l and "hace 2 h" in l for l in dec))
        self.assertTrue(any("claude M-1" in l and "hace 2 h" in l for l in dec))
        self.assertTrue(any("decisión M-1 pendiente" in f for f in flags))
        # cita pelada en OTRO buzón no responde (IDs repetidos entre buzones)
        inbox.send(self.root, "PM-b", "dev-X", '[aviso] respondo M-1: aprobado', T0)
        lineas_b, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("decisión pendiente: PO M-1 " in l for l in lineas_b))
        # referencia inequívoca (buzón+ID) sí responde esa copia
        inbox.send(self.root, "PM-b", "dev-X", '[aviso] respondo PO M-1: aprobado', T0)
        lineas2, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas2 if "decisión pendiente: PO" in l], [])
        # la copia de claude sigue pendiente hasta citarse en su propio buzón
        self.assertTrue(any("decisión pendiente: claude M-1 " in l for l in lineas2))
        inbox.send(self.root, "claude", "PM-a", '[aviso] respondo M-1: aprobado', T0)
        lineas3, flags3 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas3 if "decisión pendiente:" in l], [])
        self.assertEqual([f for f in flags3 if "decisión" in f], [])

    def test_bloqueo_recibido_no_exime_y_propio_si(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        # [bloqueo] RECIBIDO sin leer (otro remitente) no exime: sigue ATASCO
        inbox.send(self.root, "PM-a", "dev-X", "[bloqueo] espero la base", T0)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        linea = next(l for l in lineas if l.startswith("PM-a:"))
        self.assertIn("ATASCO", linea)
        self.assertTrue(any("ATASCO" in f for f in flags))
        # [bloqueo] que el PM ENVIÓ (remitente propio) y espera respuesta sí exime
        inbox.send(self.root, "PM-a", "PM-a", "[bloqueo] espero la base de PM-b", T0)
        lineas2, flags2 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        linea2 = next(l for l in lineas2 if l.startswith("PM-a:"))
        self.assertIn("bloqueado por PM-a M-3", linea2)
        self.assertEqual([f for f in flags2 if "ATASCO" in f], [])
        # leído (ack) no levanta el pendiente: sigue bloqueado, no ATASCO
        inbox.ack(self.root, "PM-a", ["M-3"])
        lineas3, flags3 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        linea3 = next(l for l in lineas3 if l.startswith("PM-a:"))
        self.assertIn("bloqueado por PM-a M-3", linea3)
        self.assertTrue(any("bloqueo pendiente: PM-a M-3 " in l for l in lineas3))
        self.assertEqual([f for f in flags3 if "ATASCO" in f], [])
        # con el bloqueo respondido con cita (buzón+ID) vuelve a ser ATASCO
        inbox.send(self.root, "PM-a", "PO", '[aviso] respondo PM-a M-3: dale', T0)
        lineas4, flags4 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("ATASCO" in l for l in lineas4 if l.startswith("PM-a:")))
        self.assertTrue(any("ATASCO" in f for f in flags4))

    def test_decision_cita_otro_buzon_no_responde(self):
        inbox.send(self.root, "PO", "PM-a", "[decisión-dueño] subir el cupo", T0)
        # mismo número citado en otro buzón: la decisión del PM sigue pendiente
        inbox.send(self.root, "PM-b", "dev-X", '[aviso] tomo M-1 para el informe', T0)
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("decisión pendiente: PO M-1 " in l for l in lineas))
        self.assertTrue(any("decisión pendiente: claude M-1 " in l for l in lineas))
        # referencia inequívoca responde solo esa copia
        inbox.send(self.root, "PM-b", "dev-X", '[aviso] respondo PO M-1: aprobado', T0)
        lineas2, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas2 if "decisión pendiente: PO" in l], [])
        self.assertTrue(any("decisión pendiente: claude M-1 " in l for l in lineas2))

    def test_tope_reenvios_resumen_y_atasco(self):
        tope = inbox.umbrales.POR_DEFECTO["dp_tope_reenvios"]
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 0, 1)])  # activa sin ack
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(tope + 1)))
        # pasado el tope: resumen en vez del cuerpo + ATASCO aunque activa
        self.assertEqual(inbox.resumen_wake(self.root, "PM-a"),
                         "tienes 1 pendientes: M-1, haz ack")
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        linea = next(l for l in lineas if l.startswith("PM-a:"))
        self.assertIn("ATASCO", linea)
        self.assertIn("reenv", linea)
        self.assertTrue(any("ATASCO" in f and "reenv" in f for f in flags))
        # bajo el tope: sin resumen y sin ATASCO con sesión activa
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(2)))
        self.assertIsNone(inbox.resumen_wake(self.root, "PM-a"))
        _, flags2 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([f for f in flags2 if "ATASCO" in f], [])


    def test_bloqueo_en_buzon_ajeno_bloquea_sin_atasco(self):
        # El [bloqueo] de un PM vive en el buzón del PO: PM-a lo envía a PO
        # y queda «bloqueado por PO M-1», no ATASCO, aunque haya inactividad
        # + reenvíos que sin bloqueo serían ATASCO.
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        linea = next(l for l in lineas if l.startswith("PM-a:"))
        self.assertIn("bloqueado por PO M-1", linea)
        self.assertEqual([f for f in flags if "ATASCO" in f], [])
        self.assertTrue(any("bloqueo pendiente: PO M-1 " in l for l in lineas))

    def test_bloqueo_leido_sigue_y_escala_a_claude_pasado_umbral(self):
        # (1) [bloqueo] confirmado (leído) sin respuesta sigue en check y,
        # pasado el umbral que avisa a claude, llega al buzón de claude.
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        inbox.ack(self.root, "PO", ["M-1"])  # confirmado: leído, sin responder
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("bloqueo pendiente: PO M-1 " in l for l in lineas))
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text
                     and "PO M-1" in m.text]
        self.assertEqual(len(escalados), 1)
        self.assertIn("[bloqueo]", escalados[0].text)
        # segundo check: sin duplicar el aviso
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        escalados2 = [m for m in inbox.messages(self.root, "claude")
                      if m.sender == "check" and "escalar a claude" in m.text
                      and "PO M-1" in m.text]
        self.assertEqual(len(escalados2), 1)

    def test_bloqueo_respondido_con_buzon_id_desaparece(self):
        # (2) con respuesta que cita buzón+ID el pendiente desaparece y el PM
        # deja de estar bloqueado.
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        inbox.send(self.root, "PO", "PO", '[aviso] respondo PO M-1: dale', T0)
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente: PO M-1 " in l], [])
        linea = next(l for l in lineas if l.startswith("PM-a:"))
        self.assertIn("ATASCO", linea)
        self.assertTrue(any("ATASCO" in f for f in flags))

    def test_escalacion_umbral_60_desde_umbrales(self):
        # El umbral que avisa al técnico sale de umbrales (dp_po_tecnica_min).
        self.assertEqual(inbox.umbrales.POR_DEFECTO["dp_po_tecnica_min"], 60)
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base",
                   "2026-11-19 11:00 -0300")  # justo 60 min antes de HOY
        inbox.send(self.root, "PO", "PM-b", "[bloqueo] otro",
                   "2026-11-19 11:01 -0300")  # 59 min: aún no escala
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        escalados = [m.text for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertTrue(any("PO M-1" in t for t in escalados))
        self.assertFalse(any("PO M-2" in t for t in escalados))

    def test_bloqueo_respondido_en_buzon_del_remitente_con_numero_pelado(self):
        # R4 fix 1: el PO responde M-1 en el buzón del PM (remitente del
        # bloqueo) con el número pelado: ya no está pendiente ni bloquea.
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        inbox.send(self.root, "PM-a", "PO", '[aviso] respondo M-1: dale',
                   "2026-11-19 10:05 -0300")
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente:" in l], [])
        linea = next(l for l in lineas if l.startswith("PM-a:"))
        self.assertNotIn("bloqueado por", linea)
        self.assertEqual([f for f in flags if "bloque" in f.lower()], [])

    def test_bloqueo_respondido_mismo_minuto_otro_buzon_no_escala(self):
        # CHECK-MISMO-MINUTO: entre buzones t2 >= t1 cuenta como respuesta;
        # un bloqueo respondido en el mismo minuto desde otro buzón no queda
        # pendiente ni escala (a HOY el bloqueo lleva 2 h, sobre el umbral).
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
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
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base",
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
            inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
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

    def test_solo_pm_po_exigen_y_sistema_no_responde(self):
        # R5 fix 2: lo generado por wake/check (y el resto del sistema) nunca
        # escala: no exige aunque traiga [bloqueo], y no responde aunque cite
        # el par buzón+ID del pendiente real.
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        inbox.send(self.root, "PO", "wake",
                   "[bloqueo] PO M-1 sin leer >10min (2026-11-19 10:00 -0300). "
                   "Revisa su sesión o reasigna el mensaje.", T0, clase="tecnico")
        inbox.send(self.root, "PO", "check", "[bloqueo] QQ-1 quieto hace 40 min", T0,
                   clase="decision")
        inbox.send(self.root, "PO", "barrido", "[bloqueo] pausa sin dueño", T0,
                   clase="decision")
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        # solo el escrito por el PM exige (y el aviso de wake no lo respondió)
        self.assertTrue(any("bloqueo pendiente: PO M-1 " in l for l in lineas))
        for mid in ("M-2", "M-3", "M-4"):
            self.assertEqual([l for l in lineas if f"bloqueo pendiente: PO {mid} " in l], [])
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(len(escalados), 1)
        self.assertIn("PO M-1", escalados[0].text)
        for mid in ("M-2", "M-3", "M-4"):
            self.assertNotIn(f"PO {mid}", escalados[0].text)

    def test_resumen_unico_con_lista_y_sin_duplicar(self):
        # R5 fix 3 + OBLIGACION-ABIERTA: los pendientes ajenos al asistente
        # escalan en UN resumen; el que vive en su buzón va por [al-dueño].
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base", T0)
        inbox.send(self.root, "PM-b", "PM-a", "[bloqueo] espero la base", T0)
        inbox.send(self.root, "PO", "PM-a", "[decisión-dueño] subir el cupo", T0)
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        duenos = [m for m in inbox.messages(self.root, "claude")
                  if m.sender == "check" and "[al-dueño] obligación vencida" in m.text]
        self.assertEqual(len(escalados), 1)
        for par in ("PO M-1", "PM-b M-1", "PO M-2"):
            self.assertIn(par, escalados[0].text)
        self.assertEqual(len(duenos), 1)
        self.assertIn("claude M-1", duenos[0].text)
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        escalados2 = [m for m in inbox.messages(self.root, "claude")
                      if m.sender == "check" and "escalar a claude" in m.text]
        duenos2 = [m for m in inbox.messages(self.root, "claude")
                   if m.sender == "check" and "[al-dueño] obligación vencida" in m.text]
        self.assertEqual(len(escalados2), 1)
        self.assertEqual(len(duenos2), 1)

    def test_dev_no_managed_bloqueo_exige_y_escala(self):
        # a: un [bloqueo] de dev (no managed) sin respuesta citada es pendiente
        # y entra en el resumen de escala pasado el umbral.
        inbox.send(self.root, "PM-calidad", "dev-X", "[bloqueo] MOVER-GATE sin commit", T61)
        corte = datetime.datetime.strptime("2026-11-19 00:00 -0300", inbox.FMT)
        pend = inbox._decisiones_pendientes(self.root, corte)
        self.assertIn(("PM-calidad", "M-1"), [(pm, m.id) for pm, m in pend])
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("bloqueo pendiente: PM-calidad M-1" in l for l in lineas))
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(len(escalados), 1)
        self.assertIn("PM-calidad M-1", escalados[0].text)

    def test_bloqueo_en_buzon_del_asistente_escala_al_dueno(self):
        # b/e: ackeado hace 61 min, sigue exigiendo y va por [al-dueño],
        # no por un [encargo] al mismo buzón que ya lo tiene.
        inbox.send(self.root, "claude", "PM-calidad", "[bloqueo] sin actor efectivo", T61)
        inbox.ack(self.root, "claude", ["M-1"])
        lineas, flags = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertTrue(any("bloqueo pendiente: claude M-1" in l for l in lineas))
        duenos = [m for m in inbox.messages(self.root, "claude")
                  if m.sender == "check" and "[al-dueño] obligación vencida" in m.text]
        self.assertEqual(len(duenos), 1)
        self.assertIn("claude M-1", duenos[0].text)
        self.assertIn("{clase:al-dueno}", duenos[0].text)
        self.assertEqual([m for m in inbox.messages(self.root, "claude")
                          if m.sender == "check" and "escalar a claude" in m.text], [])
        self.assertTrue(any("obligación M-1 escalada al dueño" in f for f in flags))

    def test_segunda_corrida_no_duplica_el_al_dueno(self):
        # c: dedupe por par (buzón, M-NNN) también en el canal al-dueño.
        inbox.send(self.root, "claude", "PM-calidad", "[bloqueo] sin actor efectivo", T61)
        inbox.ack(self.root, "claude", ["M-1"])
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        duenos = [m for m in inbox.messages(self.root, "claude")
                  if m.sender == "check" and "[al-dueño] obligación vencida" in m.text]
        self.assertEqual(len(duenos), 1)

    def test_respuesta_con_cita_del_buzon_levanta_la_obligacion(self):
        # d: la salida observable que cierra es la respuesta que cita el par,
        # no el ack. La segunda corrida no agrega otro aviso.
        inbox.send(self.root, "claude", "PM-calidad", "[bloqueo] sin actor efectivo", T61)
        inbox.ack(self.root, "claude", ["M-1"])
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        inbox.send(self.root, "claude", "PM-calidad",
                   "[respuesta] respondo claude M-1: dale", T0)
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertEqual([l for l in lineas if "bloqueo pendiente:" in l], [])
        duenos = [m for m in inbox.messages(self.root, "claude")
                  if m.sender == "check" and "[al-dueño] obligación vencida" in m.text]
        self.assertEqual(len(duenos), 1)

    def test_bloqueo_dev_con_recibo_lanzado_sigue_hasta_descartado(self):
        # g: el recibo `lanzado` sin commit deja la obligación abierta; el
        # descarte es salida observable y la cierra (lector único de recibos).
        qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(qdir, exist_ok=True)
        recibo = os.path.join(qdir, "P-1.delivery")

        def escribir(estado):
            with open(recibo, "w", encoding="utf-8") as f:
                json.dump({"id": "P-1", "ticket": "MOVER-GATE",
                           "pm": "PM-calidad", "status": estado}, f)

        escribir("lanzado")
        inbox.send(self.root, "PM-calidad", "dev-MOVER",
                   "[bloqueo] MOVER-GATE sin commit", T61)
        corte = datetime.datetime.strptime("2026-11-19 00:00 -0300", inbox.FMT)
        pares = lambda: [(pm, m.id) for pm, m in
                         inbox._decisiones_pendientes(self.root, corte)]
        self.assertIn(("PM-calidad", "M-1"), pares())
        escribir("descartado")
        self.assertEqual(pares(), [])


if __name__ == "__main__":
    unittest.main()
