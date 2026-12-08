import contextlib
import glob
import json
import os
import signal
import sqlite3
import sys
import tempfile
import threading
import time
import unittest
from integracion import PLAZO_ARRANQUE_HIJO, salta_en_rapido
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import harness  # noqa: E402 -- cargador público de adapters: fija la DB del fixture
from worktree.state import lanzar_modulo  # noqa: E402
lanzar = lanzar_modulo()  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
import worktree_fixture
from dw_fixture import borrar_con_reintento  # noqa: E402 -- borrado único del fixture


@salta_en_rapido
@worktree_fixture.lento('lanzar sobre el worktree real del fixture (init_desde_plantilla)')
class LanzarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root, exist_ok=True)
        worktree_fixture.registrar_pms(self.root, 'PM-test', 'PM-feed', 'PM-otro', 'PM-calidad', 'PM-a', 'PM-ui')
        self.project = self.tmp.name
        worktree_fixture.init_desde_plantilla(self.project)
        self.db = os.path.join(self.tmp.name, "opencode.db")
        # minimal DB for lanzar
        con = sqlite3.connect(self.db)
        con.executescript(
            "create table session_v2 (id text, title text, time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int, data text);"
        )
        con.commit()
        con.close()
        # La ruta la resuelve el adapter de opencode: se la inyectamos a él por
        # su variable de entorno, no al núcleo (que no conoce esa base).
        self.env = mock.patch.dict(os.environ, {"OPENCODE_DB": self.db})
        import unit.messaging.test_inbox as test_inbox  # import perezoso: respeta qué `lanzar` se importó; test_inbox se movió a unit/messaging/
        test_inbox.patch_puerto(self)
        self.env.start()
        self.addCleanup(self.env.stop)
        # CUPO-DESDE-FIXTURE: el adapter opencode resuelve su DB al cargarse. Fijarla
        # en el cargador (un solo punto) hace que todo conteo de cupo —lanzar, tick,
        # dw.estado— lea la base aislada del fixture, nunca la DB real de la máquina
        # aunque el ambiente traiga OPENCODE_DB de otro proyecto.
        real_cargar = harness.cargar

        def cargar_del_fixture(dir_adapters, nombre):
            mod = real_cargar(dir_adapters, nombre)
            mod.DB = self.db
            return mod

        parche_cargar = mock.patch.object(harness, "cargar", side_effect=cargar_del_fixture)
        parche_cargar.start()
        self.addCleanup(parche_cargar.stop)
        # patch max for tests? use defaults 1/4
        self.calls = []

    def tearDown(self):
        worktree_fixture.cleanup(self.project)
        borrar_con_reintento(self.tmp.cleanup)

    def enqueue(self, *args, **kwargs):
        return inbox.lanzar(*args, **kwargs, project=self.project)

    def _prompt(self, text="TO: dev CAL-99\nhello"):
        p = os.path.join(self.tmp.name, "prompt.md")
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        return p

    def _runner_once(self, session_id="ses_test123"):
        def runner(cmd, prompt_text):
            self.calls.append((cmd, prompt_text))
            out = json.dumps({"sessionID": session_id}) + "\n"
            return out, "", 0

        return runner

    def test_prompt_sin_destinatario_recibe_el_to_del_ticket(self):
        # Antes salía con 2 y el PM reescribía el prompt a mano; el TO: sale del ticket.
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt("# CAL-99 — Ranking\nContenido"))
        self.assertIsNotNone(lanzar.try_launch_one(self.root, runner=self._runner_once()))
        self.assertTrue(self.calls[0][1].startswith("TO: dev-CAL-99\n\n# CAL-99 — Ranking\nContenido"))
        con_to = self._prompt("TO: rev-x\nhola")
        self.assertEqual(inbox.read_dev_prompt(con_to, "CAL-99"), "TO: rev-x\nhola")  # el TO: propio manda

    def test_prompt_borrado_despues_de_encolar_no_reserva_ni_crea_worktree(self):
        prompt = Path(self._prompt())
        qid = self.enqueue(self.root, "PM-calidad", "CAL-99", str(prompt))
        prompt.unlink()
        runner = self._runner_once()
        for _ in range(2):
            self.assertIsNone(lanzar.try_launch_one(self.root, runner=runner))
        queue = Path(self.root, ".lanzar")
        record = json.loads((queue / f"{qid}.json").read_text())
        self.assertEqual(record["status"], "blocked")
        self.assertFalse(list(queue.glob("*.claim")))
        self.assertFalse((queue / "log").exists())
        self.assertEqual(self.calls, [])
        self.assertEqual(len(inbox.messages(self.root, "PM-calidad")), 1)

    def test_raiz_que_no_es_el_buzon_se_rechaza_sin_encolar(self):
        pr = self._prompt()
        project = self.tmp.name  # contiene inbox/: es el proyecto
        with self.assertRaisesRegex(ValueError, "quisiste decir .*inbox"):
            inbox.lanzar(project, "PM-calidad", "CAL-99", pr)
        with self.assertRaisesRegex(ValueError, "no existe"):
            inbox.lanzar(os.path.join(self.tmp.name, "nada"), "PM-calidad", "CAL-99", pr)
        self.assertFalse(os.path.exists(os.path.join(project, ".lanzar")))
        self.assertFalse(os.path.exists(os.path.join(self.tmp.name, "nada")))

    def test_con_pausa_solo_se_lanzan_los_devs_de_su_dueno(self):
        # 2026-11-05: .pausa era una convención que ningún código leía.
        with open(os.path.join(self.root, ".pausa"), "w") as f:
            f.write("PM-calidad ORDEN-5\n")
        self.enqueue(self.root, "PM-ui", "UI-1", self._prompt("TO: dev UI-1\nx"))
        runner = self._runner_once("ses_ui")
        self.assertIsNone(lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner))
        self.assertEqual(self.calls, [])
        self.assertEqual(len(glob.glob(os.path.join(self.root, ".lanzar", "*.json"))), 1)  # sigue en cola
        self.enqueue(self.root, "PM-calidad", "ORDEN-5", self._prompt("TO: dev ORDEN-5\nx"))
        self.assertEqual(lanzar.try_launch_one(self.root, binario="/fake/opencode",
                                               runner=self._runner_once("ses_cal")), "ses_cal")
        os.remove(os.path.join(self.root, ".pausa"))                                        # se levanta
        self.assertEqual(lanzar.try_launch_one(self.root, binario="/fake/opencode",
                                               runner=self._runner_once("ses_ui")), "ses_ui")

    def test_un_pedido_produce_exactamente_una_llamada(self):
        pr = self._prompt()
        qid = self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        # ensure queue file exists
        qfiles = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        self.assertEqual(len(qfiles), 1)
        runner = self._runner_once("ses_one")
        sid = lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner)
        self.assertEqual(sid, "ses_one")
        self.assertEqual(len(self.calls), 1)
        # El ticket sigue visible y el pedido identifica la sesión sin confundir devoluciones.
        self.assertIn(f"dev CAL-99 [{qid}]", self.calls[0][0])
        # queue consumed
        qfiles2 = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        self.assertEqual(len(qfiles2), 0)
        # second call without new enqueue does nothing
        sid2 = lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner)
        self.assertIsNone(sid2)
        self.assertEqual(len(self.calls), 1)
        # log has one entry with pm->session
        with open(os.path.join(self.root, ".lanzar", "log"), encoding="utf-8") as f:
            lines = [json.loads(l) for l in f]
        self.assertEqual(lines[0]["pm"], "PM-calidad")
        self.assertEqual(lines[0]["session"], "ses_one")
        self.assertEqual(lines[0]["ticket"], "CAL-99")

    def test_un_pm_lanza_varios_devs_y_solo_el_global_encola(self):
        # 2026-11-05 el dueño quitó el tope por PM: un segundo dev del mismo PM sale con el primero
        # vivo; lo único que encola es MAX_GLOBAL, en orden FIFO.
        reloj = worktree_fixture.reloj_simulado()
        prompts = []
        for n in (10, 11, 12):
            pr = os.path.join(self.tmp.name, f"prompt{n}.md")
            with open(pr, "w", encoding="utf-8") as f:
                f.write(f"TO: dev CAL-{n}\nx")
            self.enqueue(self.root, "PM-calidad", f"CAL-{n}", pr)
            reloj.dormir(0.01)
        self.assertFalse(hasattr(lanzar, "MAX_PER_PM"))
        old = lanzar.MAX_GLOBAL
        lanzar.MAX_GLOBAL = 2
        try:
            for n in (10, 11):
                sid = lanzar.try_launch_one(self.root, binario="/fake/opencode",
                                            runner=self._runner_once(f"ses_{n}"))
                self.assertEqual(sid, f"ses_{n}")
                con = sqlite3.connect(self.db)
                con.execute("insert into session_v2 values (?,?,?,?)", (f"ses_{n}", f"dev CAL-{n}", 2, 1))
                con.commit()
                con.close()
            self.assertIsNone(lanzar.try_launch_one(self.root, binario="/fake/opencode",
                                                    runner=self._runner_once("ses_12")))
            qfiles = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
            self.assertEqual(len(qfiles), 1)
            self.assertIn("CAL-12", open(qfiles[0], encoding="utf-8").read())
            con = sqlite3.connect(self.db)
            con.execute("update session_v2 set time_busy=1, time_idle=2 where id='ses_10'")
            con.commit()
            con.close()
            self.assertEqual(lanzar.try_launch_one(self.root, binario="/fake/opencode",
                                                   runner=self._runner_once("ses_12")), "ses_12")
        finally:
            lanzar.MAX_GLOBAL = old

    def test_cupo_del_fixture_ignora_diez_devs_vivos_de_la_maquina(self):
        """El cupo sale del fixture: diez devs vivos en la DB de la máquina no lo llenan."""
        maquina = os.path.join(self.tmp.name, "maquina.db")
        con = sqlite3.connect(maquina)
        con.executescript(
            "create table session_v2 (id text, title text, time_busy int, time_idle int);")
        for n in range(10):
            sid = f"ses_maquina_{n}"
            titulo = f"dev MAQ-{n} [{sid}]"
            con.execute("insert into session_v2 values (?,?,?,?)", (sid, titulo, 2, 1))
            # En la base del fixture esas mismas sesiones ya terminaron: el cupo
            # del test debe verlas idle, no los diez vivos de la máquina.
            with sqlite3.connect(self.db) as fixture_db:
                fixture_db.execute("insert into session_v2 values (?,?,?,?)",
                                   (sid, titulo, 1, 2))
        con.commit()
        con.close()
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            for n in range(10):
                sid = f"ses_maquina_{n}"
                f.write(json.dumps({"pm": "PM-calidad", "ticket": f"MAQ-{n}",
                                    "id": f"ped-maq-{n}", "session": sid,
                                    "title": f"dev MAQ-{n} [{sid}]"}) + "\n")
        with mock.patch.dict(os.environ, {"OPENCODE_DB": maquina}), \
             mock.patch.object(lanzar, "MAX_GLOBAL", 10):
            sid = lanzar.try_launch_one(self.root, runner=self._runner_once("ses_del_fixture"))
        self.assertEqual(sid, "ses_del_fixture")

    def test_dev_que_termina_sin_mensaje_deja_aviso_al_pm(self):
        # enqueue and launch, then simulate failed session
        pr = self._prompt()
        self.enqueue(self.root, "PM-calidad", "CAL-12", pr)
        runner = self._runner_once("ses_fail")
        sid = lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner)
        self.assertEqual(sid, "ses_fail")
        # insert failed idle message
        con = sqlite3.connect(self.db)
        con.execute("insert into session_v2 values (?,?,?,?)", ("ses_fail", "dev CAL-12", 1, 2))
        con.execute(
            "insert into session_message values (?,?,?,?)",
            ("ses_fail", "idle", 1000, json.dumps({"outcome": "failed", "error": {"message": "limite del proveedor"}})),
        )
        con.commit()
        con.close()
        # session is now idle+failed, not busy, so active counts 0
        # reap should send mailbox to PM
        lanzar._reap_failed(self.root)
        msgs = inbox.messages(self.root, "PM-calidad")
        self.assertTrue(any("murió sin reportar" in m.text and "ses_fail" in m.text for m in msgs))
        self.assertTrue(any("limite del proveedor" in m.text for m in msgs))
        # second reap does not duplicate
        lanzar._reap_failed(self.root)
        msgs2 = inbox.messages(self.root, "PM-calidad")
        self.assertEqual(len(msgs), len(msgs2))

    def test_prompt_without_close_block_gets_entregar_block(self):
        # New contract: a launched prompt carries the entregar close block
        # (entregar emits [listo] on accept); no hand-sent inbox send anymore.
        pr = self._prompt("TO: dev CAL-99\nno block")
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        runner = self._runner_once("ses_close")
        sid = lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner)
        self.assertEqual(sid, "ses_close")
        self.assertEqual(len(self.calls), 1)
        sent_prompt = self.calls[0][1]
        block = lanzar._close_block("PM-calidad", self.root, "CAL-99")
        self.assertIn("dev_worktree entregar", sent_prompt)
        self.assertIn("[listo] CAL-99 reported:", sent_prompt)
        self.assertEqual(sent_prompt.count(block), 1)
        self.assertNotIn("inbox send", sent_prompt)
        # direct helpers: the old inbox-send block still counts (backward compat)
        # and the new entregar block counts too, so ensure stays idempotent
        self.assertFalse(lanzar._has_close_block("nothing here", "PM-calidad"))
        self.assertTrue(lanzar._has_close_block("inbox.py send --to PM-calidad", "PM-calidad"))
        self.assertTrue(lanzar._has_close_block("relay inbox send --to PM-calidad", "PM-calidad"))
        self.assertTrue(lanzar._has_close_block(lanzar._close_block("PM-calidad", self.root, "CAL-99"), "PM-calidad"))
        injected = lanzar._ensure_close_block("hello", "PM-calidad", self.root, "CAL-99")
        self.assertIn("dev_worktree entregar", injected)
        self.assertIn("[listo] CAL-99 reported:", injected)
        self.assertNotIn("inbox send", injected)

    def test_prompt_con_bloque_no_se_duplica(self):
        pr = self._prompt(f"TO: dev CAL-99\nhola\npython3 inbox.py send --to PM-calidad --from dev-CAL-99 {self.root} aviso")
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        runner = self._runner_once("ses_ok")
        sid = lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner)
        self.assertEqual(sid, "ses_ok")
        prompt_enviado = self.calls[0][1]
        self.assertEqual(prompt_enviado.count("inbox.py send"), 1)

    def test_prompt_with_entregar_block_not_duplicated(self):
        block = lanzar._close_block("PM-calidad", self.root, "CAL-99")
        pr = self._prompt(f"TO: dev CAL-99\nhello\n{block}")
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        runner = self._runner_once("ses_ok2")
        sid = lanzar.try_launch_one(self.root, binario="/fake/opencode", runner=runner)
        self.assertEqual(sid, "ses_ok2")
        sent_prompt = self.calls[0][1]
        self.assertEqual(sent_prompt.count(block), 1)

    def test_sesion_borrada_tras_procesar_no_ocupa_cupo(self):
        """Candado 2026-11-11: el reap borra la sesión de un dev ya procesado; sin fila en la base,
        ese dev no puede seguir contando como activo (costos llegó a 23 "activos" y la cola paró)."""
        for sid in ("ses_borrada", "ses_naciendo"):
            lanzar._append_log(self.root, {"pm": "PM-calidad", "ticket": "CAL-99", "id": sid,
                                           "session": sid, "title": f"dev CAL-99 [{sid}]"})
        Path(self.root, ".lanzar", ".aviso-dev").write_text("ses_borrada\n")
        activos = wake_nucleo.vivos_en(self.root)[1]
        self.assertEqual([e["session"] for e in activos], ["ses_naciendo"])

    def test_cupo_pregunta_al_puerto_y_no_a_la_db(self):
        entry = {"pm": "PM-calidad", "ticket": "CAL-99", "id": "p1", "session": "ses_x",
                 "title": "dev CAL-99 [p1]"}
        lanzar._append_log(self.root, entry)

        class Adaptador:
            def __init__(self):
                self.visto = None
                self.vivos = [entry]

            def activas(self, root, entradas):
                self.visto = entradas
                return self.vivos

        adaptador = Adaptador()
        with mock.patch.object(lanzar, "_puerto", return_value=adaptador):
            total, activos = wake_nucleo.vivos_en(self.root)
        counts: dict[str, int] = {}
        for activo in activos:
            counts[activo.get("pm", "")] = counts.get(activo.get("pm", ""), 0) + 1
        self.assertEqual(adaptador.visto, [entry])
        self.assertEqual((total, counts, activos), (1, {"PM-calidad": 1}, [entry]))
        adaptador.vivos = []
        with mock.patch.object(lanzar, "_puerto", return_value=adaptador):
            self.assertEqual(wake_nucleo.vivos_en(self.root)[0], 0)

    def test_sin_id_no_reencola_ni_repite_y_conserva_reserva(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        runner = mock.Mock(return_value=("", "fallo simulado", 1))
        self.assertIsNone(lanzar.try_launch_one(self.root, runner=runner))
        self.assertEqual(len(list(Path(self.root, ".lanzar").glob("*.json"))), 0)
        claims = list(Path(self.root, ".lanzar").glob("*.claim"))
        self.assertEqual(json.loads(claims[0].read_text())["status"], "uncertain")
        self.assertEqual(wake_nucleo.vivos_en(self.root)[0], 1)
        self.assertIsNone(lanzar.try_launch_one(self.root, runner=runner))
        self.assertEqual(runner.call_count, 1)
        self.assertEqual(len(inbox.messages(self.root, "PM-calidad")), 1)
        self.assertNotIn("db_path", inbox.messages(self.root, "PM-calidad")[0].text)
        with self.assertRaisesRegex(ValueError, "en cola"):
            self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt(), retry=True)

    def test_recupera_solo_la_sesion_del_pedido_actual(self):
        with sqlite3.connect(self.db) as db:
            db.execute("insert into session_v2 values ('ses_vieja', 'dev CAL-99', 1, 2)")
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        def runner(cmd, text):
            title = cmd[cmd.index("--title") + 1]
            with sqlite3.connect(self.db) as db:
                db.execute("insert into session_v2 values (?, ?, 2, 1)", ("ses_actual", title))
            return "sin evento JSON", "", 0
        self.assertEqual(lanzar.try_launch_one(self.root, runner=runner), "ses_actual")
        self.assertEqual(inbox.launch_records(self.root)[0]["session"], "ses_actual")

    def test_no_adopta_sesion_anterior_y_reconcilia_despues_sin_relanzar(self):
        with sqlite3.connect(self.db) as db:
            db.execute("insert into session_v2 values ('ses_vieja', 'dev CAL-99', 1, 2)")
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        runner = mock.Mock(return_value=("", "salida perdida", 0))
        self.assertIsNone(lanzar.try_launch_one(self.root, runner=runner))
        claim = next(Path(self.root, ".lanzar").glob("*.claim"))
        title = json.loads(claim.read_text())["title"]
        with sqlite3.connect(self.db) as db:
            db.execute("insert into session_v2 values (?, ?, 2, 1)", ("ses_recuperada", title))
        lanzar.try_launch_one(self.root, runner=runner)
        self.assertEqual(runner.call_count, 1)
        self.assertFalse(claim.exists())
        self.assertEqual(inbox.launch_records(self.root)[0]["session"], "ses_recuperada")

    def test_dos_lanzadores_respetan_cupo_durante_arranque(self):
        for n in (1, 2):
            self.enqueue(self.root, "PM-calidad", f"CAL-{n}", self._prompt())
        entered, release = threading.Event(), threading.Event()
        def first(cmd, text):
            entered.set()
            if not release.wait(5):
                raise RuntimeError("la prueba no liberó el runner")
            return '{"sessionID":"ses_primera"}', "", 0
        with mock.patch.object(lanzar, "MAX_GLOBAL", 1):
            worker = threading.Thread(target=lanzar.try_launch_one,
                                      args=(self.root,), kwargs={"runner": first, "db_path": self.db})
            worker.start()
            try:
                self.assertTrue(entered.wait(3))
                second = mock.Mock(return_value=('{"sessionID":"ses_segunda"}', "", 0))
                self.assertIsNone(lanzar.try_launch_one(self.root, runner=second))
                second.assert_not_called()
                self.assertEqual(len(list(Path(self.root, ".lanzar").glob("*.json"))), 1)
            finally:
                release.set()
                worker.join(5)
            self.assertFalse(worker.is_alive())

    def test_registra_id_y_suelta_el_turno_antes_de_que_termine_el_cli_real(self):
        # LANZAR-PARALELO: el turno se suelta al sessionID. El registro sigue
        # visible mientras el CLI corre, pero try_launch_one ya volvió (antes:
        # esperaba al fin del CLI reteniendo el tick).
        fifo = Path(self.tmp.name, "release")
        os.mkfifo(fifo)
        fd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
        binary = Path(self.tmp.name, "fake-opencode")
        binary.write_text(f"#!{sys.executable}\nimport json\nprint(json.dumps({{'sessionID':'ses_stream'}}), flush=True)\nwith open({str(fifo)!r}) as f: f.read(1)\n")
        binary.chmod(0o700)
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        recorded = threading.Event()
        actual = lanzar._record_session
        results = []
        def record(*args):
            sid = actual(*args)
            recorded.set()
            return sid
        with mock.patch.object(lanzar, "_record_session", side_effect=record):
            worker = threading.Thread(target=lambda: results.append(lanzar.try_launch_one(
                self.root, binario=str(binary))))
            worker.start()
            try:
                self.assertTrue(recorded.wait(PLAZO_ARRANQUE_HIJO), "el ID debe registrarse mientras el proceso sigue vivo")
                worker.join(PLAZO_ARRANQUE_HIJO)  # vuelve sin esperar al CLI: el turno queda suelto
                self.assertFalse(worker.is_alive(), "el turno debe soltarse al sessionID")
                self.assertEqual(results, ["ses_stream"])
                self.assertEqual(inbox.launch_records(self.root)[0]["session"], "ses_stream")
                self.assertEqual(wake_nucleo.vivos_en(self.root)[0], 1)
            finally:
                os.write(fd, b"x")
                worker.join(5)
                os.close(fd)
            self.assertFalse(worker.is_alive())

    def test_tres_pedidos_se_lanzan_en_menos_de_un_tick_con_cli_lento(self):
        # LANZAR-PARALELO (dueño M-1610): el turno se suelta al sessionID y el
        # stream sigue en un proceso separado. Tres lanzamientos secuenciales
        # con un CLI falso que tarda LENTO s en terminar completan en menos de
        # LENTO s (antes: 3 x LENTO, un lanzamiento por tick con el turno
        # retenido; el tope real era ~12 devs/hora). El cupo MAX_GLOBAL se
        # sigue respetando (ver test_dos_lanzadores_respetan_cupo_durante_arranque).
        LENTO = 15
        binario = Path(self.tmp.name, "fake-opencode-lento")
        binario.write_text(
            "#!/usr/bin/env python3\n"
            "import json, sys, time\n"
            "titulo = sys.argv[sys.argv.index('--title') + 1]\n"
            "sid = 'ses_' + ''.join(c if c.isalnum() else '_' for c in titulo)\n"
            "print(json.dumps({'sessionID': sid}), flush=True)\n"
            f"time.sleep({LENTO})\n")
        binario.chmod(0o700)
        reloj = worktree_fixture.reloj_simulado()
        for n in (1, 2, 3):
            self.enqueue(self.root, "PM-calidad", f"PAR-{n}", self._prompt(f"TO: dev PAR-{n}\nx"))
            reloj.dormir(0.01)
        # Los 3 CLI lentos quedan huérfanos (adoptados por init) durmiendo
        # LENTO s: se espía _detach_reap para matarlos en el cleanup y no
        # cargar la máquina de los tests que siguen (los asserts ya corrieron).
        # suppress (sin try): el huérfano ya muerto o ajeno no es fallo del test.
        parche = mock.patch.object(lanzar, "_detach_reap", wraps=lanzar._detach_reap)
        doble = parche.start()
        self.addCleanup(parche.stop)

        def _matar_huerfanos():
            for llamada in doble.call_args_list:
                with contextlib.suppress(ProcessLookupError, PermissionError):
                    os.kill(llamada.args[0].pid, signal.SIGKILL)
        self.addCleanup(_matar_huerfanos)
        inicio = time.monotonic()
        sids = [lanzar.try_launch_one(self.root, binario=str(binario))
                for _ in range(3)]
        transcurrido = time.monotonic() - inicio
        self.assertEqual(len(set(sids)), 3)
        self.assertTrue(all(s and s.startswith("ses_") for s in sids))
        self.assertEqual({e["session"] for e in inbox.launch_records(self.root)}, set(sids))
        self.assertLess(transcurrido, LENTO,
                        f"3 lanzamientos tardaron {transcurrido:.1f} s con un CLI de {LENTO} s")

    def test_tick_log_no_pasa_de_N_lineas(self):
        # LANZAR-PARALELO: tick.log llegó a 1.025.714 líneas / 61 MB sin
        # rotación. El skip recorta a TICK_LOG_MAX_LINES (N declarado en
        # lanzar.py con su justificación).
        p = Path(self.root, ".lanzar", "tick.log")
        p.parent.mkdir(parents=True, exist_ok=True)
        # Líneas de ~120 B: el archivo supera _TICK_LOG_TRIM_BYTES y el skip
        # debe recortarlo (el real llegó a 61 MB sin rotación).
        p.write_text("".join(f"2026-11-21T00:00:00-03:00 tick omitido: relleno {i:06d} {'x' * 80}\n"
                             for i in range(lanzar.TICK_LOG_MAX_LINES + 500)),
                     encoding="utf-8")
        lanzar._tick_skip(self.root, "prueba")
        lineas = p.read_text(encoding="utf-8").splitlines()
        self.assertLessEqual(len(lineas), lanzar.TICK_LOG_MAX_LINES)
        self.assertTrue(lineas[-1].endswith("tick omitido: prueba"))

    def test_caida_tras_log_no_duplica_registro(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        lanzar.try_launch_one(self.root, runner=lambda *a: ("", "sin ID", 1))
        claim = next(Path(self.root, ".lanzar").glob("*.claim"))
        entry = json.loads(claim.read_text())
        entry["_path"] = str(claim)
        with mock.patch.object(lanzar.os, "remove", side_effect=OSError("caída antes de borrar claim")):
            with self.assertRaises(OSError):
                lanzar._record_session(self.root, entry, "ses_guardada")
        self.assertTrue(claim.exists())
        lanzar.try_launch_one(self.root, runner=mock.Mock())
        self.assertFalse(claim.exists())
        self.assertEqual(len(inbox.launch_records(self.root)), 1)

    def test_caida_antes_de_log_retiene_cupo_y_avisa_una_vez(self):
        qid = self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        queued = Path(self.root, ".lanzar", qid + ".json")
        entry = json.loads(queued.read_text())
        entry.update(status="launching", launcher_pid=99999999,
                     title=f"dev CAL-99 [{qid}]")
        claim = queued.with_suffix(".json.claim")
        inbox.write_request(str(queued), entry)
        queued.rename(claim)
        runner = mock.Mock()
        with mock.patch.object(lanzar.os, "kill", side_effect=ProcessLookupError):
            lanzar.try_launch_one(self.root, runner=runner)
            lanzar.try_launch_one(self.root, runner=runner)
        runner.assert_not_called()
        self.assertEqual(json.loads(claim.read_text())["status"], "uncertain")
        self.assertEqual(wake_nucleo.vivos_en(self.root)[0], 1)
        self.assertEqual(len(inbox.messages(self.root, "PM-calidad")), 1)

    def test_reporte_entregado_bloquea_relanzar_aunque_runtime_no_tenga_fila(self):
        record = {"ticket": "CAL-99", "session": "ses_fuera", "expected": "reporte.md",
                  "id": "pedido-previo", "ts": "2026-01-01T00:00:00-03:00"}
        Path(self.root, ".lanzar").mkdir()
        Path(self.tmp.name, "reporte.md").write_text("Entrega lista para revisar")
        Path(self.root, ".lanzar", "log").write_text(json.dumps(record) + "\n")
        with mock.patch.dict(os.environ, {"OPENCODE_DB": self.db}):
            with self.assertRaisesRegex(ValueError, "pendiente de revisión"):
                self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())

    def test_id_registrado_no_observable_bloquea_incluso_retry(self):
        pr = self._prompt()
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        lanzar.try_launch_one(self.root, runner=self._runner_once("ses_no_visible"))
        with mock.patch.dict(os.environ, {"OPENCODE_DB": self.db}):
            with self.assertRaisesRegex(ValueError, "no observable"):
                self.enqueue(self.root, "PM-calidad", "CAL-99", pr, retry=True)
        self.assertEqual(len(list(Path(self.root, ".lanzar").glob("*.json"))), 0)

    def test_sesion_borrada_por_el_reap_no_bloquea_el_retry(self):
        pr = self._prompt()
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        lanzar.try_launch_one(self.root, runner=self._runner_once("ses_reapeada"))
        Path(self.root, ".lanzar", ".aviso-dev").write_text("ses_reapeada\n")
        with mock.patch.dict(os.environ, {"OPENCODE_DB": self.db}):
            self.enqueue(self.root, "PM-calidad", "CAL-99", pr, retry=True)
        self.assertEqual(len(list(Path(self.root, ".lanzar").glob("*.json"))), 1)

    def test_entrega_pendiente_exige_devolucion_explicita(self):
        pr = self._prompt()
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        lanzar.try_launch_one(self.root, runner=self._runner_once("ses_ok"))
        with sqlite3.connect(self.db) as db:
            db.execute("insert into session_v2 values ('ses_ok', 'dev CAL-99', 1, 2)")
            db.execute("insert into session_message values (?, 'idle', 1000, ?)",
                       ("ses_ok", json.dumps({"outcome": "succeeded"})))
        with mock.patch.dict(os.environ, {"OPENCODE_DB": self.db}):
            with self.assertRaisesRegex(ValueError, "pendiente de revisión"):
                self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
            retry = self.enqueue(self.root, "PM-calidad", "CAL-99", pr, retry=True)
        request = Path(self.root, ".lanzar", retry + ".json")
        self.assertTrue(json.loads(request.read_text())["retry"])
        self.assertNotEqual(retry, inbox.launch_records(self.root)[0]["id"])

    def test_relanzar_no_toca_la_entrega_anterior_hasta_entregar(self):
        pr = self._prompt()
        self.enqueue(self.root, "PM-calidad", "CAL-99", pr)
        lanzar.try_launch_one(self.root, runner=self._runner_once("ses_ok"))
        with sqlite3.connect(self.db) as db:
            db.execute("insert into session_v2 values ('ses_ok', 'dev CAL-99', 1, 2)")
        first = inbox.launch_records(self.root)[0]["id"]
        old = Path(self.root, ".lanzar", first + ".delivery")
        old.write_text(json.dumps({"id": first, "status": "delivered", "commit": "a" * 40}))
        closed = Path(self.root, ".lanzar", "otro-cerrado.delivery")
        closed.write_text(json.dumps({"id": "otro-cerrado", "status": "closed"}))
        with mock.patch.dict(os.environ, {"OPENCODE_DB": self.db}):
            self.enqueue(self.root, "PM-calidad", "CAL-99", pr, retry=True)
        data = json.loads(old.read_text())
        self.assertEqual((data["status"], data.get("superseded_by"), data["commit"]),
                         ("delivered", None, "a" * 40))
        self.assertEqual(json.loads(closed.read_text())["status"], "closed")

    def test_lanzar_sin_retry_no_toca_recibos(self):
        Path(self.root, ".lanzar").mkdir()
        rec = Path(self.root, ".lanzar", "x.delivery")
        rec.write_text(json.dumps({"id": "x", "status": "delivered"}))
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        self.assertEqual(json.loads(rec.read_text())["status"], "delivered")

    def test_estatico_inbox_js_lanza_solo_desde_servicio_y_no_hay_sleep_en_loop(self):
        p = os.path.join(HERE, "../../adapters/opencode/inbox.js")
        txt = open(p, encoding="utf-8").read()
        # PLUGIN-NO-LANZA: el plugin ya no lanza; el tick lo corre el fondo único.
        # El candado del lanzamiento vive en test_plugin_no_lanza.py.
        self.assertNotIn("lanzar.py", txt)
        # no hay `sleep` en un loop (el candado estático del ticket)
        # buscamos sleep dentro de un while/for
        import re
        self.assertIsNone(re.search(r"\bwhile\b.*\bsleep\b", txt, re.I | re.S))
        self.assertIsNone(re.search(r"\bfor\b.*\bsleep\b", txt, re.I | re.S))
        # lanzar.py tampoco tiene sleep en loop
        py = open(os.path.join(HERE, "../../adapters/opencode/lanzar.py"), encoding="utf-8").read()
        self.assertNotIn("time.sleep", py)
        self.assertIsNone(re.search(r"\bwhile\b.*\bsleep\b", py, re.I | re.S))

    @worktree_fixture.lento('usa el fixture de worktree con git real (init_desde_plantilla)')
    def test_tick_con_cupo_lleno_pregunta_puede_lanzar_una_sola_vez(self):
        # LANZAR-BLOQUEO-UNO: `lanzables()` ya aplica el cupo. `lanzar_auto` no
        # debe volver a preguntarlo: en el tick completo la única evaluación
        # es la del despacho (`try_launch_one`).
        import board.launchable as lanzables
        epic = os.path.join(self.tmp.name, "epic-Q")
        os.makedirs(os.path.join(epic, "tickets"), exist_ok=True)
        with open(os.path.join(epic, "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n"
                    "| QQ-1 algo | pm/a | - | pending | - | - | 2026-11-26 |\n")
        with mock.patch.object(
                lanzables, "lanzables",
                return_value=[{"ticket": "QQ-1", "pm": "PM-a", "files": ["scripts/a.py"],
                               "motivo": "sin cupo"}]), \
             mock.patch.object(wake_nucleo, "puede_lanzar",
                               return_value=(False, "sin cupo de máquina (1/1)")) as cupo:
            self.assertIsNone(lanzar.tick(self.root, project=self.project))
        self.assertEqual(cupo.call_count, 1)
        self.assertEqual(glob.glob(os.path.join(self.root, ".lanzar", "*.json")), [])



@salta_en_rapido
@worktree_fixture.lento('hereda el worktree real del fixture de LanzarTest')
class LanzarHarnessDesconocidoTest(unittest.TestCase):
    """Un pedido encolado con un harness sin puerto no lanza (blocked + aviso al PM)."""
    setUp, tearDown = LanzarTest.setUp, LanzarTest.tearDown
    enqueue, _prompt, _runner_once = LanzarTest.enqueue, LanzarTest._prompt, LanzarTest._runner_once

    def test_pedido_viejo_con_harness_desconocido_se_bloquea_con_aviso(self):
        self.enqueue(self.root, "PM-calidad", "CAL-99", self._prompt())
        (cola,) = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        with open(cola, encoding="utf-8") as f:
            data = json.load(f)
        data["harness"] = "desconocido-x"
        with open(cola, "w", encoding="utf-8") as f:
            json.dump(data, f)
        self.assertIsNone(lanzar.try_launch_one(self.root, runner=self._runner_once()))
        self.assertEqual(self.calls, [])  # el runner no se llamó
        with open(cola, encoding="utf-8") as f:
            bloqueado = json.load(f)
        self.assertEqual(bloqueado["status"], "blocked")
        self.assertIn("harness desconocido", bloqueado["error"])
        msgs = [m.text for m in inbox.messages(self.root, "PM-calidad")]
        self.assertTrue(any("harness desconocido" in m for m in msgs), msgs)


if __name__ == "__main__":
    unittest.main()


@salta_en_rapido
@worktree_fixture.lento('copias vivas del worktree real del fixture, con su remoto bare')
class FixtureAisladaTest(unittest.TestCase):
    """Candado ACELERAR-FIXTURE-LANZAR: cada copia de la plantilla es un repo
    independiente con su propio remoto bare (misma garantía que
    test_dev_worktree, pero con copias vivas en simultáneo y origen propio)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.copia_a = os.path.join(self.tmp.name, "a")
        self.copia_b = os.path.join(self.tmp.name, "b")
        worktree_fixture.init_desde_plantilla(self.copia_a)
        worktree_fixture.init_desde_plantilla(self.copia_b)

    def tearDown(self):
        worktree_fixture.cleanup(self.copia_a)
        worktree_fixture.cleanup(self.copia_b)
        borrar_con_reintento(self.tmp.cleanup)

    def ejecutar(self, repo, *args):
        """Git del fixture, nunca `subprocess` ni un helper llamado `git`."""
        return worktree_fixture.repo_base.ejecutar(repo, *args)

    def test_copias_con_remoto_propio_no_se_ven_entre_si(self):
        base = self.ejecutar(self.copia_a, "rev-parse", "HEAD")
        self.assertEqual(self.ejecutar(self.copia_b, "rev-parse", "HEAD"), base)
        url_a = self.ejecutar(self.copia_a, "remote", "get-url", "origin")
        url_b = self.ejecutar(self.copia_b, "remote", "get-url", "origin")
        self.assertNotEqual(url_a, url_b)
        self.assertTrue(url_a.endswith("a-origin.git"), url_a)
        self.assertTrue(url_b.endswith("b-origin.git"), url_b)
        # Muta la rama en el remoto local de A y empuja.
        with open(os.path.join(self.copia_a, "aislada.txt"), "w", encoding="utf-8") as f:
            f.write("solo A\n")
        self.ejecutar(self.copia_a, "add", "aislada.txt")
        self.ejecutar(self.copia_a, "-c", "user.name=Fixture", "-c",
                      "user.email=fixture@example.invalid", "commit", "-qm", "solo A")
        self.ejecutar(self.copia_a, "push", "-q", "origin", "main")
        nueva_a = self.ejecutar(self.copia_a, "rev-parse", "HEAD")
        self.assertNotEqual(nueva_a, base)
        # B sigue en el SHA base aunque traiga de su propio remoto.
        self.ejecutar(self.copia_b, "fetch", "-q", "origin")
        self.assertEqual(self.ejecutar(self.copia_b, "rev-parse", "refs/remotes/origin/main"), base)
        self.assertEqual(self.ejecutar(self.copia_b, "rev-parse", "HEAD"), base)
