"""Candados del borrado de sesiones en el reap (vigilar.reap_borrados).

Migrado de `wake.reap_borrados` al núcleo `vigilar.py` con doble del puerto
(`adapters/ficticio/harness.py`): mismos asserts, contra la política del núcleo.
Nada toca la base real ni procesos.
"""
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
import cli.wake as wake  # noqa: E402  (find_all_sessions: no es vigilancia)
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _cargar_ficticio():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_reap_borrados", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


class BorradosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-a", "PM-b", "PM-z"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        ficticio = _cargar_ficticio()
        self.h = ficticio.crear(self.root)
        self.base = umbrales.ahora_ms()
        self.viejo = self.base + 2 * 3600_000

    def tearDown(self):
        self.tmp.cleanup()

    # -- ayudas -----------------------------------------------------------
    def session(self, buzon, rol="pm", ticket="T-1", padre=None, ocupada=False):
        sid = self.h.lanzar({"buzon": buzon, "rol": rol, "ticket": ticket,
                             "padre": padre, "directorio": self.project,
                             "prompt": f"haz {ticket}"})
        if ocupada:
            self.h.enviar(sid, "trabajo")
        return sid

    def log(self, *sids):
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            for sid in sids:
                f.write(json.dumps({"session": sid, "pm": "PM-a", "ticket": "T-1",
                                    "id": sid}) + "\n")

    def aviso(self, *sids):
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "a", encoding="utf-8") as f:
            for sid in sids:
                f.write(sid + "\n")

    def borrados_de(self, **kw):
        kw.setdefault("ahora_ms", self.viejo)
        return vigilar.reap_borrados(self.h, self.root, **kw)

    def wakes(self):
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            return f.read()

    # -- devs -------------------------------------------------------------
    def test_dev_procesado_se_borra_sin_procesar_y_busy_no(self):
        self.session("PM-a")                                          # vigente del buzón
        ses_ok = self.session("dev-x", rol="dev", ticket="CAL-1", padre="ses_padre")
        ses_falta = self.session("dev-x", rol="dev", ticket="CAL-2", padre="ses_padre")
        ses_busy = self.session("dev-x", rol="dev", ticket="CAL-3", padre="ses_padre",
                                ocupada=True)
        ses_huerfano = self.session("dev-y", rol="dev", ticket="CAL-4")
        self.log(ses_ok, ses_falta, ses_busy)
        self.aviso(ses_ok, ses_busy)  # sin procesar: ni el huérfano ni ses_falta
        self.borrados_de()
        with self.assertRaises(KeyError):
            self.h.estado(ses_ok)
        self.assertIn(self.h.estado(ses_falta)["estado"], ("ocupada", "inactiva"))      # sin procesar: no
        self.assertIn(self.h.estado(ses_busy)["estado"], ("ocupada", "inactiva"))       # busy: no
        self.assertIn(self.h.estado(ses_huerfano)["estado"], ("ocupada", "inactiva"))   # sin procesar ni lanzamiento: no

    def test_dev_sin_parent_pero_lanzado_se_borra(self):
        self.session("PM-a")  # vigente del buzón
        ses_top = self.session("dev-x", rol="dev", ticket="CAL-1", padre=None)
        self.log(ses_top)
        self.aviso(ses_top)
        self.borrados_de()
        with self.assertRaises(KeyError):
            self.h.estado(ses_top)

    # -- PM reemplazado ----------------------------------------------------
    def test_vieja_se_borra_vigente_no(self):
        ses_nueva = self.session("PM-a")
        ses_vieja = self.session("PM-a")
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola')
        lines = self.borrados_de()
        with self.assertRaises(KeyError):
            self.h.estado(ses_vieja)
        self.assertIn(self.h.estado(ses_nueva)["estado"], ("ocupada", "inactiva"))
        self.assertTrue(any("PM reemplazado por " + ses_nueva in l for l in lines), lines)
        self.assertIn(ses_vieja, self.wakes())
        self.assertIn("PM reemplazado por " + ses_nueva, self.wakes())

    def test_po_que_revisa_no_se_borra(self):
        ses_po = self.session("PO")               # vigente de PO: nunca se toca
        self.session("PM-a")                      # vigente de PM-a
        ses_reemplazada = self.session("PO")      # relevada en PO
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola')
        self.borrados_de()
        self.assertIn(self.h.estado(ses_po)["estado"], ("ocupada", "inactiva"))
        with self.assertRaises(KeyError):
            self.h.estado(ses_reemplazada)

    def test_lectora_de_dos_buzones_se_borra_una_vez(self):
        self.session("PM-a")  # vigente de PM-a
        self.session("PM-b")  # vigente de PM-b
        ses_x = self.session("PM-a")  # no es vigente de ningún buzón
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola')
        inbox.send(self.root, "PM-b", "PO", '[aviso] hola')
        lines = self.borrados_de()
        self.assertEqual([l for l in lines if "borrada " + ses_x in l and "PM reemplazado" in l],
                         [f"borrada {ses_x} (PM reemplazado por falso-1)"])
        with self.assertRaises(KeyError):
            self.h.estado(ses_x)

    def test_vieja_con_hijo_sin_procesar_no_se_borra(self):
        self.session("PM-a")
        ses_vieja = self.session("PM-a")
        ses_hijo = self.session("dev-x", rol="dev", ticket="T-1", padre=ses_vieja)
        self.log(ses_hijo)
        self.borrados_de()
        self.assertIn(self.h.estado(ses_vieja)["estado"], ("ocupada", "inactiva"))  # hijo sin procesar: bloquea
        self.aviso(ses_hijo)
        self.borrados_de()
        # procesado: ya no bloquea, y el hijo procesado también se va
        with self.assertRaises(KeyError):
            self.h.estado(ses_hijo)
        with self.assertRaises(KeyError):
            self.h.estado(ses_vieja)

    def test_vieja_que_es_vigente_de_otro_buzon_no_se_borra(self):
        ses_vigente_b = self.session("PM-b")  # vigente de PM-b desde el inicio
        ses_nueva = self.session("PM-a")
        ses_vieja = self.session("PM-a")
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola')
        inbox.send(self.root, "PM-b", "PO", '[aviso] hola')
        self.borrados_de()
        self.assertIn(self.h.estado(ses_vigente_b)["estado"], ("ocupada", "inactiva"))
        self.assertIn(self.h.estado(ses_nueva)["estado"], ("ocupada", "inactiva"))
        with self.assertRaises(KeyError):
            self.h.estado(ses_vieja)

    # -- inactividad (dueño 2026-11-11: no borrar sesiones con trabajo actual) --
    def test_reemplazada_reciente_no_se_borra_antigua_si(self):
        self.session("PM-a")
        ses_vieja = self.session("PM-a")
        lines = vigilar.reap_borrados(self.h, self.root, ahora_ms=self.base)
        self.assertEqual(lines, [])  # creada ahora: no se toca
        self.assertIn(self.h.estado(ses_vieja)["estado"], ("ocupada", "inactiva"))
        lines = self.borrados_de()
        self.assertTrue(any("borrada " + ses_vieja in l for l in lines), lines)
        with self.assertRaises(KeyError):
            self.h.estado(ses_vieja)

    def test_dev_procesado_con_actividad_reciente_no_se_borra(self):
        self.session("PM-z")  # vigente de su buzón: no compite por PM-a
        ses_dev = self.session("dev-x", rol="dev", ticket="T-1", padre="ses_pm")
        self.log(ses_dev)
        self.aviso(ses_dev)
        self.assertEqual(vigilar.reap_borrados(self.h, self.root, ahora_ms=self.base), [])
        self.assertIn(self.h.estado(ses_dev)["estado"], ("ocupada", "inactiva"))  # procesado pero activo ahora: no
        self.borrados_de()
        with self.assertRaises(KeyError):
            self.h.estado(ses_dev)  # con 2 h quieta: se borra

    def test_pm_reemplazado_con_hijo_activo_no_se_borra(self):
        self.session("PM-a")
        ses_vieja = self.session("PM-a")
        ses_hijo = self.session("dev-x", rol="dev", ticket="T-1", padre=ses_vieja)
        self.h.enviar(ses_hijo, "trabajo")
        self.aviso(ses_hijo)  # procesado igual: la actividad del hijo protege al padre
        self.borrados_de()
        self.assertIn(self.h.estado(ses_vieja)["estado"], ("ocupada", "inactiva"))

    # -- la vigente del PO nunca entra en la lista ---------------------------
    def test_po_vigente_sin_firma_tampoco_se_borra(self):
        ses_x = self.session("PO")                # vigente de PO
        self.session("PM-a")                      # vigente de PM-a
        ses_po = self.session("PO")               # relevada del PO
        inbox.send(self.root, "PO", "PO", '[aviso] hola')
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola')
        lines = self.borrados_de()
        self.assertIn(self.h.estado(ses_x)["estado"], ("ocupada", "inactiva"))
        with self.assertRaises(KeyError):
            self.h.estado(ses_po)
        self.assertTrue(any("borrada " + ses_po in l for l in lines), lines)

    # -- modo y fallos ------------------------------------------------------
    def test_barrido_unico_da_lo_mismo_que_un_like_por_buzon(self):
        """Candado de `find_all_sessions` (no es vigilancia: sigue en wake.py)."""
        import sqlite3
        db_path = os.path.join(self.tmp.name, "opencode.db")
        db = sqlite3.connect(db_path)
        db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        for sid, t in (("ses_vieja", 1), ("ses_nueva", 2)):
            db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                       (sid, None, "PM-a", self.project, None, 1, 2, t))
            db.execute("insert into session_message values (?,?,?,?)",
                       (sid, "assistant", t, json.dumps({"content": [{"type": "text",
                                                                       "text": "ok"}]})))
        db.commit()
        wake._registro().save(self.root, {"PM-a": {"id": "ses_nueva"}})
        rows = wake._read_rows(db)
        self.assertEqual(wake._find_all_sessions(db, self.root, "PM-a"),
                         wake._find_all_sessions(db, self.root, "PM-a", _rows=rows, _ident={}))
        db.close()

    def test_en_seco_no_borra(self):
        self.session("PM-a")
        ses_vieja = self.session("PM-a")

        def boom(sid):
            raise AssertionError(f"no debió borrar {sid}")

        with mock.patch.object(self.h, "borrar", side_effect=boom):
            lines = vigilar.reap_borrados(self.h, self.root, en_seco=True,
                                          ahora_ms=self.viejo)
        self.assertTrue(any("borraría" in l and ses_vieja in l for l in lines), lines)
        self.assertIn(self.h.estado(ses_vieja)["estado"], ("ocupada", "inactiva"))
        self.assertFalse(os.path.exists(os.path.join(self.root, ".wakes.log")))

    def test_otro_borrado_en_curso_se_omite(self):
        import fcntl
        self.session("PM-a")
        ses_vieja = self.session("PM-a")
        with open(os.path.join(self.root, vigilar.BORRADOS_LOCK), "w") as tomado:
            fcntl.flock(tomado, fcntl.LOCK_EX)
            lines = self.borrados_de()
        self.assertIn(self.h.estado(ses_vieja)["estado"], ("ocupada", "inactiva"))
        self.assertEqual(lines, ["otro borrado en curso, se omite este reap"])

    def test_fallo_se_registra_y_el_reap_sigue(self):
        self.session("PM-z")  # ses_pm: solo para resolver el PM del dev
        ses_ok = self.session("dev-x", rol="dev", ticket="T-1", padre="ses_pm")
        self.session("PM-a")  # vigente de PM-a
        ses_vieja = self.session("PM-a")
        self.log(ses_ok)
        self.aviso(ses_ok)

        real_archivar = self.h.archivar

        def falla_o_guarda(sid, destino):
            if sid == ses_ok:
                raise RuntimeError("permiso denegado")
            return real_archivar(sid, destino)

        with mock.patch.object(self.h, "archivar", side_effect=falla_o_guarda):
            lines = self.borrados_de()
        self.assertIn(self.h.estado(ses_ok)["estado"], ("ocupada", "inactiva"))
        with self.assertRaises(KeyError):
            self.h.estado(ses_vieja)
        self.assertTrue(any("borrado falló " + ses_ok in l for l in lines), lines)
        self.assertIn("borrado falló " + ses_ok, self.wakes())
        self.assertIn("borrada sesión " + ses_vieja, self.wakes())


if __name__ == "__main__":
    unittest.main()
