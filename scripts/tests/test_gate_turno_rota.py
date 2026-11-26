"""Candados GATE-TURNO-ROTA: `drenar` intercala gestiones y presta el turno ocioso.

Sin procesos reales: dos gestiones falsas con colas en disco, `_ejecutar` doblado
para medir orden de ejecución y pico de concurrencia. El cupo sigue siendo uno
solo (`gate_concurrencia`); el vigía y el candado de drenador no se tocan.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

import gate_cola  # noqa: E402
import umbrales  # noqa: E402


class TurnoRotaBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self._turnos = mock.patch.dict(
            os.environ, {gate_cola.TURNOS_DIR_ENV: str(Path(self.tmp.name) / "turnos")})
        self._turnos.start()
        self.addCleanup(self._turnos.stop)
        self.proyectos, self.gestiones = {}, {}
        for letra in ("A", "B"):
            proy = Path(self.tmp.name) / letra
            proy.mkdir()
            ges = Path(self.tmp.name) / ("ges-" + letra)
            (ges / "inbox" / ".sesiones").mkdir(parents=True)
            (proy / ".scrum.toml").write_text(f'gestion = "{ges}"\n')
            self.proyectos[letra] = str(proy)
            self.gestiones[letra] = str(ges)
        self.orden, self.activos, self.pico = [], [0], [0]
        self.cerrojo = threading.Lock()
        # Un pedido corre en un hijo; el unitario dobla el lanzador para que
        # el doble de `_ejecutar` se corra en este proceso, sin subprocess.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def encolar(self, letra, n, tag=""):
        for i in range(n):
            gate_cola.encolar(self.proyectos[letra],
                              sha=f"{letra}{tag}{i}".ljust(40, "x"),
                              tipo="entrega", etapa="entrega")

    def _corriendo(self, letra, n):
        """Filas ya en vuelo: dueño vivo, así `reclamar_huerfanos` no las toca."""
        with gate_cola._bloqueo(self.gestiones[letra]):
            pedidos = gate_cola._leer(self.gestiones[letra])
            for i in range(n):
                pedidos.append({"id": f"C-{letra}-{i}", "seq": 100 + i,
                                "proyecto": letra, "estado": "corriendo",
                                "dueno": os.getpid(), "encolado_ts": 0})
            gate_cola._escribir(self.gestiones[letra], pedidos)

    def _ejecutar_doble(self, pedido):
        with self.cerrojo:
            self.orden.append(pedido["proyecto"])
            self.activos[0] += 1
            self.pico[0] = max(self.pico[0], self.activos[0])
        try:
            time.sleep(0.02)
            return "ok", ""
        finally:
            with self.cerrojo:
                self.activos[0] -= 1

    def drena(self, letras, concurrencia):
        gestiones = [self.gestiones[letra] for letra in letras]
        with mock.patch.object(umbrales, "gate_concurrencia", concurrencia), \
                mock.patch.object(gate_cola, "_ejecutar", side_effect=self._ejecutar_doble):
            return gate_cola.drenar(gestiones)


class TurnoRotaTest(TurnoRotaBase):
    def test_dos_gestiones_de_tres_se_intercalan(self):
        """Rojo sin el fix: hoy salen A,A,A,B,B,B."""
        self.encolar("A", 3)
        self.encolar("B", 3)
        self.drena(["A", "B"], 1)
        self.assertEqual(self.orden, ["A", "B", "A", "B", "A", "B"])

    def test_primera_vuelta_usa_un_solo_pool(self):
        """Con cupo 2, A1 y B1 corren juntos en el primer lote."""
        self.encolar("A", 2)
        self.encolar("B", 2)
        self.drena(["A", "B"], 2)
        self.assertEqual(sorted(self.orden[:2]), ["A", "B"])
        self.assertEqual(self.pico[0], 2)

    def test_una_sola_gestion_no_cambia_el_orden(self):
        self.encolar("A", 3)
        hechos = self.drena(["A"], 1)
        self.assertEqual(self.orden, ["A", "A", "A"])
        self.assertEqual([pid for pid, _ in hechos], ["G-1", "G-2", "G-3"])

    def test_turno_garantizado_va_al_que_espera_sin_suites(self):
        """A: 3 corriendo + 4 en cola; B: 1 en cola. El primero es B."""
        self.encolar("A", 4)
        self._corriendo("A", 3)
        self.encolar("B", 1)
        hechos = self.drena(["A", "B"], 3)
        self.assertEqual(self.orden[0], "B")
        self.assertEqual(len(hechos), 5)

    def test_turno_ocioso_se_presta_sin_cola_rival(self):
        """Sin cola en B, A usa los tres turnos del cupo."""
        self.encolar("A", 3)
        self._corriendo("A", 3)
        hechos = self.drena(["A", "B"], 3)
        self.assertEqual(self.orden, ["A", "A", "A"])
        self.assertEqual(self.pico[0], 3)
        self.assertEqual(len(hechos), 3)

    def test_la_gestion_que_parte_cada_llamada_rota(self):
        self.encolar("A", 1)
        self.encolar("B", 1)
        self.drena(["A", "B"], 1)
        self.encolar("A", 1, tag="2")
        self.encolar("B", 1, tag="2")
        self.drena(["A", "B"], 1)
        self.assertEqual(self.orden, ["A", "B", "B", "A"])

    def test_avanzar_durante_el_lote_imprime_mensaje_y_no_reclama(self):
        """R5: drenar tiene todos los candados tomados mientras corre el lote."""
        self.encolar("A", 2)
        dentro, liberar = threading.Event(), threading.Event()

        def bloqueante(pedido):
            dentro.set()
            self.assertTrue(liberar.wait(5))
            return "ok", ""

        hechos, salida, hilo = [], io.StringIO(), None
        with mock.patch.object(umbrales, "gate_concurrencia", 1), \
                mock.patch.object(gate_cola, "_ejecutar", side_effect=bloqueante):
            try:
                hilo = threading.Thread(
                    target=lambda: hechos.extend(gate_cola.drenar([self.gestiones["A"]])))
                hilo.start()
                self.assertTrue(dentro.wait(5))
                with contextlib.redirect_stdout(salida):
                    reclamados = gate_cola.avanzar(self.gestiones["A"])
                self.assertEqual(reclamados, [])
                self.assertIn(gate_cola.MENSAJE_DRENADOR.format(pid=os.getpid()),
                              salida.getvalue())
            finally:
                liberar.set()
                if hilo is not None: hilo.join(timeout=5)
        self.assertFalse(hilo.is_alive())
        self.assertEqual(len(hechos), 2)
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gestiones["A"])],
                         ["ok", "ok"])

    def test_reparto_sin_atributos_de_funcion_y_rotacion_en_estado(self):
        for funcion, atributo in ((gate_cola.avanzar, "_lote"),
                                  (gate_cola.avanzar, "_tope"),
                                  (gate_cola.drenar, "_vuelta")):
            self.assertFalse(hasattr(funcion, atributo))
        self.encolar("A", 1)
        self.encolar("B", 1)
        self.drena(["A", "B"], 1)
        estado = Path(self.gestiones["A"]) / ".sesiones" / "gate-turno-rota.json"
        self.assertEqual(json.loads(estado.read_text(encoding="utf-8"))["vuelta"], 1)


if __name__ == "__main__":
    unittest.main()
