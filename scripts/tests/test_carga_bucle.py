"""Candados CARGA-BUCLE: una fila de carga por minuto y cola sin auto-patada.

- N invocaciones en el mismo minuto (reloj inyectado) escriben 1 fila, no N;
- el minuto siguiente escribe otra (la marca no congela la serie);
- el watcher de la raíz no patea al lanzador: solo el de la cola (*.json).
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import carga  # noqa: E402

INBOX_JS = os.path.join(HERE, "../../adapters/opencode/inbox.js")
RELOJ = 1_800_000_000_000.0  # ms: un minuto fijo, inyectado


class BucleTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        reloj = mock.patch.object(carga.costo_fondo, "ahora_ms", return_value=RELOJ)
        reloj.start()
        self.addCleanup(reloj.stop)

    def _filas(self):
        path = carga.ruta(self.root)
        if not os.path.exists(path):
            return []
        with open(path, encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]

    def test_n_invocaciones_mismo_minuto_escriben_una_fila(self):
        with mock.patch.object(carga, "muestrear", return_value={"ts": "x", "buzon": self.root}):
            for _ in range(12):
                carga.registrar(self.root)
        self.assertEqual(len(self._filas()), 1)

    def test_minuto_siguiente_escribe_otra_fila(self):
        with mock.patch.object(carga, "muestrear", return_value={"ts": "x", "buzon": self.root}):
            carga.registrar(self.root)
            with mock.patch.object(carga.costo_fondo, "ahora_ms", return_value=RELOJ + 60_000):
                carga.registrar(self.root)
        self.assertEqual(len(self._filas()), 2)

    def test_marca_es_del_propio_registro(self):
        with mock.patch.object(carga, "muestrear", return_value={"ts": "x", "buzon": self.root}):
            carga.registrar(self.root)
        with open(carga._marca(self.root), encoding="utf-8") as f:
            self.assertEqual(f.read().strip(), str(int(RELOJ // 60_000)))


class WatcherTest(unittest.TestCase):
    def test_raiz_no_patea_lanzador_y_cola_si(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            texto = f.read()
        raiz = texto.split("watch(r, (_, file) => {", 1)[1].split("}));", 1)[0]
        self.assertIn("wake(file)", raiz)
        self.assertNotIn("lanzarKick", raiz)
        cola = texto.split("watch(qdir, (_, f) => {", 1)[1].split("}));", 1)[0]
        self.assertIn('endsWith(".json")', cola)
        self.assertIn("lanzarKick", cola)


if __name__ == "__main__":
    unittest.main()
