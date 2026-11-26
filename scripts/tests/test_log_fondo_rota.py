#!/usr/bin/env python3
"""Candado LOG-FONDO-ROTA: `relay-fondo.log` rota sin romper un fd en append.

Sin procesos reales: una casa falsa con `Library/Logs`, las gestiones muertas
inyectadas como raíces, y un descriptor abierto en modo append sobre el vivo.
La rotación copia a `.1` y trunca el mismo inode: el fd viejo sigue cayendo en
el vivo, nunca en la copia.
"""
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import log_fondo_rota  # noqa: E402


class LogFondoRotaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.casa = self.tmp.name
        self.logs = Path(self.casa) / "Library" / "Logs"
        self.logs.mkdir(parents=True)
        self.vivo = self.logs / log_fondo_rota.LOG_FONDO
        self.copia = self.logs / (log_fondo_rota.LOG_FONDO + ".1")
        self.sesiones = Path(self.casa) / "ges" / ".sesiones"
        self.sesiones.mkdir(parents=True)
        self.raices_muertas = [self.logs, self.sesiones]

    def test_rota_con_descriptor_abierto_en_append(self):
        """Candado: sobre el tope, `.1` tiene el previo y el fd viejo escribe en el vivo."""
        previo = b"linea anterior\n" * (log_fondo_rota.TOPE_LOG_FONDO // 15 + 1)
        self.assertGreater(len(previo), log_fondo_rota.TOPE_LOG_FONDO)
        self.vivo.write_bytes(previo)
        with open(self.vivo, "ab") as descriptor_viejo:
            log_fondo_rota.rotar_log_fondo(self.casa, raices_muertas=self.raices_muertas)
            self.assertTrue(self.copia.exists())
            self.assertEqual(self.copia.read_bytes(), previo)
            self.assertLess(self.vivo.stat().st_size, log_fondo_rota.TOPE_LOG_FONDO)
            descriptor_viejo.write(b"escritura tardia\n")
            descriptor_viejo.flush()
        self.assertEqual(self.vivo.read_bytes(), b"escritura tardia\n")
        self.assertEqual(self.copia.read_bytes(), previo)
        self.assertFalse((self.logs / (log_fondo_rota.LOG_FONDO + ".2")).exists())

    def test_bajo_el_tope_no_rota(self):
        self.vivo.write_bytes(b"corto\n")
        self.assertEqual(
            log_fondo_rota.rotar_log_fondo(self.casa, raices_muertas=self.raices_muertas), [])
        self.assertFalse(self.copia.exists())
        self.assertEqual(self.vivo.read_bytes(), b"corto\n")

    def test_logs_muertos_se_mueven_una_sola_vez(self):
        previos = {}
        origenes = ((self.logs, "agent-relay-sweep.log"),
                    (self.sesiones, "gate-worker.log"),
                    (self.sesiones, "post-merge.log"))
        for raiz, nombre in origenes:
            texto = "contenido de " + nombre
            (raiz / nombre).write_text(texto, encoding="utf-8")
            previos[nombre] = texto
        log_fondo_rota.rotar_log_fondo(self.casa, raices_muertas=self.raices_muertas)
        for raiz, nombre in origenes:
            self.assertFalse((raiz / nombre).exists())
            self.assertEqual((raiz / "archivo" / nombre).read_text(encoding="utf-8"),
                             previos[nombre])
        # Mudanza de una sola vez: aunque reaparezca un nombre, no se rehace.
        (self.sesiones / "gate-worker.log").write_text("resucitado", encoding="utf-8")
        log_fondo_rota.rotar_log_fondo(self.casa, raices_muertas=self.raices_muertas)
        self.assertTrue((self.sesiones / "gate-worker.log").exists())
        self.assertEqual(
            (self.sesiones / "archivo" / "gate-worker.log").read_text(encoding="utf-8"),
            previos["gate-worker.log"])


if __name__ == "__main__":
    unittest.main()
