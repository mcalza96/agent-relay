"""Candados LANZAR-LIDER: una sola instancia corre el barrido (unitario, con dobles).

N instancias simuladas (pids y reloj inyectados, sin procesos reales) contienden
por el mismo buzón: exactamente 1 gana por tick. Sin liderazgo, ni lanzar.py ni
--reap trabajan (rc 0); el relevo es automático (latido vencido o dueño muerto).
"""
import io
import json
import os
import sys
import tempfile
import threading
import unittest
from contextlib import redirect_stdout
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import barrido_lider  # noqa: E402
import lanzar  # noqa: E402
import wake  # noqa: E402
import wake_nucleo  # noqa: E402

N = 27  # las ~27 sesiones del reporte del dueño (M-1196)


class BarridoLiderTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.buzon = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.buzon)
        self.dir = os.path.join(self.tmp.name, "barrido")
        os.makedirs(self.dir)
        self._env = mock.patch.dict(os.environ, {barrido_lider.DIR_ENV: self.dir})
        self._env.start()
        self.addCleanup(self._env.stop)
        self.t0 = 1_000_000.0

    def test_n_instancias_un_solo_lider_por_tick(self):
        """Candado 2 del ticket: N instancias simuladas lanzan 1 proceso por tick (no N)."""
        ganadores = []
        candado = threading.Lock()

        def contender(i):
            if barrido_lider.soy_lider(self.buzon, yo=1000 + i, ahora=self.t0,
                                       es_vivo=lambda pid: True):
                with candado:
                    ganadores.append(i)

        hilos = [threading.Thread(target=contender, args=(i,)) for i in range(N)]
        for h in hilos:
            h.start()
        for h in hilos:
            h.join(10)
            self.assertFalse(h.is_alive(), "un contendiente no terminó en 10 s")
        self.assertEqual(len(ganadores), 1, f"N={N} instancias, ganadores={ganadores}")

    def test_lider_refresca_y_sigue_siendolo(self):
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0))
        ts_antes = barrido_lider.leer(barrido_lider.ruta(self.buzon))["ts"]
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0 + 60))
        ts_despues = barrido_lider.leer(barrido_lider.ruta(self.buzon))["ts"]
        self.assertGreater(ts_despues, ts_antes)
        self.assertFalse(barrido_lider.soy_lider(self.buzon, yo=12, ahora=self.t0 + 60,
                                                es_vivo=lambda pid: True))

    def test_nieto_del_lider_trabaja(self):
        """Un nieto reconocido por el PID del plugin trabaja sin robar el latido."""
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0))
        with mock.patch.dict(os.environ, {barrido_lider.LIDER_ENV: "11"}):
            self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=52, ahora=self.t0 + 1,
                                                    es_vivo=lambda pid: True))
        with mock.patch.dict(os.environ, {barrido_lider.LIDER_ENV: ""}):
            self.assertFalse(barrido_lider.soy_lider(self.buzon, yo=52, ahora=self.t0 + 1,
                                                     es_vivo=lambda pid: True))
        self.assertEqual(barrido_lider.leer(barrido_lider.ruta(self.buzon))["pid"], 11)

    def test_latido_vencido_permite_relevo(self):
        """El líder se pierde sin dejar el barrido muerto: otro toma el relevo."""
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0))
        # dentro del TTL el otro no pasa aunque el líder ya no refresque
        self.assertFalse(barrido_lider.soy_lider(self.buzon, yo=12, ahora=self.t0 + 60,
                                                es_vivo=lambda pid: True))
        # vencido el TTL, relevo aunque el pid siga vivo
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=12,
                                               ahora=self.t0 + barrido_lider.TTL_S + 1,
                                               es_vivo=lambda pid: True))
        # el líder viejo ya no lo es
        self.assertFalse(barrido_lider.soy_lider(self.buzon, yo=11,
                                                ahora=self.t0 + barrido_lider.TTL_S + 2,
                                                es_vivo=lambda pid: True))

    def test_dueno_muerto_permite_relevo_antes_del_ttl(self):
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0))
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=12, ahora=self.t0 + 60,
                                               es_vivo=lambda pid: False))
        with open(barrido_lider.ruta(self.buzon), encoding="utf-8") as f:
            self.assertEqual(json.load(f)["pid"], 12)

    def test_latido_corrupto_no_bloquea(self):
        with open(barrido_lider.ruta(self.buzon), "w", encoding="utf-8") as f:
            f.write("esto no es json {")
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0))

    def test_buzones_distintos_lideres_distintos(self):
        otro = os.path.join(self.tmp.name, "otro-inbox")
        os.makedirs(otro)
        self.assertTrue(barrido_lider.soy_lider(self.buzon, yo=11, ahora=self.t0))
        self.assertTrue(barrido_lider.soy_lider(otro, yo=12, ahora=self.t0))
        self.assertNotEqual(barrido_lider.ruta(self.buzon), barrido_lider.ruta(otro))

    def test_sin_lider_lanzar_sale_0_sin_trabajar(self):
        with mock.patch.object(barrido_lider, "soy_lider", return_value=False), \
                mock.patch.object(lanzar, "try_launch_one",
                                  side_effect=AssertionError("sin líder no trabaja")), \
                redirect_stdout(io.StringIO()) as buf:
            self.assertEqual(lanzar.main([self.buzon]), 0)
        self.assertIn("no es líder", buf.getvalue())
        tick = os.path.join(self.buzon, ".lanzar", "tick.log")
        with open(tick, encoding="utf-8") as f:
            self.assertIn("no es líder", f.read())

    def test_lider_lanzar_si_trabaja(self):
        with mock.patch.object(barrido_lider, "soy_lider", return_value=True), \
                mock.patch.object(lanzar, "try_launch_one", return_value=None) as trabajo, \
                redirect_stdout(io.StringIO()) as buf:
            self.assertEqual(lanzar.main([self.buzon]), 0)
        trabajo.assert_called_once()
        self.assertIn("nada para lanzar", buf.getvalue())

    def _repo_con_buzon(self):
        repo = os.path.join(self.tmp.name, "app")
        os.makedirs(os.path.join(repo, ".git"))  # basta que exista: repo_arg no corre git
        os.makedirs(os.path.join(repo, "inbox"))
        return repo

    def test_sin_lider_reap_sale_0_sin_trabajar(self):
        repo = self._repo_con_buzon()
        with mock.patch.object(barrido_lider, "soy_lider", return_value=False), \
                mock.patch.object(wake, "reap_finished",
                                  side_effect=AssertionError("sin líder no trabaja")), \
                mock.patch.object(wake, "reap_borrados",
                                  side_effect=AssertionError("sin líder no trabaja")), \
                mock.patch.object(wake, "vigilar_turnos",
                                  side_effect=AssertionError("sin líder no trabaja")), \
                mock.patch.object(wake_nucleo, "vigilar_pty",
                                  side_effect=AssertionError("sin líder no trabaja")), \
                redirect_stdout(io.StringIO()) as buf:
            self.assertEqual(wake.main(["--reap", repo]), 0)
        self.assertIn("no es líder", buf.getvalue())

    def test_lider_reap_si_trabaja(self):
        repo = self._repo_con_buzon()
        with mock.patch.object(barrido_lider, "soy_lider", return_value=True), \
                mock.patch.object(wake, "reap_finished", return_value=[]) as rf, \
                mock.patch.object(wake, "reap_borrados", return_value=[]) as rb, \
                mock.patch.object(wake, "vigilar_turnos", return_value=[]) as vt, \
                mock.patch.object(wake_nucleo, "vigilar_pty", return_value=[]) as pt, \
                redirect_stdout(io.StringIO()):
            self.assertEqual(wake.main(["--reap", repo]), 0)
        for trabajo in (rf, rb, vt, pt):
            trabajo.assert_called_once()

    def test_reap_nieto_trabaja(self):
        repo = self._repo_con_buzon()
        root = os.path.join(repo, "inbox")
        pid = os.getpid()
        self.assertTrue(barrido_lider.soy_lider(root, yo=pid, ahora=self.t0))
        with mock.patch.dict(os.environ, {barrido_lider.LIDER_ENV: str(pid)}), \
                mock.patch.object(wake, "reap_finished", return_value=[]) as rf, \
                mock.patch.object(wake, "reap_borrados", return_value=[]), \
                mock.patch.object(wake, "vigilar_turnos", return_value=[]), \
                mock.patch.object(wake_nucleo, "vigilar_pty", return_value=[]), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(wake.main(["--reap", repo]), 0)
        rf.assert_called_once()

    def test_plugin_sin_agentes_opencode_no_toma_lease(self):
        import re
        with open(os.path.join(self.buzon, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-codex": {"harness": "codex", "id": "hilo-1"}}, f)
        self.assertFalse(barrido_lider.tiene_agentes_opencode(self.buzon))
        self.assertFalse(os.path.exists(barrido_lider.ruta(self.buzon)))
        js_path = os.path.join(HERE, "../../adapters/opencode/inbox.js")
        with open(js_path, encoding="utf-8") as f:
            js = f.read()
        body = re.search(r"function esLider\(buzon\) \{(.*?)\n\}", js, re.S).group(1)
        self.assertLess(body.index("tieneAgentesOpenCode(buzon)"), body.index("reclamar()"))

    def test_sweep_no_usa_lease(self):
        repo = self._repo_con_buzon()
        self.assertTrue(barrido_lider.soy_lider(os.path.join(repo, "inbox"), yo=123,
                                                ahora=self.t0))
        with mock.patch.object(barrido_lider, "soy_lider",
                               side_effect=AssertionError("--sweep no consulta el lease")), \
                mock.patch.object(wake.inbox, "main", return_value=0), \
                mock.patch.object(wake, "sweep", return_value=[]), \
                mock.patch.object(wake.inbox, "pause", return_value=None), \
                mock.patch.object(wake, "reap", return_value=[]), \
                mock.patch.object(wake.archivar, "archive", return_value=[]), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(wake.main(["--sweep", repo]), 0)

    def test_inbox_js_filtra_el_barrido_sin_lanzar(self):
        p = os.path.join(HERE, "../../adapters/opencode/inbox.js")
        with open(p, encoding="utf-8") as f:
            js = f.read()
        # el tick y el kick consultan el liderazgo en proceso, antes de spawn
        self.assertIn("esLider(", js)
        self.assertIn("linkSync", js)  # reclamo atómico, igual que link en Python
        self.assertIn('endsWith(".json")', js)  # el watcher ya no patea por tick.log
        # opción c: latido directo en el temporal, sin crear nada
        self.assertNotIn("mkdirSync", js, "el plugin no crea directorios")
        self.assertIn("agent-relay-barrido-lider-", js)
        import hashlib
        import re
        ttl_py = barrido_lider.TTL_S
        m = re.search(r"BARRIDO_TTL_S\s*=\s*(\d+)", js)
        self.assertIsNotNone(m, "inbox.js no declara BARRIDO_TTL_S")
        self.assertEqual(int(m.group(1)), ttl_py, "TTL distinto entre inbox.js y barrido_lider.py")
        # paridad de ruta: mismo sello (sha1 del realpath, 16 hex) y mismo
        # nombre directo en el directorio (el test lo crea; el plugin no)
        real = os.path.realpath(os.path.abspath(self.buzon))
        sello = hashlib.sha1(real.encode()).hexdigest()[:16]
        self.assertEqual(barrido_lider.ruta(self.buzon),
                         os.path.join(self.dir, f"agent-relay-barrido-lider-{sello}.json"))
        self.assertIn("tmpdir()", js)


if __name__ == "__main__":
    unittest.main()
