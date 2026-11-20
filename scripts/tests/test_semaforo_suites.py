"""Candado QTEST-6 paso 7: tope de 3 suites completas con un solo punto de entrada.

(a) `TOPE_SUITES` vive solo en `suite_semaforo`; (b) el guard (gate o suite
lanzada a mano) pasa por el mismo semaforo; (c) `gates.jsonl` trae `espera_s`
separada de `duracion_s`. Todo simulado, sin quemar minutos: el reloj del
semaforo es `time.monotonic` real pero las esperas son de fracciones de
segundo (3 cupos + hilos, no suites de minutos).
"""
import json
import os
import sys
import tempfile
import threading
import time
import unittest
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import suite_semaforo as sem  # noqa: E402
import dev_worktree as dw  # noqa: E402

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402


class SemaforoPuroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self._dir = patch.dict(os.environ, {sem.DIR_ENV: str(Path(self.tmp.name) / "sem")})
        self._dir.start()
        self.addCleanup(self._dir.stop)
        self.addCleanup(self.tmp.cleanup)
        self.addCleanup(lambda: os.environ.pop(sem.SLOT_ENV, None))

    def test_tope_en_un_solo_lugar_tres_cupos(self):
        self.assertEqual(sem.TOPE_SUITES, 3)
        self.assertFalse(hasattr(dw, "TOPE_SUITES"))

    def test_es_suite_completa_solo_discover_sin_filtro(self):
        self.assertTrue(sem.es_suite_completa(["unittest", "discover", "-s", "scripts/tests"]))
        self.assertFalse(sem.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests", "-p", "test_x.py"]))
        self.assertFalse(sem.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests", "-k", "rapido"]))
        self.assertFalse(sem.es_suite_completa(["unittest", "test_x.Test.y"]))

    def test_tres_cupos_y_el_cuarto_espera(self):
        tomados = [sem.intentar() for _ in range(sem.TOPE_SUITES)]
        self.assertEqual(sorted(tomados), [0, 1, 2])
        self.assertIsNone(sem.intentar(), "con 3 cupos tomados no hay cuarto")
        listo = threading.Event()
        obtenido = {}

        def cuarto():
            obtenido["slot"], obtenido["espera"] = sem.adquirir()
            listo.set()

        hilo = threading.Thread(target=cuarto, daemon=True)
        hilo.start()
        self.assertFalse(listo.wait(0.3), "el 4. tomo cupo con 3 ocupados")
        sem.liberar(tomados[0])
        self.assertTrue(listo.wait(10), "el 4. no avanzo al liberarse un cupo")
        hilo.join(timeout=10)
        self.assertEqual(obtenido["slot"], tomados[0])
        self.assertGreaterEqual(obtenido["espera"], 0.2)
        for indice in tomados[1:] + [obtenido["slot"]]:
            sem.liberar(indice)

    def test_cupo_heredado_no_pide_otro(self):
        with patch.dict(os.environ, {sem.SLOT_ENV: "1"}):
            with sem.con_cupo() as espera:
                self.assertEqual(espera, 0.0)
        self.assertFalse(list(Path(self.tmp.name).glob("sem/cupo-*")))

    def test_cupo_huerfano_se_recupera(self):
        huerfano = Path(self.tmp.name) / "sem" / "cupo-0"
        huerfano.mkdir(parents=True)
        (huerfano / "pid").write_text("999999999")
        self.assertEqual(sem.intentar(), 0)
        sem.liberar(0)

    def test_con_cupo_publica_y_suelta(self):
        with sem.con_cupo() as espera:
            self.assertGreaterEqual(espera, 0.0)
            self.assertEqual(os.environ.get(sem.SLOT_ENV), "0")
        self.assertNotIn(sem.SLOT_ENV, os.environ)
        self.assertFalse(list(Path(self.tmp.name).glob("sem/cupo-*")))


@salta_en_rapido
class SemaforoGateTest(DevWorktreeFixture, unittest.TestCase):
    def test_gate_deja_espera_y_duracion_separadas(self):
        with patch.dict(os.environ, {sem.DIR_ENV: str(self.base / "sem")}):
            e = self.launch()
            sha = self.commit(e)
            self.assertEqual(dw.gate(str(self.project), sha, ticket="T-1", pr=7), sha)
            filas = [json.loads(linea) for linea in
                     (self.root.parent / ".sesiones" / "gates.jsonl").read_text().splitlines()
                     if linea.strip()]
            self.assertEqual(len(filas), 1)
            fila = filas[0]
            self.assertEqual(fila["resultado"], "ok")
            self.assertIsInstance(fila["espera_s"], float)
            self.assertIsInstance(fila["duracion_s"], int)
            self.assertGreaterEqual(fila["espera_s"], 0.0)
            self.assertGreaterEqual(fila["duracion_s"], 0)
            self.assertNotIn(sem.SLOT_ENV, os.environ)


if __name__ == "__main__":
    unittest.main()
