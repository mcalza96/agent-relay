#!/usr/bin/env python3
"""LANZAR-LOG-ARCHIVA: el log vivo suelta las líneas terminales viejas.

Candado rojo-sin-fix sobre una gestión de prueba:

1. `--dry-run` lista lo que movería sin mover nada.
2. Tras archivar, los pedidos vivos siguen visibles y los terminales viejos
   salen del log (`launch_records` conserva recientes/vivos/rotas).
3. El lector único (`historial_lanzamientos`) devuelve el historial completo:
   vivo + archivo nuevo (`log-AAAA-MM`) + legacy (`archivo/*/log`).
4. Respaldo previo verificable: byte a byte igual al vivo previo; si no calza,
   no se mueve nada.
5. Idempotencia: la segunda pasada no mueve nada ni duplica el archivo.

Mover, nunca borrar: sin id, sin sello o rota, la línea se queda viva.
"""
from __future__ import annotations

import datetime
import json
import os
import unittest

import board.archive as archivar  # noqa: E402
import core.records as registros  # noqa: E402

import tempfile
from pathlib import Path

NOW = datetime.datetime(2026, 11, 26, 12, 0).astimezone()
MES = "2026-11"
VIEJO = "2026-11-16T12:00:00-03:00"
RECIENTE = "2026-11-26T11:00:00-03:00"


class LanzarLogArchivaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = str(Path(self.tmp.name) / "repo")
        self.qdir = Path(self.tmp.name) / "repo" / "inbox" / ".lanzar"
        self.qdir.mkdir(parents=True)
        self._linea("T1", VIEJO, recibo="closed")                       # terminal vieja, recibo vivo
        self._linea("T2", VIEJO, recibo="closed", recibo_archivo=True)  # terminal vieja, recibo archivado
        self._linea("T3", VIEJO, descartado=True)                       # terminal vieja, .json.discarded
        self._linea("T4", VIEJO, recibo="delivered")                    # vieja pero viva: se queda
        self._linea("T5", VIEJO)                                        # vieja sin recibo: se queda
        self._linea("T6", RECIENTE, recibo="closed")                    # terminal reciente: se queda
        self._linea("T7", None)                                         # sin sello: se queda
        with open(self.qdir / "log", "a", encoding="utf-8") as f:
            f.write("{no es json}\n")
            f.write(json.dumps({"ticket": "X", "ts": VIEJO}) + "\n")

    def _linea(self, pid, ts, recibo=None, recibo_archivo=False, descartado=False):
        datos = {"id": pid, "ticket": pid, "ts": ts} if ts else {"id": pid, "ticket": pid}
        with open(self.qdir / "log", "a", encoding="utf-8") as f:
            f.write(json.dumps(datos) + "\n")
        if recibo:
            cuerpo = json.dumps({"id": pid, "ticket": pid, "status": recibo})
            if recibo_archivo:
                destino = self.qdir / "archivo" / MES
                destino.mkdir(parents=True, exist_ok=True)
                (destino / f"{pid}.delivery").write_text(cuerpo, encoding="utf-8")
            else:
                (self.qdir / f"{pid}.delivery").write_text(cuerpo, encoding="utf-8")
        if descartado:
            (self.qdir / f"{pid}.json.discarded").write_text(
                json.dumps({"id": pid, "status": "discarded"}), encoding="utf-8")

    def _vivo(self):
        return (self.qdir / "log").read_text(encoding="utf-8")

    def test_dry_run_lista_sin_mover(self):
        antes = self._vivo()
        hechos = archivar.lanzar_log(self.repo, NOW, True)
        self.assertEqual(len(hechos), 1)
        self.assertIn("dry-run", hechos[0])
        self.assertIn("3", hechos[0])
        self.assertEqual(self._vivo(), antes)
        self.assertEqual(sorted(p.name for p in (self.qdir / "archivo").glob("log-*")
                                if p.is_file()), [])

    def test_vivos_visibles_y_terminales_viejos_fuera(self):
        hechos = archivar.archive(self.repo, NOW)
        self.assertTrue(any(".lanzar/log" in h and "dry-run" not in h for h in hechos), hechos)
        vivo = self._vivo()
        for pid in ("T4", "T5", "T6", "T7"):
            self.assertIn(pid, vivo)
        for pid in ("T1", "T2", "T3"):
            self.assertNotIn(f'"id": "{pid}"', vivo)
        self.assertIn("{no es json}", vivo)  # la rota se queda viva
        archivo = (self.qdir / "archivo" / f"log-{MES}").read_text(encoding="utf-8")
        for pid in ("T1", "T2", "T3"):
            self.assertIn(f'"id": "{pid}"', archivo)
        vivos = {e.get("id") for e in registros.launch_records(str(self.qdir.parent))}
        self.assertTrue({"T4", "T5", "T6", "T7"} <= vivos)
        self.assertTrue({"T1", "T2", "T3"}.isdisjoint(vivos))

    def test_lector_unico_devuelve_historial_completo(self):
        legado = self.qdir / "archivo" / MES
        legado.mkdir(parents=True, exist_ok=True)
        with open(legado / "log", "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": "T0", "ticket": "T0", "ts": "2026-11-01T00:00:00-03:00"}) + "\n")
        archivar.lanzar_log(self.repo, NOW, False)
        historial = {e.get("id") for e in
                     registros.historial_lanzamientos(str(self.qdir.parent))}
        self.assertTrue({"T0", "T1", "T2", "T3", "T4", "T5", "T6", "T7"} <= historial)
        vivos = {e.get("id") for e in registros.launch_records(str(self.qdir.parent))}
        self.assertNotIn("T0", vivos)
        self.assertNotIn("T1", vivos)

    def test_respaldo_previo_verificable(self):
        antes = (self.qdir / "log").read_bytes()
        archivar.lanzar_log(self.repo, NOW, False)
        respaldos = sorted((self.qdir / "archivo").glob("log-respaldo-*"))
        self.assertEqual(len(respaldos), 1)
        self.assertEqual(respaldos[0].read_bytes(), antes)

    def test_idempotencia(self):
        archivar.lanzar_log(self.repo, NOW, False)
        archivo = self.qdir / "archivo" / f"log-{MES}"
        contenido = archivo.read_bytes()
        vivo = self._vivo()
        self.assertEqual(archivar.lanzar_log(self.repo, NOW, False), [])
        self.assertEqual(archivo.read_bytes(), contenido)
        self.assertEqual(self._vivo(), vivo)
        self.assertEqual(len(list((self.qdir / "archivo").glob("log-respaldo-*"))), 1)


if __name__ == "__main__":
    unittest.main()
