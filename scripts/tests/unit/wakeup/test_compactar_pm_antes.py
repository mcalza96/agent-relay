"""Candados 1–8 de COMPACTAR-PM-ANTES: el núcleo decide, el adapter solo traduce.

Sin opencode real: dobles del puerto, buzón y base SQLite en temporales. Cada
candado lleva el número del ticket; ninguno lanza sesiones ni usa red.
"""
import json
import os
import sqlite3
import sys
import tempfile
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.pending as pendientes  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
import wakeup.sessions as pm_sessions  # noqa: E402
import core.thresholds as umbrales  # noqa: E402

ANCLA = "ANCLA-ESTATICA-COMPACTAR"
TOKENS = {"input": 266, "cache": {"read": 199793, "write": 0}}
ADAPTERS = os.path.normpath(os.path.join(HERE, "..", "..", "adapters"))


class Doble(puerto.Harness):
    """Puerto en memoria con COMPACTAR; `ctx` es el contexto que informa."""

    CAPACIDADES = frozenset({puerto.BASICA, puerto.COMPACTAR})

    def __init__(self, root, ctx=150_000, falla=False, orden=None, capacidades=None):
        super().__init__(root, capacidades)
        self.ctx, self.falla = ctx, falla
        self.compactados, self.enviados = [], []
        self.orden = [] if orden is None else orden

    def encontrar(self, root, buzon):
        return "ses-1"

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.orden.append("enviar")
        self.enviados.append((sid, str(texto)))
        return True

    def contexto(self, sid):
        return self.ctx

    def compactar(self, sid):
        self.orden.append("compactar")
        self.compactados.append(sid)
        if self.falla:
            raise RuntimeError("boom de API")
        return True


class SinCompactar(puerto.Harness):
    """Puerto sin la capacidad: entrega igual, sin primitivas de compactación."""

    CAPACIDADES = frozenset({puerto.BASICA})

    def __init__(self, root, capacidades=None):
        super().__init__(root, capacidades)
        self.enviados = []

    def encontrar(self, root, buzon):
        return "ses-1"

    def estado(self, sid):
        return {"estado": "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, str(texto)))
        return True


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        for parche in (
            mock.patch.object(despertar, "_texto_ancla", return_value=ANCLA),
            mock.patch.object(pendientes, "pendientes_bloque", return_value=""),
            mock.patch.object(despertar, "esperar_arranque", return_value=True),
            mock.patch.object(inbox.proyectos, "suelto"),
        ):
            parche.start()
            self.addCleanup(parche.stop)

    def registrar(self, buzon="PM-x", sid="ses-1"):
        with pm_sessions.locked(self.root):
            recs = pm_sessions.registry(self.root)
            recs[buzon] = {"harness": "ficticio", "id": sid}
            pm_sessions.save(self.root, recs)

    def preparar(self, buzon="PM-x"):
        self.registrar(buzon)
        inbox.send(self.root, buzon, "PO", "[encargo] M-1 haz X")

    def crear(self, doble):
        return lambda _harness, _root: doble

    def log(self):
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            return f.read()


class CandadosNucleoTest(Base):
    # 1
    def test_01_compacta_una_vez_antes_de_enviar_y_el_aviso_lleva_ancla(self):
        self.preparar()
        doble = Doble(self.root, ctx=150_000)
        rc, _linea = despertar.despertar(self.root, "PM-x", crear=self.crear(doble))
        self.assertEqual(rc, 0)
        self.assertEqual(doble.compactados, ["ses-1"])
        self.assertEqual(doble.orden, ["compactar", "enviar"])
        self.assertIn(ANCLA, doble.enviados[0][1])
        self.assertIn("compact ses-1 150000", self.log())

    # 2
    def test_02_contexto_bajo_no_compacta(self):
        self.preparar()
        doble = Doble(self.root, ctx=100_000)
        despertar.despertar(self.root, "PM-x", crear=self.crear(doble))
        self.assertEqual(doble.compactados, [])
        self.assertEqual(len(doble.enviados), 1)

    # 3
    def test_03_umbral_del_proyecto_gana_al_default(self):
        with open(os.path.join(self.tmp.name, "umbrales.json"), "w") as f:
            json.dump({"pm_compactar_tokens": 90_000}, f)
        self.assertEqual(umbrales.leer(self.root)["pm_compactar_tokens"], 90_000)
        self.preparar()
        doble = Doble(self.root, ctx=100_000)
        despertar.despertar(self.root, "PM-x", crear=self.crear(doble))
        self.assertEqual(doble.compactados, ["ses-1"])

    # 4
    def test_04_puerto_sin_compactar_entrega_sin_excepcion(self):
        self.preparar()
        doble = SinCompactar(self.root)
        rc, _linea = despertar.despertar(self.root, "PM-x", crear=self.crear(doble))
        self.assertEqual(rc, 0)
        self.assertEqual(len(doble.enviados), 1)

    # 5
    def test_05_buzon_dev_no_compacta_aunque_pase_el_umbral(self):
        self.preparar("dev-X")
        doble = Doble(self.root, ctx=150_000)
        despertar.despertar(self.root, "dev-X", crear=self.crear(doble))
        self.assertEqual(doble.compactados, [])
        self.assertEqual(len(doble.enviados), 1)

    # 6
    def test_06_compactar_lanza_deja_linea_y_entrega_igual(self):
        self.preparar()
        doble = Doble(self.root, ctx=150_000, falla=True)
        rc, _linea = despertar.despertar(self.root, "PM-x", crear=self.crear(doble))
        self.assertEqual(rc, 0)
        self.assertIn("compact-fallo ses-1 150000", self.log())
        self.assertEqual(len(doble.enviados), 1)


class CandadosAdapterTest(Base):
    # 7
    def test_07_contexto_v2_y_detalle_sesion_suman_cache(self):
        ruta = os.path.join(self.tmp.name, "opencode.db")
        db = sqlite3.connect(ruta)
        db.executescript(
            "create table session (id text primary key);"
            "create table message (id text primary key, session_id text not null,"
            " time_created integer not null, time_updated integer not null,"
            " data text not null);"
            "create table part (id text primary key, message_id text not null,"
            " session_id text not null, time_created integer not null,"
            " time_updated integer not null, data text not null);")
        db.execute("insert into session values (?)", ("ses-1",))
        db.execute("insert into message values (?,?,?,?,?)",
                   ("m-1", "ses-1", 1, 2,
                    json.dumps({"role": "assistant", "tokens": TOKENS})))
        db.commit()
        db.close()

        mod = puerto.cargar(ADAPTERS, "opencode")
        self.assertEqual(mod._detalle_mod._contexto(TOKENS), 200_059)
        h = mod.crear(self.root, db_path=ruta)
        self.assertEqual(h.contexto("ses-1"), 200_059)
        self.assertEqual(h.detalle_sesion("ses-1")["turnos"][-1]["contexto"], 200_059)

    # 8
    def test_08_matriz_cuatro_adapters_y_m603_sin_sobrescribir_compactar(self):
        for nombre in ("claude", "codex", "ficticio", "opencode"):
            mod = puerto.cargar(ADAPTERS, nombre)
            matriz = puerto.validar_matriz(mod, nombre)
            esperado = "no-soporta" if nombre in ("claude", "codex") else "verificado"
            self.assertEqual(matriz[puerto.COMPACTAR]["estado"], esperado, nombre)

        opencode = puerto.cargar(ADAPTERS, "opencode")

        class SinCompactarPropio(puerto.Harness):
            CAPACIDADES = opencode.CAPACIDADES

            def contexto(self, sid):
                return 1  # sobrescribe contexto, NO compactar

        matriz = {cap: {"estado": "no-soporta", "motivo": "fuera del candado"}
                  for cap in puerto.CONOCIDAS}
        matriz[puerto.COMPACTAR] = opencode.MATRIZ[puerto.COMPACTAR]
        seguro = types.SimpleNamespace(
            MATRIZ=matriz, CAPACIDADES=opencode.CAPACIDADES,
            crear=lambda root, capacidades=None: SinCompactarPropio(root, capacidades))
        with self.assertRaisesRegex(ValueError, "verificado exige sobrescribir compactar"):
            puerto.validar_matriz(seguro, "opencode-sin-compactar")


if __name__ == "__main__":
    unittest.main()
