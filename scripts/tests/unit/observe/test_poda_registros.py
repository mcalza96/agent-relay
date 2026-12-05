#!/usr/bin/env python3
"""PODA-REGISTROS: los jsonl `append` rotan por mes sin cortar ventanas.

Candido rojo-sin-fix sobre una gestion de prueba con reloj inyectado:

1. Un registro que cruza de mes se reparte entre dos archivos mensuales segun
   el sello de CADA linea. Las ventanas `1h` y `hoy` de `pulso`, el `Cursor`
   ya abierto y uno nuevo con la misma ventana entregan lo mismo antes y
   despues de la poda.
2. Lineas vivas + archivadas = lineas originales, sin deduplicar.

`gate-cola` y `aprobaciones` no traen un campo `ts` literal: sus sellos son
`encolado_ts` y `fecha`, los que declara el catalogo de `registros.py`.
"""
from __future__ import annotations

import collections
import datetime
import json
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path

HERE = Path(__file__).resolve().parents[2]
SCRIPTS = HERE.parent

import board.archive as archivar  # noqa: E402
import observe.pulse as pulso  # noqa: E402
import core.records as registros  # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 10, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
VIEJO_OCT = "2026-10-31T23:40:00-03:00"
VIEJO_NOV = "2026-11-01T00:20:00-03:00"


class PodaRegistrosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gr = Path(self.tmp.name) / "gestion"
        (self.gr / "inbox" / ".lanzar").mkdir(parents=True)
        (self.gr / ".sesiones").mkdir()
        self.ts = AHORA.timestamp()

    def iso(self, minutos):
        return datetime.datetime.fromtimestamp(
            self.ts - minutos * 60, AHORA.tzinfo).isoformat()

    def escribir(self, nombre, filas):
        path = Path(registros.ruta(str(self.gr), nombre))
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            "".join(json.dumps(f, ensure_ascii=False) + "\n" for f in filas),
            encoding="utf-8")
        return path

    def construir(self):
        # Dos lineas viejas cruzan de mes; una fila de ancla de ayer cubre
        # «hoy» y dos dentro de la hora alimentan la ventana de `1h`.
        self.gates = self.escribir("gates", [
            {"inicio": VIEJO_OCT, "etapa": "entrega", "ticket": "VIE-OCT",
             "resultado": "ok"},
            {"inicio": VIEJO_NOV, "etapa": "entrega", "ticket": "VIE-NOV",
             "resultado": "ok"},
            {"inicio": self.iso(970), "etapa": "fusionado",
             "resultado": "ok-incremental"},
            {"inicio": self.iso(30), "etapa": "entrega", "ticket": "HACE-30",
             "resultado": "ok"},
            {"inicio": self.iso(10), "etapa": "entrega", "ticket": "HACE-10",
             "resultado": "ok"},
        ])
        self.cola = self.escribir("gate-cola", [
            {"id": "G-VIE-OCT", "encolado_ts": registros.epoch(VIEJO_OCT),
             "estado": "terminal"},
            {"id": "G-VIE-NOV", "encolado_ts": registros.epoch(VIEJO_NOV),
             "estado": "terminal"},
            {"id": "G-HOY", "encolado_ts": self.ts - 600, "estado": "encolado"},
        ])
        self.aprob = self.escribir("aprobaciones", [
            {"pr": 1, "sha": "a", "por": "po", "fecha": VIEJO_OCT},
            {"pr": 2, "sha": "b", "por": "tecnica", "fecha": VIEJO_NOV},
            {"pr": 3, "sha": "c", "por": "po", "fecha": self.iso(5)},
        ])
        self.originales = {
            p: collections.Counter(p.read_text(encoding="utf-8").splitlines())
            for p in (self.gates, self.cola, self.aprob)}

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ventanas_y_cursor_invariantes_y_lineas_conservadas(self):
        self.construir()
        antes = pulso.Pulso(str(self.gr), ahora=AHORA).foto()["ventanas"]
        cursor = registros.Cursor(str(self.gr), "gates", desde=self.ts - 86400)
        entregados_antes = cursor.leer().eventos
        ultimo_antes = cursor.ultimo_t
        self.assertTrue(entregados_antes)

        hechos = archivar.archive(str(self.gr), AHORA)
        self.assertIn("gates: 2 líneas a archivo/", hechos)

        despues = pulso.Pulso(str(self.gr), ahora=AHORA).foto()["ventanas"]
        self.assertEqual(despues, antes)
        # El lector que ya estaba abierto no reentrega nada y no retrocede.
        self.assertEqual(cursor.leer().eventos, [])
        self.assertEqual(cursor.ultimo_t, ultimo_antes)
        # Uno nuevo, con la misma ventana, ve exactamente lo que vio el viejo.
        fresco = registros.Cursor(str(self.gr), "gates", desde=self.ts - 86400)
        self.assertEqual(fresco.leer().eventos, entregados_antes)

        # Ninguna linea se pierde: vivo + archivado = original.
        for vivo, nombre in ((self.gates, "gates"), (self.cola, "gate-cola"),
                             (self.aprob, "aprobaciones")):
            vivas = collections.Counter(
                vivo.read_text(encoding="utf-8").splitlines())
            archivadas = collections.Counter(
                linea
                for p in sorted(self.gr.rglob(f"{nombre}-*.jsonl"))
                for linea in p.read_text(encoding="utf-8").splitlines())
            self.assertEqual(vivas + archivadas, self.originales[vivo], nombre)

    def test_mes_sale_del_sello_de_cada_linea_no_del_calendario(self):
        self.construir()
        archivar.archive(str(self.gr), AHORA)
        archivo = self.gr / ".sesiones" / "archivo"
        self.assertEqual(
            sorted(p.name for p in archivo.glob("*.jsonl")),
            ["aprobaciones-2026-10.jsonl", "aprobaciones-2026-11.jsonl",
             "gate-cola-2026-10.jsonl", "gate-cola-2026-11.jsonl",
             "gates-2026-10.jsonl", "gates-2026-11.jsonl"])
        self.assertIn("VIE-OCT",
                      (archivo / "gates-2026-10.jsonl").read_text(encoding="utf-8"))
        self.assertIn("VIE-NOV",
                      (archivo / "gates-2026-11.jsonl").read_text(encoding="utf-8"))
        self.assertIn("G-VIE-OCT",
                      (archivo / "gate-cola-2026-10.jsonl").read_text(encoding="utf-8"))
        self.assertIn('"sha": "b"',
                      (archivo / "aprobaciones-2026-11.jsonl").read_text(encoding="utf-8"))
        # Las recientes siguen en el vivo, en el mismo archivo.
        for vivo, reciente in ((self.gates, "HACE-30"), (self.cola, "G-HOY"),
                               (self.aprob, '"sha": "c"')):
            self.assertIn(reciente, vivo.read_text(encoding="utf-8"))

    def test_dry_run_no_toca_y_segunda_pasada_no_repite(self):
        self.construir()
        antes = {p: p.read_bytes() for p in (self.gates, self.cola, self.aprob)}
        esperado = ["gates: 2 líneas a archivo/",
                    "gate-cola: 2 líneas a archivo/",
                    "aprobaciones: 2 líneas a archivo/"]
        self.assertEqual(archivar.archive(str(self.gr), AHORA, dry=True), esperado)
        self.assertEqual({p: p.read_bytes() for p in antes}, antes)
        self.assertFalse((self.gr / ".sesiones" / "archivo").exists())

        self.assertEqual(archivar.archive(str(self.gr), AHORA), esperado)
        self.assertNotIn("archivo/", "".join(archivar.archive(str(self.gr), AHORA)))

    def test_wakes_sigue_rotando_con_el_mismo_nombre_y_retencion(self):
        log = self.gr / "inbox" / ".wakes.log"
        log.write_text(
            "2026-10-31 23:40 -0300 PM-x woke ses_old for M-1\n"
            "2026-11-26 10:00 -0300 PM-x woke ses_new for M-2\n",
            encoding="utf-8")
        self.assertEqual(
            archivar.wakes(str(self.gr / "inbox"), AHORA, False),
            [".wakes.log: 1 líneas a inbox/archivo/"])
        self.assertIn("M-1",
                      (self.gr / "inbox" / "archivo" / "wakes-2026-10.log").read_text(encoding="utf-8"))
        self.assertEqual(log.read_text(encoding="utf-8"),
                         "2026-11-26 10:00 -0300 PM-x woke ses_new for M-2\n")


if __name__ == "__main__":
    unittest.main()
