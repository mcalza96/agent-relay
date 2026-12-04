"""Candados FONDO-UNICO f4: el drenaje corre en el proceso unico, sin worker.

Reemplazo 1:1 de los candados GATE-WORKER-VIVO por su equivalente contra
`drenar` (la fase 2 saca los workers por gestion):

- `encolar` solo escribe la fila: no lanza ningun proceso (tripwire en Popen).
- `drenar` procesa cada gestion en este proceso, una detras de otra, con el
  mismo tope global; una gestion rota deja causa por stderr y no tumba las
  demas. Ningun manejador de senial ni log de worker: no hay worker vivo.
- El perdedor de la carrera por el candado no reclama nada.
- Un pedido interrumpido se re-encola una sola vez, sin duplicar.

Sin sleep ni procesos reales: Popen lleva tripwire y los temporales se limpian
con `addCleanup` aunque el test falle.
"""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


import gate.queue as gate_cola  # noqa: E402
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _proyecto(base: Path):
    """(project, gestion): worktree falso con .scrum.toml que apunta a gestion."""
    project = str(base / "app")
    os.makedirs(project)
    gest = str(base / "gestion")
    os.makedirs(gest)
    config_local(project).write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gest)
    return project, gest


class BaseVivo(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.project, self.gest = _proyecto(Path(self.temp.name))
        # Candado anti-fuga (M-111/M-112): ningun camino lanza un proceso real.
        self._freno = mock.patch.object(
            subprocess, "Popen",
            side_effect=AssertionError("fuga: Popen real en test"))
        self.popen = self._freno.start()
        self.addCleanup(self._freno.stop)
        # La suite corre en un hijo: el doble de `_ejecutar` se cuelga del seam
        # del lanzador, y `encolar` no arranca un drenador en segundo plano.
        # `despertar` es el nombre que usa `encolar` (RUST-41 R6: `_despertar`
        # es solo el alias vecino); se parchan los dos para que el `ps` de
        # `harness.sesion_actual` no fugue un proceso real en el unitario.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)
        self._despierta2 = mock.patch.object(gate_cola, "_despertar", lambda p: None)
        self._despierta2.start()
        self.addCleanup(self._despierta2.stop)
        # RUST-41 R6: `_reclamar`/`drenar` sirven el cupo por `relay gate`.
        # Estos candados prueban el drenaje en este proceso, no la regla de
        # cupos (cubierta en Rust `carril.rs` + `PrioridadTest` de integración):
        # el seam se dobla con el primero encolado, sin procesos.
        def _primero(pedidos, conc, carril, clave=None):
            ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                               key=clave or (lambda p: p.get("seq", 0)))
            return ordenados[0] if ordenados else None
        self._cupo = mock.patch.object(frontera, "cupo_carril", return_value=1)
        self._cupo.start()
        self.addCleanup(self._cupo.stop)
        self._carril = mock.patch.object(frontera, "reclamo_carril", side_effect=_primero)
        self._carril.start()
        self.addCleanup(self._carril.stop)

    def _encolo(self, sha, **kw):
        kw.setdefault("tipo", "entrega")
        kw.setdefault("etapa", "entrega")
        return gate_cola.encolar(self.project, sha=sha, **kw)

    def _drena(self, gestiones=None):
        gestiones = [self.gest] if gestiones is None else gestiones
        salida = io.StringIO()
        with contextlib.redirect_stderr(salida):
            hechos = gate_cola.drenar(gestiones)
        return hechos, salida.getvalue()


class EncolarSinWorkerTest(BaseVivo):
    def test_encolar_no_lanza_y_la_fila_queda(self):
        pedido = self._encolo("a" * 40)
        self.assertEqual(pedido["estado"], "encolado")
        self.popen.assert_not_called()
        self.assertEqual([p["id"] for p in gate_cola._leer(self.gest)],
                         [pedido["id"]])

    def test_drenar_tras_escribir_la_fila(self):
        vistos = []

        def _falso(gestion):
            filas = gate_cola._leer(self.gest)
            vistos.append([p["id"] for p in filas if p.get("sha") == "b" * 40])
            return []

        pedido = self._encolo("b" * 40)
        with mock.patch.object(gate_cola, "_ejecutar", side_effect=_falso) as ejecuta:
            self._drena()
        self.assertEqual(pedido["estado"], "encolado")
        ejecuta.assert_called_once()
        # La fila ya estaba escrita cuando la dreno el proceso unico.
        self.assertEqual(vistos, [[pedido["id"]]])

    def test_dedup_drena_una_sola_gestion(self):
        primero = self._encolo("c" * 40)
        otra_vez = self._encolo("c" * 40)
        with mock.patch.object(gate_cola, "_ejecutar",
                               return_value=("ok", "")) as ejecuta:
            self._drena()
        self.assertEqual(primero["id"], otra_vez["id"])
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        self.assertEqual(ejecuta.call_count, 1)

    def test_avanzar_roto_no_rompe_drenar(self):
        self._encolo("d" * 40)
        with mock.patch.object(gate_cola, "_reclamar",
                               side_effect=RuntimeError("sin fork")):
            hechos, aviso = self._drena()
        self.assertEqual(hechos, [])
        self.assertIn("sin fork", aviso)
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)


class DrenarBestEffortTest(BaseVivo):
    def test_excepcion_deja_causa_y_no_tumba_las_demas(self):
        otra = str(Path(self.temp.name) / "otra")
        os.makedirs(otra)
        self._encolo("x" * 40)
        with gate_cola._bloqueo(otra):
            gate_cola._escribir(otra, [{"id": "G-otra", "tipo": "entrega",
                                        "estado": "encolado", "sha": "z" * 40,
                                        "encolado_ts": 0, "seq": 1}])

        real = gate_cola._reclamar

        def _falla(gestion):
            if gestion == self.gest:
                raise RuntimeError(f"boom-xyz-123 pid={os.getpid()}")
            return real(gestion)

        with (mock.patch.object(gate_cola, "_reclamar", side_effect=_falla),
              mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", ""))):
            hechos, aviso = self._drena([self.gest, otra])
        self.assertIn(f"pid={os.getpid()}", aviso)
        self.assertIn("boom-xyz-123", aviso)
        self.assertEqual(hechos, [("G-otra", "ok")])

    def test_perdedor_de_la_carrera_sale_sin_reclamar_y_sin_log(self):
        otra = str(Path(self.temp.name) / "otra")
        os.makedirs(otra)
        self._encolo("f" * 40)
        with gate_cola._drenador(self.gest) as dueno:
            self.assertEqual(dueno, os.getpid())
            with mock.patch.object(gate_cola, "_ejecutar",
                                   side_effect=AssertionError("sin carrera")) as ejecuta:
                hechos, _ = self._drena([self.gest, otra])
        ejecuta.assert_not_called()
        self.assertEqual(hechos, [])
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        self.assertFalse((Path(self.gest) / ".sesiones" / "gate-worker.log").exists())


class InterrumpidoUnaVezTest(BaseVivo):
    def _corriendo(self, dueno, **extra):
        pedido = self._encolo("e" * 40)
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            pedidos[0].update(estado="corriendo", dueno=dueno, **extra)
            gate_cola._escribir(self.gest, pedidos)
            return dict(pedidos[0])

    def test_muerto_se_reencola_una_sola_vez(self):
        viejo = self._corriendo(99999999)
        with mock.patch("core.pid.pid_vivo", return_value=False):
            hechos = gate_cola.reclamar_huerfanos(self.gest)
        filas = gate_cola._leer(self.gest)
        estados = dict((p["id"], p["estado"]) for p in filas)
        self.assertEqual(estados[viejo["id"]], "interrumpido")
        nuevos = [p for p in filas if p.get("reencolado_de") == viejo["id"]]
        self.assertEqual(len(nuevos), 1)
        self.assertEqual(nuevos[0]["reintentos"], 1)
        self.assertIn((nuevos[0]["id"], "encolado"), hechos)
        # El re-encolado corriendo con dueño muerto no se vuelve a re-encolar.
        with gate_cola._bloqueo(self.gest):
            pedidos = gate_cola._leer(self.gest)
            for p in pedidos:
                if p["id"] == nuevos[0]["id"]:
                    p.update(estado="corriendo", dueno=99999999)
            gate_cola._escribir(self.gest, pedidos)
        with mock.patch("core.pid.pid_vivo", return_value=False):
            gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(len(gate_cola._leer(self.gest)), 2)


if __name__ == "__main__":
    unittest.main()
