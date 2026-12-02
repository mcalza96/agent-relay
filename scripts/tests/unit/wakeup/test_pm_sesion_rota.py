"""PM-SESION-ROTA R8: la sesión de un PM sobre el tope se renueva en momento seguro.

Candados con dobles del puerto público, sin red, sin procesos reales y sin sesión:

1. sobre el tope e idle: se rota una vez, quedan `relevo` y `pm-rotado`, y la
   sesión nueva recibe el anclaje y el correo no leído en su primer despertar;
2. ocupada, sin muestra o sin despertar libre: no se rota;
3. PO y sesiones interactivas nunca se rotan; la vieja sigue en la base.

Ejecutar: `cd scripts && python3 -m unittest -v tests.unit.wakeup.test_pm_sesion_rota`.
"""
from contextlib import closing
import datetime
import json
import os
import sqlite3
import tempfile
import unittest
from unittest import mock

import wakeup.wake as despertar  # noqa: E402
import observe.observe_devs as observa_devs  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 12, 1, 12, 0, 0, tzinfo=TZ)
VIEJA = "ses_vieja"
CACHE_ALTA = 200_000_000
CACHE_BASE = 2_000_000
TOTALES_BASE = {"entrada": 1_000_000, "cache": CACHE_BASE, "salida": 100_000}
TOTALES_ALTOS = {"entrada": 1_000_000, "cache": CACHE_ALTA, "salida": 100_000}

ANCLA = """# Focus of project

objetivo-del-proyecto

| Id | Kind | Scope | Human's words | Date | Status |
| --- | --- | --- | --- | --- | --- |
| D-1 | objective | project | objetivo-del-proyecto | 2026-11-23 | in force |

## Archived
texto-archivado-que-no-debe-aparecer
"""


class Puerto:
    """Puerto público en memoria: estado, sesiones, tokens y alta de sesiones."""

    def __init__(self, app, db_path):
        self.app, self.db_path = app, db_path
        self.totales = {}
        self.estado_ = "inactiva"
        self.ocupada_ = False
        self.enviados = []
        self.renovaciones = []

    def estado(self, sid):
        return {"estado": self.estado_}

    def sesiones(self, root):
        with closing(sqlite3.connect(self.db_path)) as db:
            return [{"id": r[0], "buzon": r[1], "directorio": r[2]}
                    for r in db.execute("select id, title, directory from session_v2 "
                                        "where time_archived is null")]

    def detalle_sesion(self, sid):
        return {"totales": self.totales.get(sid)}

    def crear_sesion(self, sid, title, directory):
        with closing(sqlite3.connect(self.db_path)) as db, db:
            db.execute("insert into session_v2 values (?, null, ?, ?, null)",
                       (sid, title, directory))

    def encontrar(self, root, buzon):
        return pm_sessions.registry(root).get(buzon, {}).get("id")

    def enviar(self, sid, texto):
        self.enviados.append((sid, str(texto)))
        return True

    def renovar(self, root, pm, actual, *, repo=None):
        """Doble del puerto: relevo y stdout con el id nuevo al final (M-2330)."""
        self.renovaciones.append((root, pm, actual, repo))
        with closing(sqlite3.connect(self.db_path)) as db, db:
            nueva = pm_sessions.configure(
                db, root, pm, replace=actual,
                create=lambda sid, title: self.crear_sesion(sid, title, self.app),
                candidates=lambda *_: [s["id"] for s in self.sesiones(root)],
                busy=lambda *_: self.ocupada_)
        return f"relevo {pm} {actual} -> {nueva}".splitlines()[-1].split()[-1]


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": "", "GESTION": ""})
        env.start()
        self.addCleanup(env.stop)
        base = self.tmp.name
        self.app = os.path.join(base, "app")
        self.gestion = os.path.join(base, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.db_path = os.path.join(base, "opencode.db")
        for repo in (self.app, self.gestion):
            os.makedirs(os.path.join(repo, ".git"))
        with open(str(config_local(self.app)), "w", encoding="utf-8") as f:
            f.write(f'gestion = "{self.gestion}"\n')
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        foco = os.path.join(self.gestion, "focus")
        os.makedirs(foco)
        with open(os.path.join(foco, "PROJECT.md"), "w", encoding="utf-8") as f:
            f.write(ANCLA)
        with closing(sqlite3.connect(self.db_path)) as db, db:
            db.execute("create table session_v2 (id text primary key, parent_id text, "
                       "title text, directory text, time_archived int)")
            db.execute("insert into session_v2 values (?, null, ?, ?, null)",
                       (VIEJA, "PM-tests", self.app))
        self.puerto = Puerto(self.app, self.db_path)
        self.registro({})
        # El repo principal sale del registro de proyectos; la vía de producción
        # no se parchea: el relevo lo ejecuta el método público del puerto.
        import core.projects as proyectos
        lista = mock.patch.object(
            proyectos, "lista",
            return_value=[{"repo": self.app, "gestion": self.gestion}])
        lista.start()
        self.addCleanup(lista.stop)

    def registro(self, entries):
        entries = {"PM-tests": {"harness": "doble", "id": VIEJA}, **entries}
        with open(os.path.join(self.root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump(entries, f)

    def muestras(self, por_sid):
        estado = {sid: {"ts": AHORA.timestamp() - 11 * 60, "totales": totales}
                  for sid, totales in por_sid.items()}
        with open(observa_devs.ruta_muestras(self.gestion), "w",
                  encoding="utf-8") as f:
            json.dump(estado, f)

    def muestrear(self, ahora=None):
        return observa_devs.muestrear_tokens(
            self.gestion, ahora=ahora or AHORA,
            crear_lector=lambda nombre, root: self.puerto)

    def despertar(self, root, pm):
        despertar.despertar(root, pm, crear=lambda *_: self.puerto)

    def filas(self):
        ruta = os.path.join(self.gestion, ".sesiones", "tokens.jsonl")
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(linea) for linea in f if linea.strip()]

    def estado_muestras(self):
        with open(observa_devs.ruta_muestras(self.gestion), encoding="utf-8") as f:
            return json.load(f)

    def wakes(self):
        ruta = os.path.join(self.root, ".wakes.log")
        if not os.path.exists(ruta):
            return []
        with open(ruta, encoding="utf-8") as f:
            return [linea for linea in f.read().splitlines() if linea]

    def sesiones_en_db(self):
        with closing(sqlite3.connect(self.db_path)) as db:
            return {r[0] for r in db.execute("select id from session_v2")}

    def corrige_id(self):
        return pm_sessions.registry(self.root)["PM-tests"]["id"]

    def correo(self):
        import messaging.mailbox as inbox
        inbox.send(self.root, "PM-tests", "PO", "[encargo] M-1 rotar sesión")


class SobreTopeIdleTest(Base):
    """Criterio 1: se rota una vez, con relevo, evento, anclaje y no leídos."""

    def test_sobre_tope_idle_rota_una_vez_y_entrega_anclaje_y_no_leidos(self):
        self.puerto.totales = {VIEJA: TOTALES_ALTOS, "ses_nueva": TOTALES_BASE}
        self.muestras({VIEJA: TOTALES_BASE})
        self.correo()
        filas = self.muestrear()
        self.assertTrue(any(f.get("rotar") is True for f in filas),
                        "la muestra sobre el tope debe marcarse para rotar")
        nueva = self.corrige_id()
        self.assertNotEqual(nueva, VIEJA, "una sesión sobre el tope e idle debe rotar")
        self.assertEqual(self.puerto.renovaciones,
                         [(self.root, "PM-tests", VIEJA, self.app)],
                         "el relevo pasa por el método público del puerto")
        relevos = [w for w in self.wakes() if " relevo " in w]
        eventos = [w for w in self.wakes() if " pm-rotado " in w]
        self.assertEqual(len(relevos), 1, self.wakes())
        self.assertIn(f"relevo {VIEJA} -> {nueva}", relevos[0])
        self.assertEqual(len(eventos), 1, self.wakes())
        self.assertIn(f"pm-rotado {VIEJA} -> {nueva} cache={CACHE_ALTA}", eventos[0])
        self.assertIn(VIEJA, self.sesiones_en_db(), "la sesión vieja queda para trazabilidad")
        self.assertEqual(len(self.puerto.enviados), 1, self.puerto.enviados)
        sid, texto = self.puerto.enviados[0]
        self.assertEqual(sid, nueva)
        self.assertIn("objetivo-del-proyecto", texto, "el anclaje va en el primer despertar")
        self.assertIn("M-1 rotar sesión", texto, "van los no leídos del buzón")
        # Una segunda pasada con la sesión nueva por debajo del tope no releva.
        self.muestrear(AHORA + datetime.timedelta(minutes=11))
        self.assertEqual(self.corrige_id(), nueva)
        self.assertEqual(len([w for w in self.wakes() if " relevo " in w]), 1)


class SinRotacionTest(Base):
    """Criterio 2: ocupada, sin muestra o sin despertar libre → sin relevo."""

    def test_ocupada_marca_pero_no_rota(self):
        self.puerto.totales = {VIEJA: TOTALES_ALTOS}
        self.puerto.estado_ = "ocupada"
        self.puerto.ocupada_ = True
        self.muestras({VIEJA: TOTALES_BASE})
        filas = self.muestrear()
        self.assertTrue(any(f.get("rotar") is True for f in filas),
                        "sobre el tope se marca aunque no se pueda rotar")
        self.assertEqual(self.corrige_id(), VIEJA)
        self.assertEqual(self.puerto.renovaciones, [], "ocupada no llama al puerto")
        self.assertEqual(self.estado_muestras()[VIEJA]["rotar"], CACHE_ALTA)
        self.assertFalse(any(" pm-rotado " in w for w in self.wakes()), self.wakes())

    def test_sin_muestra_no_rota_aunque_otro_pm_si_rota(self):
        self.puerto.totales = {VIEJA: None, "ses_otra": TOTALES_ALTOS}
        self.registro({"PM-otra": {"harness": "doble", "id": "ses_otra"}})
        with closing(sqlite3.connect(self.db_path)) as db, db:
            db.execute("insert into session_v2 values ('ses_otra', null, 'PM-otra', ?, null)",
                       (self.app,))
        self.muestras({VIEJA: TOTALES_BASE, "ses_otra": TOTALES_BASE})
        self.muestrear()
        self.assertNotEqual(pm_sessions.registry(self.root)["PM-otra"]["id"], "ses_otra",
                            "con muestra en otro PM, la rotación de ese sí ocurre")
        self.assertEqual(self.corrige_id(), VIEJA, "sin muestra, este PM no se rota")
        self.assertNotIn("rotar", self.estado_muestras().get(VIEJA, {}),
                         "sin muestra de tokens no se marca ni se rota")
        self.assertFalse(any(" pm-rotado " in w and VIEJA in w
                             for w in self.wakes()), self.wakes())

    def test_despertar_en_curso_no_rota(self):
        self.puerto.totales = {VIEJA: TOTALES_ALTOS}
        self.muestras({VIEJA: TOTALES_BASE})
        # Otro despertador tiene el candado del buzón: momento no seguro.
        with open(os.path.join(self.root, f".wake-PM-tests.lock"), "a"):
            pass
        import fcntl
        with open(os.path.join(self.root, ".wake-PM-tests.lock"), "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.muestrear()
        self.assertEqual(self.corrige_id(), VIEJA)
        self.assertFalse(any(" pm-rotado " in w for w in self.wakes()), self.wakes())

    def test_sin_idle_observable_no_rota(self):
        self.puerto.totales = {VIEJA: TOTALES_ALTOS}
        self.puerto.estado_ = None
        self.muestras({VIEJA: TOTALES_BASE})
        filas = self.muestrear()
        self.assertTrue(any(f.get("rotar") is True for f in filas))
        self.assertEqual(self.corrige_id(), VIEJA)
        self.assertEqual(self.puerto.renovaciones, [], "sin idle no llama al puerto")
        self.assertFalse(any(" pm-rotado " in w for w in self.wakes()), self.wakes())


class RenovarPuertoTest(unittest.TestCase):
    """Vía de producción del puerto: CLI y último token de stdout (M-2330)."""

    def test_ultimo_token_y_fallo_cerrado(self):
        import harness as puerto

        class PuertoRenovar(puerto.Harness):
            __module__ = "puerto_opencode"

        with tempfile.TemporaryDirectory() as tmp:
            adapters = os.path.join(tmp, "adapters")
            os.makedirs(os.path.join(adapters, "opencode"))
            with open(os.path.join(adapters, "opencode", "wake.py"), "w",
                      encoding="utf-8") as f:
                f.write("# CLI de prueba\n")
            h = PuertoRenovar(os.path.join(tmp, "inbox"))
            with mock.patch.object(puerto, "_dir_adapters", return_value=adapters), \
                 mock.patch.object(puerto.subprocess, "run") as correr:
                correr.return_value = mock.Mock(returncode=0,
                                                stdout="aviso\nses_nueva-XX\n")
                self.assertEqual(h.renovar("/inbox", "PM-tests", VIEJA, repo="/app"),
                                 "ses_nueva-XX")
                cmd = correr.call_args.args[0]
                self.assertEqual(cmd[-1], VIEJA)
                self.assertEqual(cmd[-2], "--reemplazar")
                correr.return_value = mock.Mock(returncode=1, stdout="")
                self.assertIsNone(h.renovar("/inbox", "PM-tests", VIEJA, repo="/app"))


class NoAdministradaTest(Base):
    """Criterio 3: PO y sesiones interactivas nunca se rotan."""

    def test_po_e_interactiva_nunca_se_rotan(self):
        self.puerto.totales = {VIEJA: TOTALES_ALTOS, "ses_po": TOTALES_ALTOS,
                               "ses_manual": TOTALES_ALTOS}
        self.registro({"PO": {"harness": "doble", "id": "ses_po"},
                       "dev-interactiva": {"harness": "doble", "id": "ses_manual"}})
        with closing(sqlite3.connect(self.db_path)) as db, db:
            for sid, buzon in (("ses_po", "PO"), ("ses_manual", "dev-interactiva")):
                db.execute("insert into session_v2 values (?, null, ?, ?, null)",
                           (sid, buzon, self.app))
        self.muestras({VIEJA: TOTALES_BASE, "ses_po": TOTALES_BASE,
                       "ses_manual": TOTALES_BASE})
        self.muestrear()
        self.assertNotEqual(self.corrige_id(), VIEJA, "el PM gestionado sí se rota")
        registro = pm_sessions.registry(self.root)
        self.assertEqual(registro["PO"]["id"], "ses_po")
        self.assertEqual(registro["dev-interactiva"]["id"], "ses_manual")
        filas = self.filas()
        self.assertFalse(any(f.get("buzon") in ("PO", "dev-interactiva") and f.get("rotar")
                             for f in filas), "PO e interactiva ni se marcan")
        for w in self.wakes():
            self.assertNotIn("pm-rotado PO ", w)
            self.assertNotIn("pm-rotado dev-interactiva ", w)
            self.assertNotIn("relevo ses_po ->", w)
            self.assertNotIn("relevo ses_manual ->", w)


if __name__ == "__main__":
    unittest.main()
