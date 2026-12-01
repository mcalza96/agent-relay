"""CONSUMIDOR-REVIVE: la primitiva relanza con pendiente y suelta antes de relanzar.

Sin procesos ni relojes: `asegurar` corre con `popen` doble, la vida y el corte
se inyectan, y el reloj del arriendo es un número fijo. Cada caso falla en la
base: allí `correr` no acepta el pendiente ni la liberación del arriendo ajeno.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.consumer as consumidor  # noqa: E402
import core.config as gestion  # noqa: E402


class ReviveTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.raiz = os.path.join(tmp.name, "inbox")
        os.makedirs(self.raiz)
        self.log = os.path.join(self.raiz, "cons.log")
        self.relanzados = []
        self.lanzados = []

    def doble_popen(self, *argv, **kw):
        self.lanzados.append((argv, kw))

    def correr(self, trabajar, **kw):
        opciones = dict(relanzar=lambda: self.relanzados.append(1), log=self.log)
        opciones.update(kw)
        with mock.patch.object(gestion, "en_suite", return_value=True):
            return consumidor.correr("probador", self.raiz, trabajar, **opciones)

    def test_sin_avance_con_pendiente_y_sin_evento_relanza_una_vez(self):
        self.correr(lambda: False, pendiente=lambda: True)

        self.assertEqual(len(self.relanzados), 1)
        self.assertIn("relanza 0→0", Path(self.log).read_text())

    def test_sin_avance_sin_pendiente_no_relanza_ni_gira(self):
        self.correr(lambda: False, pendiente=lambda: False)

        self.assertEqual(self.relanzados, [])
        self.assertNotIn("relanza", Path(self.log).read_text())

    def test_tope_con_evento_y_pendiente_no_descarta_el_evento(self):
        # Tres vueltas sin avance agotan el `tope` de hoy.
        for _ in range(3):
            self.correr(lambda: False)

        def con_evento():
            gen = Path(consumidor.ruta(self.raiz, "probador", "gen"))
            gen.write_text(str(int(gen.read_text() or 0) + 1))
            return False

        self.correr(con_evento, pendiente=lambda: True)
        self.assertEqual(len(self.relanzados), 1)

        # Sin pendiente declarado, el mismo evento cae en `tope` como siempre.
        self.correr(con_evento)
        self.assertEqual(len(self.relanzados), 1)
        self.assertIn("tope", Path(self.log).read_text())

    def test_arriendo_propio_se_suelta_antes_de_relanzar(self):
        candado = os.path.join(self.raiz, ".lanzar", "lanzar.lock")
        os.makedirs(os.path.dirname(candado), exist_ok=True)
        fin = 200.0
        plazo = consumidor.ruta_plazo(self.raiz, "lanzar", candado)
        Path(plazo).write_text(json.dumps({"pid": os.getpid(), "inicio": 100.0, "fin": fin}))

        def soltar_plazo():
            consumidor.borrar_plazo("lanzar", self.raiz, os.getpid(), fin,
                                    ruta_candado=candado)

        def relanzar():
            # El evento propio ve el arriendo ya libre: `lanza`, no `ocupado`.
            with mock.patch.object(gestion, "en_suite", return_value=False):
                consumidor.asegurar("lanzar", self.raiz, ["cmd"], log=self.log,
                                    popen=self.doble_popen, ruta_candado=candado,
                                    ahora=150.0, es_vivo=lambda pid: True)

        opciones = dict(relanzar=relanzar, ruta_candado=candado, log=self.log,
                        soltar_plazo=soltar_plazo, pendiente=lambda: True)
        with mock.patch.object(gestion, "en_suite", return_value=True):
            consumidor.correr("lanzar", self.raiz, lambda: False, **opciones)

        self.assertEqual(len(self.lanzados), 1)
        texto = Path(self.log).read_text()
        self.assertIn("lanza g=", texto)
        self.assertNotIn("ocupado", texto)
        self.assertFalse(os.path.exists(plazo))


if __name__ == "__main__":
    unittest.main()
