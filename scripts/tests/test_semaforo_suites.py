"""Candado QTEST-6 paso 7: tope de 3 suites completas con un solo punto de entrada.

(a) `TOPE_SUITES` vive solo en `suite_semaforo`; (b) el guard (gate o suite
lanzada a mano) pasa por el mismo semaforo; (c) `gates.jsonl` trae `espera_s`
separada de `duracion_s`. Todo simulado, sin quemar minutos: el reloj del
semaforo es `time.monotonic` real pero las esperas son de fracciones de
segundo (3 cupos + hilos, no suites de minutos).

P7-R2 (anidacion): el cupo no viaja en el entorno global. La hija del gate
solo hereda cuando el gate lo pasa explicitamente (`SLOT_ENV` + `HIJO_ENV`,
marca de un solo uso que el guard consume); cualquier otra suite anidada
cuenta su propio cupo aunque el entorno traiga `SLOT_ENV` espurio (era el
rojo del gate real sobre la linea: `registrar-pr` corria la suite con el
slot del padre ya puesto).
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
from dw import gate as dw_gate  # noqa: E402
import dev_worktree as dw  # noqa: E402 -- hasattr sobre el CLI delgado

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402


class SemaforoPuroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self._dir = patch.dict(os.environ, {sem.DIR_ENV: str(Path(self.tmp.name) / "sem")})
        self._dir.start()
        self.addCleanup(self._dir.stop)
        self.addCleanup(self.tmp.cleanup)
        # Foto del entorno: lo que cada test cambie (incluido un SLOT/HIJO
        # espurio externo) se restaura al salir, sin borrar variables ajenas.
        self._foto = patch.dict(os.environ)
        self._foto.start()
        self.addCleanup(self._foto.stop)

    def test_tope_en_un_solo_lugar_tres_cupos(self):
        self.assertEqual(sem.TOPE_SUITES, 2)
        self.assertFalse(hasattr(dw, "TOPE_SUITES"))

    def test_es_suite_completa_solo_discover_sin_filtro(self):
        self.assertTrue(sem.es_suite_completa(["unittest", "discover", "-s", "scripts/tests"]))
        self.assertFalse(sem.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests", "-p", "test_x.py"]))
        self.assertFalse(sem.es_suite_completa(
            ["unittest", "discover", "-s", "scripts/tests", "-k", "rapido"]))
        self.assertFalse(sem.es_suite_completa(["unittest", "test_x.Test.y"]))

    def test_dos_cupos_y_el_tercero_espera(self):
        tomados = [sem.intentar() for _ in range(sem.TOPE_SUITES)]
        self.assertEqual(sorted(tomados), list(range(sem.TOPE_SUITES)))
        self.assertIsNone(sem.intentar(), "con los cupos tomados no hay otro")
        listo = threading.Event()
        obtenido = {}

        def tercero():
            obtenido["slot"], obtenido["espera"] = sem.adquirir()
            listo.set()

        hilo = threading.Thread(target=tercero, daemon=True)
        hilo.start()
        self.assertFalse(listo.wait(0.3), "el siguiente tomo cupo con todos ocupados")
        sem.liberar(tomados[0])
        self.assertTrue(listo.wait(10), "el siguiente no avanzo al liberarse un cupo")
        hilo.join(timeout=10)
        self.assertEqual(obtenido["slot"], tomados[0])
        self.assertGreaterEqual(obtenido["espera"], 0.2)
        for indice in tomados[1:] + [obtenido["slot"]]:
            sem.liberar(indice)

    def test_con_cupo_no_publica_y_suelta(self):
        # Hermetico: parte de entorno limpio (el caso espurio lo cubre el
        # test siguiente); con_cupo no debe publicar nada.
        with patch.dict(os.environ, {sem.DIR_ENV: str(Path(self.tmp.name) / "sem2")}):
            os.environ.pop(sem.SLOT_ENV, None)
            os.environ.pop(sem.HIJO_ENV, None)
            with sem.con_cupo() as espera:
                self.assertGreaterEqual(espera, 0.0)
                self.assertNotIn(sem.SLOT_ENV, os.environ)
                self.assertNotIn(sem.HIJO_ENV, os.environ)
                self.assertEqual(sem.cupo_actual(), 0)
                self.assertTrue(list(Path(self.tmp.name).glob("sem2/cupo-*")))
            self.assertNotIn(sem.SLOT_ENV, os.environ)
            self.assertNotIn(sem.HIJO_ENV, os.environ)
            self.assertIsNone(sem.cupo_actual())
            self.assertFalse(list(Path(self.tmp.name).glob("sem2/cupo-*")))

    def test_con_cupo_ignora_slot_heredado_espurio(self):
        # Regresion del gate real: el entorno trae SLOT del padre y aun asi
        # se cuenta un cupo propio, sin tocar la variable ajena.
        with patch.dict(os.environ, {sem.SLOT_ENV: "2"}):
            with sem.con_cupo() as espera:
                self.assertGreaterEqual(espera, 0.0)
                self.assertEqual(os.environ.get(sem.SLOT_ENV), "2")
                self.assertEqual(sem.cupo_actual(), 0)
                self.assertTrue(list(Path(self.tmp.name).glob("sem/cupo-*")))
            self.assertEqual(os.environ.get(sem.SLOT_ENV), "2")
            self.assertIsNone(sem.cupo_actual())
            self.assertFalse(list(Path(self.tmp.name).glob("sem/cupo-*")))

    def test_guard_hijo_explicito_reusa_sin_pedir(self):
        # La hija del gate (marca HIJO + slot con dueno vivo distinto) no
        # pide otro cupo, consume la marca y no libera el cupo del padre.
        heredado = Path(self.tmp.name) / "sem" / "cupo-1"
        heredado.mkdir(parents=True)
        (heredado / "pid").write_text(str(os.getppid()))
        env = {sem.SLOT_ENV: "1", sem.HIJO_ENV: "1"}
        # Doble de pid_vivo: el guard exige dueno vivo; aqui no queremos que
        # pid_vivo lance `ps` (proceso real) desde un test unitario. El doble
        # mantiene lo que se asegura: dueno vivo -> reusa sin pedir ni soltar.
        with patch.object(sem, "pid_vivo", return_value=True):
            modo, indice, espera = sem.reclamar_para_suite(
                ["unittest", "discover", "-s", "scripts/tests"], dict(env))
        self.assertEqual((modo, indice, espera), ("heredado", 1, 0.0))
        sem.soltar_reclamo()
        self.assertTrue(heredado.is_dir(), "el heredado no libera el cupo del padre")
        self.assertIsNone(sem.cupo_actual())
        self.assertEqual(
            sorted(p.name for p in (Path(self.tmp.name) / "sem").iterdir()), ["cupo-1"])

    def test_guard_sin_marca_cuenta_propio_aunque_haya_slot(self):
        # SLOT suelto sin HIJO (herencia a ciegas): se ignora, se cuenta
        # un cupo propio y la variable ajena queda intacta.
        env = {sem.SLOT_ENV: "0"}
        copia = dict(env)
        modo, indice, espera = sem.reclamar_para_suite(
            ["unittest", "discover", "-s", "scripts/tests"], copia)
        self.assertEqual(modo, "nuevo")
        self.assertEqual(indice, 0)
        self.assertGreaterEqual(espera, 0.0)
        self.assertEqual(copia, env)
        sem.soltar_reclamo()
        self.assertIsNone(sem.cupo_actual())
        self.assertFalse(list(Path(self.tmp.name).glob("sem/cupo-*")))

    def test_guard_con_filtro_no_pide_cupo(self):
        modo, indice, espera = sem.reclamar_para_suite(
            ["unittest", "discover", "-s", "scripts/tests", "-p", "test_x.py"], {})
        self.assertIsNone(modo)
        self.assertFalse(list(Path(self.tmp.name).glob("sem/cupo-*")))

    def test_cupo_huerfano_se_recupera(self):
        huerfano = Path(self.tmp.name) / "sem" / "cupo-0"
        huerfano.mkdir(parents=True)
        (huerfano / "pid").write_text("999999999")
        self.assertEqual(sem.intentar(), 0)
        sem.liberar(0)


@salta_en_rapido
class SemaforoGateTest(DevWorktreeFixture, unittest.TestCase):
    def _corre_gate_y_fila(self):
        e = self.launch()
        sha = self.commit(e)
        self.assertEqual(dw_gate.gate(str(self.project), sha, ticket="T-1", pr=7), sha)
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
        return fila

    def test_gate_deja_espera_y_duracion_separadas(self):
        # Hermetico: parte de entorno limpio (el caso espurio lo cubre el
        # test siguiente).
        with patch.dict(os.environ, {sem.DIR_ENV: str(self.base / "sem")}):
            os.environ.pop(sem.SLOT_ENV, None)
            os.environ.pop(sem.HIJO_ENV, None)
            self._corre_gate_y_fila()
            self.assertNotIn(sem.SLOT_ENV, os.environ)
            self.assertNotIn(sem.HIJO_ENV, os.environ)

    def test_gate_con_slot_heredado_espurio_cuenta_propio(self):
        # Regresion del gate real (registrar-pr con SLOT del padre ya
        # puesto): el gate cuenta su propio cupo y no toca el entorno.
        # Hermetico ante el gate: establece la condicion no-hija el mismo
        # (sin HIJO heredado del entorno del gate que lo corre).
        guardadas = {v: os.environ.pop(v, None) for v in (sem.SLOT_ENV, sem.HIJO_ENV)}

        def _restaurar():
            for var, valor in guardadas.items():
                if valor is None:
                    os.environ.pop(var, None)
                else:
                    os.environ[var] = valor

        self.addCleanup(_restaurar)
        with patch.dict(os.environ, {sem.DIR_ENV: str(self.base / "sem"),
                                     sem.SLOT_ENV: "2"}):
            self._corre_gate_y_fila()
            self.assertEqual(os.environ.get(sem.SLOT_ENV), "2")
            self.assertNotIn(sem.HIJO_ENV, os.environ)


if __name__ == "__main__":
    unittest.main()
