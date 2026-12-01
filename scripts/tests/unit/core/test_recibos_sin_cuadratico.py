#!/usr/bin/env python3
"""RECIBOS-SIN-BARRIDO-CUADRATICO: índice por firma barata y vigía sin solape.

Candados de regresión del bug medido el 2026-11-30: `vivos_en` recorría el
archivo una vez por registro (490 × 1239 `stat`). Aquí se prueba que el
recorrido ocurre una sola vez, que un recibo cambiado se ve en la segunda
llamada y que el vigía espera desde el final de cada muestra y avisa una vez.
Todo con dobles y directorios temporales: sin git, sin red y sin procesos.
"""
from __future__ import annotations

import json
import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from core import lecturas as indice  # noqa: E402
from core import records  # noqa: E402
from worktree import state_store  # noqa: E402


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="recibos-lineales-")
        self.addCleanup(tmp.cleanup)
        self.gestion = Path(tmp.name) / "gestion"
        self.root = self.gestion / "inbox"
        self.cola = self.root / ".lanzar"
        (self.cola / "archivo" / "2026-11").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir()
        (self.root / "PM-test.md").write_text("[PM-test]\n", encoding="utf-8")

    def recibo(self, pid, status, *, archivado=False, reemplazar=False):
        base = self.cola / "archivo" / "2026-11" if archivado else self.cola
        ruta = base / f"{pid}.delivery"
        datos = {"id": pid, "ticket": "T", "status": status}
        if reemplazar:
            temporal = ruta.with_suffix(".tmp")
            temporal.write_text(json.dumps(datos), encoding="utf-8")
            os.replace(temporal, ruta)
        else:
            ruta.write_text(json.dumps(datos), encoding="utf-8")
        return ruta

    def contar_recorridos(self):
        """Envuelve el único lector de archivos: cuenta recorridos completos."""
        real, llamadas = records.recibos, []

        def contar(root):
            llamadas.append(root)
            return real(root)

        return mock.patch.object(records, "recibos", side_effect=contar), llamadas


class IndiceBaratoTest(Base):
    def test_una_sola_lectura_con_500_registros_y_1500_archivados(self):
        with (self.cola / "log").open("w", encoding="utf-8") as f:
            for n in range(500):
                f.write(json.dumps({"id": f"p{n}", "ticket": "T"}) + "\n")
        for n in range(1500):
            self.recibo(f"a{n}", "closed", archivado=True)

        parche, llamadas = self.contar_recorridos()
        with parche:
            total, activos = records.vivos_en(
                str(self.root), estado_pedido=lambda entry, root, **kw: "vivo")
        self.assertEqual(len(llamadas), 1)
        self.assertEqual(total, 500)
        self.assertEqual(len(activos), 500)

    def test_registros_terminales_se_descartan_sin_evaluar(self):
        with (self.cola / "log").open("w", encoding="utf-8") as f:
            for n in range(500):
                f.write(json.dumps({"id": f"p{n}", "ticket": "T"}) + "\n")
        for n in range(400):
            self.recibo(f"p{n}", "closed", archivado=True)
        vistos = []

        def evaluar(entry, root, **kw):
            vistos.append(entry["id"])
            return "vivo"

        total, activos = records.vivos_en(str(self.root), estado_pedido=evaluar)
        self.assertEqual(len(vistos), 100)  # los 400 archivados nunca se evalúan
        self.assertEqual([e["id"] for e in activos], [f"p{n}" for n in range(400, 500)])
        self.assertEqual(total, 100)

    def test_recibo_reescrito_en_su_lugar_se_ve_en_la_segunda_llamada(self):
        self.recibo("p-uno", "lanzado")  # escritura en su lugar, sin os.replace
        entrada = {"id": "p-uno", "ticket": "T"}
        self.assertEqual(state_store.estado(str(self.root), entrada), "lanzado")
        self.recibo("p-uno", "delivered")  # cambia el mtime del recibo vivo
        self.assertEqual(state_store.estado(str(self.root), entrada), "entregado")

    def test_recibo_reescrito_con_replace_se_ve_en_la_segunda_llamada(self):
        self.recibo("p-dos", "lanzado", reemplazar=True)
        entrada = {"id": "p-dos", "ticket": "T"}
        self.assertEqual(state_store.estado(str(self.root), entrada), "lanzado")
        self.recibo("p-dos", "delivered", reemplazar=True)
        self.assertEqual(state_store.estado(str(self.root), entrada), "entregado")

    def test_recibo_que_pasa_al_archivo_cambia_la_firma(self):
        ruta = self.recibo("p-tres", "lanzado")
        state_store._recibos_de(str(self.root))
        destino = self.cola / "archivo" / "2026-11" / ruta.name
        os.replace(ruta, destino)
        indice_actual = state_store._recibos_de(str(self.root))
        self.assertEqual(indice_actual["p-tres"][1], str(destino))
        self.assertEqual(indice_actual["p-tres"][0]["status"], "lanzado")


class VigiaTest(Base):
    def _muestreo_lento(self, parar, vueltas=2):
        vistos = []

        def muestrear(gestion):
            vistos.append(gestion)
            if len(vistos) == vueltas:
                parar.set()
        return muestrear, vistos

    def test_duracion_y_lenta_en_la_metrica_sin_correo(self):
        parar = threading.Event()
        muestrear, vistos = self._muestreo_lento(parar)
        enviados = []
        vigia = getattr(gate_cola, "_vigia", None)
        self.assertIsNotNone(vigia)  # en la base falla por aserción, no por AttributeError
        with mock.patch.object(gate_cola.time, "monotonic", side_effect=[0, 3, 0, 3]), \
             mock.patch.object(gate_cola.ruteo, "enviar",
                               side_effect=lambda *a, **kw: enviados.append((a, kw))):
            vigia(str(self.gestion), 0.001, parar, muestrear)
        filas = [json.loads(linea) for linea in
                 (self.gestion / ".sesiones" / "vigia.jsonl").read_text(encoding="utf-8").splitlines()]
        self.assertEqual(len(vistos), 2)
        self.assertEqual([f["duracion_s"] for f in filas], [3.0, 3.0])
        self.assertEqual(enviados, [])  # pasada lenta (>2 s) sin aviso al PO
        self.assertEqual([f["lenta"] for f in filas], [True, True])

    def test_espera_despues_de_cada_muestra_sin_solape(self):
        eventos = []

        class Parar:
            def wait(self, intervalo):
                eventos.append(("wait", intervalo))
                return len([e for e in eventos if e[0] == "wait"]) == 3

        muestrear = lambda gestion: eventos.append(("muestra", gestion))
        vigia = getattr(gate_cola, "_vigia", None)
        self.assertIsNotNone(vigia)  # en la base falla por aserción, no por AttributeError
        with mock.patch.object(gate_cola.time, "monotonic", side_effect=[0, 0, 0, 0]), \
             mock.patch.object(gate_cola.ruteo, "enviar"):
            vigia(str(self.gestion), 0.25, Parar(), muestrear)
        self.assertEqual([e[0] for e in eventos], ["wait", "muestra", "wait", "muestra", "wait"])
        self.assertEqual([e[1] for e in eventos if e[0] == "wait"], [0.25, 0.25, 0.25])

    def test_muestra_fallida_no_rompe_el_vigia(self):
        parar, vistos = threading.Event(), []

        def roto(gestion):
            vistos.append(gestion)
            if len(vistos) == 2:
                parar.set()
            raise RuntimeError("muestreo roto")

        vigia = getattr(gate_cola, "_vigia", None)
        self.assertIsNotNone(vigia)  # en la base falla por aserción, no por AttributeError
        with mock.patch.object(gate_cola.time, "monotonic", side_effect=[0, 0, 0, 0]), \
             mock.patch.object(gate_cola.ruteo, "enviar"):
            vigia(str(self.gestion), 0.001, parar, roto)
        self.assertEqual(len(vistos), 2)
        self.assertFalse((self.gestion / ".sesiones" / "vigia.jsonl").exists())


if __name__ == "__main__":
    unittest.main()
