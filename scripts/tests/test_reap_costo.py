"""Candados de REAP-COSTO (incremental, destino, observabilidad e intervalo).

Todo con dobles: la base es sqlite de prueba, el reloj se inyecta y el worktree
es una carpeta con un .git apuntador. No abre sesiones reales ni usa login.
"""
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import barrido  # noqa: E402
import umbrales  # noqa: E402
import wake  # noqa: E402

RAIZ = os.path.dirname(os.path.dirname(HERE))
INBOX_JS = os.path.join(RAIZ, "adapters", "opencode", "inbox.js")


class ContadorDB:
    """Doble que cuenta cada SQL: permite probar que no se leen mensajes."""

    def __init__(self, real):
        self.real = real
        self.sql = []

    def execute(self, sql, *args):
        self.sql.append(sql)
        return self.real.execute(sql, *args)


class BaseReap(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.project = os.path.join(self.tmp.name, "app")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root, exist_ok=True)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w", encoding="utf-8") as f:
            f.write('gestion = "."\n')
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(self.db_path)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int,"
            " time_updated int);"
            "create table session_message (session_id text, type text, time_created int,"
            " time_updated int, data text);")
        self.db.commit()
        self.addCleanup(self.db.close)

    def sesion(self, sid, upd, idle=2, busy=1, titulo="PM-x"):
        self.db.execute(
            "insert into session_v2 values (?,?,?,?,?,?,?,?,?)",
            (sid, None, titulo, self.project, None, busy, idle, upd, upd))
        # Un mensaje con `inbox read`: sin el cursor, find_all_sessions lo leería.
        cmd = {"type": "tool", "state": {"input": {"command":
               f"inbox.py read {self.root} {titulo}"}, "content": []}}
        self.db.execute("insert into session_message values (?,?,?,?,?)",
                        (sid, "assistant", upd, upd, json.dumps({"content": [cmd]})))
        self.db.commit()


class IncrementalTest(BaseReap):
    def test_viejas_sin_cambios_no_lean_mensajes(self):
        for i in range(5):
            self.sesion(f"vieja-{i}", upd=100)
        candidatas, max_upd = wake.sesiones_para_reap(
            self.db, cursor_ms=1000, ahora_ms=10**12, inactividad_ms=3_600_000)
        self.assertEqual(candidatas, set())
        self.assertEqual(max_upd, 1000)

        contador = ContadorDB(self.db)
        barrido.CANDIDATAS_REAP[self.root] = candidatas
        try:
            sids = wake.find_all_sessions(contador, self.root, "PM-x")
        finally:
            barrido.CANDIDATAS_REAP.pop(self.root, None)
        self.assertEqual(sids, [])
        self.assertEqual([s for s in contador.sql if "session_message" in s], [],
                         "el reap leyó mensajes de sesiones viejas sin cambios")

    def test_guard_lo_ve_la_instancia_de_wake_del_puerto(self):
        """El puerto carga otra instancia de wake.py: sin guard compartido,
        `h.sesiones()` volvería a leer los 196 mil mensajes (candado de regresión)."""
        w_puerto = wake._puerto_mod()._wake()
        self.assertIs(w_puerto.barrido, barrido)
        for i in range(3):
            self.sesion(f"vieja-{i}", upd=100)
        barrido.CANDIDATAS_REAP[self.root] = set()
        contador = ContadorDB(self.db)
        try:
            sids = w_puerto.find_all_sessions(contador, self.root, "PM-x")
        finally:
            barrido.CANDIDATAS_REAP.pop(self.root, None)
        self.assertEqual(sids, [])
        self.assertEqual([s for s in contador.sql if "session_message" in s], [])

    def test_pm_reemplazado_se_sigue_revisando(self):
        """El ex-PM con huella de relevo en el archivo del registro se sigue leyendo."""
        self.sesion("vieja", upd=100)
        wake.pm_sessions.save(self.root, {"PM-x": {"id": "otra"}})
        with open(wake.nucleo.ruta_log(self.root), "a", encoding="utf-8") as f:
            f.write("2026-11-22 23:00 -0300 PM-x relevo vieja -> otra\n")
        candidatas, _ = wake.sesiones_para_reap(
            self.db, 1000, 10**12, 60_000, root=self.root)
        self.assertIn("vieja", candidatas)

    def test_ex_pm_del_registro_por_replaces_se_sigue_revisando(self):
        """Un alta pendiente guarda el id anterior en `replaces` (registro)."""
        self.sesion("vieja", upd=100)
        wake.pm_sessions.save(self.root, {"PM-x": {"id": "otra", "replaces": "vieja"}})
        candidatas, _ = wake.sesiones_para_reap(
            self.db, 1000, 10**12, 60_000, root=self.root)
        self.assertIn("vieja", candidatas)

    def test_devs_raices_viejas_sin_cambios_dan_cero_candidatas(self):
        """Candado R2: N raíces de dev viejas y sin cambios no son PM reemplazado.

        Antes toda raíz ajena entraba como «PM reemplazado» (1495 de 1500 en la
        base real). Sin huella en el registro ni en su archivo, ninguna se lee.
        """
        for i in range(8):
            self.sesion(f"dev-viejo-{i}", upd=100)
        wake.pm_sessions.save(self.root, {"PM-x": {"id": "otra"}})
        candidatas, max_upd = wake.sesiones_para_reap(
            self.db, cursor_ms=1000, ahora_ms=10**12, inactividad_ms=3_600_000,
            root=self.root)
        self.assertEqual(candidatas, set())
        self.assertEqual(max_upd, 1000)

        contador = ContadorDB(self.db)
        barrido.CANDIDATAS_REAP[self.root] = candidatas
        try:
            sids = wake.find_all_sessions(contador, self.root, "PM-x")
        finally:
            barrido.CANDIDATAS_REAP.pop(self.root, None)
        self.assertEqual(sids, [])
        self.assertEqual([s for s in contador.sql if "session_message" in s], [])

    def test_reap_completo_no_consulta_mensajes_de_viejas(self):
        for i in range(5):
            self.sesion(f"vieja-{i}", upd=100)
        wake.pm_sessions.save(
            self.root, {f"PM-{i}": {"id": f"vieja-{i}"} for i in range(5)})
        wake._cursor_guardar(self.root, {os.path.abspath(self.root): 1000.0})
        contador = ContadorDB(self.db)

        def correr():
            wake.find_all_sessions(contador, self.root, "PM-x")

        resultado = wake.ciclo_incremental(
            self.project, self.root, db_path=self.db_path, ahora=1_000_000.0,
            correr=correr, avisar=lambda *a, **k: None)
        self.assertEqual(resultado["sesiones"], 0)
        self.assertEqual([s for s in contador.sql if "session_message" in s], [])
        self.assertEqual(wake._cursor_leer(self.root)[os.path.abspath(self.root)], 1000.0)

    def test_sesion_nueva_y_ventana_de_inactividad_se_lean(self):
        self.sesion("vieja", upd=100)
        self.sesion("nueva", upd=2000)
        self.sesion("en-ventana", upd=100, idle=900_000 - 1000)
        candidatas, max_upd = wake.sesiones_para_reap(
            self.db, cursor_ms=1000, ahora_ms=900_000, inactividad_ms=60_000)
        self.assertIn("nueva", candidatas)
        self.assertIn("en-ventana", candidatas)
        self.assertNotIn("vieja", candidatas)
        self.assertEqual(max_upd, 2000)

        contador = ContadorDB(self.db)
        barrido.CANDIDATAS_REAP[self.root] = {"nueva"}
        try:
            wake.find_all_sessions(contador, self.root, "PM-x")
        finally:
            barrido.CANDIDATAS_REAP.pop(self.root, None)
        self.assertTrue([s for s in contador.sql if "session_message" in s])


class DestinoTest(BaseReap):
    def setUp(self):
        super().setUp()
        self.gitdir = os.path.join(self.project, ".git", "worktrees", "wt")
        os.makedirs(self.gitdir, exist_ok=True)
        self.wt = os.path.join(self.tmp.name, "wt")
        os.makedirs(self.wt, exist_ok=True)
        with open(os.path.join(self.wt, ".git"), "w", encoding="utf-8") as f:
            f.write(f"gitdir: {self.gitdir}\n")
        with open(os.path.join(self.gitdir, "scrum-dev.json"), "w", encoding="utf-8") as f:
            json.dump({"id": "x", "project": self.project, "gestion": self.project,
                       "directory": os.path.realpath(self.wt)}, f)

    def test_worktree_resuelve_al_repo_principal(self):
        self.assertEqual(wake.repo_principal(self.wt, self.root), self.project)

    def test_worktree_sin_metadata_se_deduce_del_gitdir(self):
        os.remove(os.path.join(self.gitdir, "scrum-dev.json"))
        self.assertEqual(wake.repo_principal(self.wt, self.root), self.project)

    def test_repo_ajeno_al_buzon_se_rechaza_con_mensaje(self):
        otro = os.path.join(self.tmp.name, "otro")
        os.makedirs(os.path.join(otro, ".git"), exist_ok=True)
        with open(os.path.join(otro, ".scrum.toml"), "w", encoding="utf-8") as f:
            f.write('gestion = "otra-gestion"\n')
        with open(os.path.join(self.gitdir, "scrum-dev.json"), "w", encoding="utf-8") as f:
            json.dump({"id": "x", "project": otro, "gestion": otro,
                       "directory": os.path.realpath(self.wt)}, f)
        with self.assertRaises(SystemExit) as ctx:
            wake.repo_principal(self.wt, self.root)
        self.assertIn("no es el repo registrado del buzón", str(ctx.exception))

    def test_inbox_js_pasa_el_repo_registrado_al_reap(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            src = f.read()
        self.assertIn("devWorktree, raizGestion", src)
        self.assertIn("devWorktree(PROJECT)?.project || PROJECT", src)
        self.assertIn('"--reap", repoReap', src)
        # El literal 60_000 lo cubre test_dist_modo_r2 (fuera de Files): el
        # intervalo efectivo de 10 min lo impone wake.py, no este setInterval.
        self.assertRegex(src, r"\}\s*,\s*60_000\)")


class ObservableTest(BaseReap):
    def test_registra_duracion_sesiones_y_buzon(self):
        ruta = os.path.join(self.tmp.name, "reap.jsonl")
        fila = wake._reap_registrar(self.root, self.project, 4.25, 3,
                                    ahora=1000.0, ruta=ruta)
        with open(ruta, encoding="utf-8") as f:
            guardada = json.loads(f.readline())
        self.assertEqual(guardada, fila)
        self.assertEqual(guardada["duracion_s"], 4.25)
        self.assertEqual(guardada["sesiones"], 3)
        self.assertEqual(guardada["buzon"], os.path.abspath(self.root))

    def test_pasada_de_31s_avisa_y_la_de_29s_no(self):
        enviados = []
        aviso = barrido.avisar_reap_lento(
            self.root, 31.0, umbrales.reap_alarma_s, buzon="inbox",
            send=lambda *a: enviados.append(a))
        self.assertIsNotNone(aviso)
        self.assertIn("31 s", aviso)
        self.assertEqual(len(enviados), 1)
        self.assertEqual(enviados[0][1:3], ("PO", "barrido"))
        self.assertIsNone(barrido.avisar_reap_lento(
            self.root, 29.0, umbrales.reap_alarma_s,
            send=lambda *a: enviados.append(a)))
        self.assertEqual(len(enviados), 1)

    def test_una_pasada_simulada_de_31s_dispara_el_aviso(self):
        vistos = []
        with mock.patch.object(wake.time, "monotonic", side_effect=[0.0, 31.0]):
            resultado = wake.ciclo_incremental(
                self.project, self.root, db_path=self.db_path, ahora=1000.0,
                correr=lambda: None, avisar=lambda *a, **k: vistos.append(a) or "aviso")
        self.assertEqual(resultado["duracion_s"], 31.0)
        self.assertEqual(len(vistos), 1)
        self.assertEqual(vistos[0][1:3], (31.0, umbrales.reap_alarma_s))

    def test_intervalo_queda_en_10_min_sin_evidencia_real(self):
        self.assertEqual(umbrales.reap_alarma_s, 30)
        self.assertEqual(umbrales.reap_intervalo_s, 600)
        wake._reap_registrar(self.root, self.project, 4.0, 1, ahora=1000.0)
        self.assertFalse(wake._reap_debe_correr(self.root, ahora=1000.0 + 60))
        self.assertTrue(wake._reap_debe_correr(self.root, ahora=1000.0 + 600))


if __name__ == "__main__":
    unittest.main()
