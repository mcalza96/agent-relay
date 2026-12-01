"""LANZADOR-SIN-INCIERTO: la reserva sin sesión vuelve a la cola con tope y aviso único.

Sin procesos reales: buzón temporal, sqlite de prueba y dobles del puerto,
de `prepare` y de la fase viva del lanzador. Caso 1 corre `try_launch_one` de
verdad; los demás ejercitan la reconciliación del núcleo bajo su candado.
"""
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[1]
SCRIPTS = RAIZ / "scripts"
ADAPTER = RAIZ / "adapters" / "opencode"
sys.path.insert(0, str(SCRIPTS))

from worktree.state import lanzar_modulo  # noqa: E402
lanzar = lanzar_modulo()
import messaging.mailbox as inbox  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

_spec = importlib.util.spec_from_file_location("adapter_sin_incierto", str(ADAPTER / "launcher/launch.py"))
adapter = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = adapter
_spec.loader.exec_module(adapter)


def _reservas():
    from launcher import reservas
    return reservas


class _Puerto:
    """Doble: lee la sqlite de prueba y delega la reconciliación al adapter."""

    def __init__(self, caso):
        self.caso = caso

    def activas(self, root, entradas):
        return [e for e in entradas if e.get("session") in self.caso.vivas]

    def _fallback_session_id(self, db_path, entry):
        if entry.get("lectura_rota"):
            raise RuntimeError("lectura rota")
        con = sqlite3.connect(db_path or self.caso.db)
        try:
            filas = con.execute("select id from session_v2 where title = ?",
                                (entry.get("title"),)).fetchall()
        finally:
            con.close()
        if len(filas) > 1:
            raise ValueError("más de una sesión")
        return filas[0][0] if filas else None

    def _reconcile_claims(self, root, db_path=None):
        adapter._reconcile_claims(root, db_path or self.caso.db)

    def lanzar(self, pedido):
        self.caso.lanzamientos.append(pedido["titulo"])
        if self.caso.sesion_al_lanzar:
            sid = self.caso.sesion_al_lanzar
            con = sqlite3.connect(self.caso.db)
            try:
                con.execute("insert into session_v2 values (?, ?, 2, 1)",
                            (sid, pedido["titulo"]))
                con.commit()
            finally:
                con.close()
            pedido["al_observar"](sid)


class SinInciiertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        self.qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(self.qdir)
        Path(self.root, "PM-urgencias.md").write_text("# PM-urgencias\n")
        self.db = os.path.join(self.tmp.name, "opencode.db")
        con = sqlite3.connect(self.db)
        con.executescript(
            "create table session_v2 (id text, title text, time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        con.commit()
        con.close()
        self.prompt = os.path.join(self.tmp.name, "prompt.md")
        Path(self.prompt).write_text("TO: dev T-1\nhola\n")
        self.vivas = set()
        self.lanzamientos = []
        self.sesion_al_lanzar = None
        self.puede = True
        self.puerto = _Puerto(self)
        self.ahora = int(time.time())
        self.parches = [
            mock.patch.dict(os.environ, {"OPENCODE_DB": self.db}),
            mock.patch.object(lanzar, "_puerto",
                              side_effect=lambda entry, root, **kw: self.puerto),
            mock.patch.object(lanzar, "propio", return_value="opencode"),
            mock.patch.object(lanzar.entrega, "prepare",
                              side_effect=lambda root, entry: {
                                  "directory": self.tmp.name, "branch": "dev/T-1",
                                  "base": "HEAD", "gestion": self.tmp.name}),
            mock.patch.object(lanzar.nucleo, "lane", return_value=""),
            mock.patch.object(lanzar.abrir_pr, "reusar_rama", return_value=None),
            mock.patch.object(lanzar.gestion, "modelo", return_value=None),
            mock.patch.object(lanzar.puerto, "entorno_sin_sesiones", return_value={}),
            mock.patch.object(wake_nucleo, "estado_pedido",
                              side_effect=lambda *a, **kw: "vivo"),
            mock.patch.object(wake_nucleo, "puede_lanzar",
                              side_effect=lambda *a, **kw: (self.puede, None)),
        ]
        try:
            self.parches.append(mock.patch.object(
                _reservas(), "pid_vivo", side_effect=lambda pid: pid in self.vivas))
        except ImportError:  # base sin el módulo nuevo: el caso 1 lo detecta igual
            pass
        for parche in self.parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _claim(self, **campos):
        datos = {"id": "p-1", "ticket": "T-1", "pm": "PM-urgencias",
                 "status": "launching", "launcher_pid": 99999999,
                 "title": "dev T-1 [p-1]", "harness": "opencode",
                 "project": self.tmp.name, "gestion": self.tmp.name,
                 "prompt": self.prompt}
        datos.update(campos)
        ruta = Path(self.qdir, datos["id"] + ".json.claim")
        ruta.write_text(json.dumps(datos), encoding="utf-8")
        return ruta

    def _reconciliar(self):
        with inbox.launch_lock(self.root):
            _reservas()._reconciliar_reservas(self.root, self.db)

    def _mensajes(self):
        return [m.text for m in inbox.messages(self.root, "PM-urgencias")]

    def test_caso1_reservado_sin_sesion_vuelve_a_la_cola_una_sola_vez(self):
        self._claim(fase="reservado")
        self.puede = False  # cupo lleno: el tick reconcilia y no relanza
        self.assertIsNone(lanzar.try_launch_one(self.root, runner=mock.Mock(), db_path=self.db))

        pendientes = list(Path(self.qdir).glob("*.json"))
        self.assertEqual(len(pendientes), 1)
        dato = json.loads(pendientes[0].read_text())
        self.assertEqual((dato["status"], dato["intentos"]), ("pending", 1))
        for clave in ("launcher_pid", "fase", "cli_desde"):
            self.assertNotIn(clave, dato)
        self.assertEqual(wake_nucleo.vivos_en(self.root)[0], 0)
        self.assertEqual(len(self._mensajes()), 1)
        self.assertIn("[aviso] T-1: el lanzador murió en fase reservado sin sesión",
                      self._mensajes()[0])
        self.assertIn("(intento 1)", self._mensajes()[0])

        self.puede = True
        self.sesion_al_lanzar = "ses-nueva"
        lanzar.try_launch_one(self.root, runner=mock.Mock(), db_path=self.db)
        self.assertEqual(self.lanzamientos, ["dev T-1 [p-1] #1"])
        self.assertEqual(len(self._mensajes()), 1)  # idempotente

    def test_caso2_cli_dentro_y_fuera_del_margen(self):
        reservas = _reservas()
        with mock.patch.object(reservas, "time", mock.Mock(time=lambda: self.ahora)):
            self._claim(fase="cli", cli_desde=self.ahora)
            self._reconciliar()
            self.assertEqual(len(list(Path(self.qdir).glob("*.json"))), 0)
            self.assertEqual(json.loads(next(Path(self.qdir).glob("*.claim")).read_text())["status"],
                             "uncertain")
        Path(self.qdir, "p-1.json.claim").unlink()
        with mock.patch.object(reservas, "time", mock.Mock(time=lambda: self.ahora)):
            self._claim(fase="cli", cli_desde=self.ahora - 301)
            self._reconciliar()
            (pendiente,) = Path(self.qdir).glob("*.json")
            self.assertEqual(json.loads(pendiente.read_text())["intentos"], 1)

    def test_caso3_sesion_con_titulo_exacto_se_registra(self):
        con = sqlite3.connect(self.db)
        try:
            con.execute("insert into session_v2 values ('ses-tardia', 'dev T-1 [p-1]', 2, 1)")
            con.commit()
        finally:
            con.close()
        self._claim(fase="cli", cli_desde=self.ahora)
        self._reconciliar()
        self.assertEqual([e["session"] for e in inbox.launch_records(self.root)], ["ses-tardia"])
        self.assertEqual(list(Path(self.qdir).glob("*.claim")), [])

    def test_caso4_tope_intentos_dos_queda_incierto_con_bloqueo(self):
        self._claim(fase="preparado", intentos=2)
        self._reconciliar()
        claim = next(Path(self.qdir).glob("*.claim"))
        self.assertEqual(json.loads(claim.read_text())["status"], "uncertain")
        mensajes = self._mensajes()
        self.assertEqual(len(mensajes), 1)
        self.assertIn("[bloqueo]", mensajes[0])
        self.assertIn("fase preparado", mensajes[0])

    def test_caso5_puerto_sin_lectura_falla_cerrado(self):
        self._claim(fase="reservado", lectura_rota=True)
        self._reconciliar()
        claim = next(Path(self.qdir).glob("*.claim"))
        self.assertEqual(json.loads(claim.read_text())["status"], "uncertain")
        self.assertEqual(list(Path(self.qdir).glob("*.json")), [])
        sin_metodo = mock.Mock(spec=[])  # sin `_fallback_session_id`
        with mock.patch.object(lanzar, "_puerto", return_value=sin_metodo):
            self._reconciliar()
        self.assertEqual(list(Path(self.qdir).glob("*.json")), [])

    def test_caso6_titulo_del_intento_n(self):
        reservas = _reservas()
        self.assertEqual(reservas._titulo({"ticket": "T-1", "id": "p-1"}), "dev T-1 [p-1]")
        self.assertEqual(reservas._titulo({"ticket": "T-1", "id": "p-1", "intentos": 1}),
                         "dev T-1 [p-1] #1")

    def test_caso7_adapter_sin_politica_de_estado(self):
        fuente = (ADAPTER / "launcher/launch.py").read_text(encoding="utf-8")
        self.assertNotIn('status="uncertain"', fuente)
        self.assertNotIn('"launching"', fuente)


if __name__ == "__main__":
    unittest.main()
