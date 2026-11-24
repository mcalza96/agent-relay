"""Candados GATE-WORKER-VIVO: encolar asegura el worker; su muerte deja rastro.

- Fuera de tests, `encolar` asegura el worker después de escribir la fila;
  con dueño vivo no lanza ningún proceso (eso lo cubre `test_gate_cola` con
  `Popen` doblado).
- Bajo `unittest`, `encolar` NO asegura (candado anti-fuga M-111/M-112:
  ningún test levanta `gate_cola.py worker` reales; la cola se maneja con
  dobles o `avanzar` en proceso). `Popen` lleva tripwire: si algún camino
  intenta lanzar un proceso real, el test revienta en vez de fugarlo.
- `encolar` nunca lanza aunque `asegurar` falle.
- Toda excepción que escape de `worker_main` y cada señal capturable
  (TERM/INT/HUP) dejan pid + causa en `gate-worker.log` antes de salir.
- Un pedido interrumpido se re-encola una sola vez, sin duplicar.

Sin sleep ni procesos reales: las señales van con dobles, el bucle del
worker se interrumpe con excepciones (no con espera) y los temporales se
limpian con `addCleanup` aunque el test falle.
"""
import contextlib
import os
import signal
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402


def _proyecto(base: Path):
    """(project, gestion): worktree falso con .scrum.toml que apunta a gestion."""
    project = str(base / "app")
    os.makedirs(project)
    gest = str(base / "gestion")
    os.makedirs(gest)
    Path(project, ".scrum.toml").write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % gest)
    return project, gest


@contextlib.contextmanager
def _sin_unittest():
    """Simula producción: `unittest` fuera de `sys.modules` (se restaura).

    El candado anti-fuga inhibe `asegurar` solo bajo `unittest`; este
    contexto prueba la rama de producción sin salir del runner.
    """
    with mock.patch.dict(sys.modules):
        sys.modules.pop("unittest", None)
        yield


class _Alto(BaseException):
    """Corta el bucle del worker en tests sin pasar por `except Exception`."""


class BaseVivo(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.project, self.gest = _proyecto(Path(self.temp.name))
        self._turnos = mock.patch.dict(
            os.environ, {gate_cola.TURNOS_DIR_ENV: str(Path(self.temp.name) / "turnos")})
        self._turnos.start()
        self.addCleanup(self._turnos.stop)
        # Doble de `asegurar`: ningún test levanta workers reales (M-111/M-112).
        self._doble = mock.patch.object(gate_cola, "asegurar",
                                        return_value="arrancado")
        self.asegurar_doble = self._doble.start()
        self.addCleanup(self._doble.stop)
        # Tripwire: si algún camino intenta un Popen real, revienta aquí.
        self._freno = mock.patch.object(
            gate_cola.subprocess, "Popen",
            side_effect=AssertionError("fuga: Popen real en test"))
        self._freno.start()
        self.addCleanup(self._freno.stop)

    def _encolo(self, sha, **kw):
        kw.setdefault("tipo", "entrega")
        kw.setdefault("etapa", "entrega")
        return gate_cola.encolar(self.project, sha=sha, **kw)

    def _log(self):
        ruta = Path(self.gest) / ".sesiones" / gate_cola.LOG_WORKER
        return ruta.read_text(encoding="utf-8") if ruta.exists() else ""


class EncolarAseguraTest(BaseVivo):
    def test_bajo_unittest_no_asegura_y_la_fila_queda(self):
        pedido = self._encolo("a" * 40)
        self.assertEqual(pedido["estado"], "encolado")
        self.asegurar_doble.assert_not_called()
        self.assertEqual([p["id"] for p in gate_cola._leer(self.gest)],
                         [pedido["id"]])

    def test_fuera_de_unittest_si_asegura_tras_escribir(self):
        vistos = []

        def _falso(gestion):
            filas = gate_cola._leer(self.gest)
            vistos.append([p["id"] for p in filas if p.get("sha") == "b" * 40])
            return "arrancado"

        self.asegurar_doble.side_effect = _falso
        with _sin_unittest():
            pedido = self._encolo("b" * 40)
        self.assertEqual(pedido["estado"], "encolado")
        self.asegurar_doble.assert_called_once_with(self.gest)
        # La fila ya estaba escrita cuando se aseguró el worker.
        self.assertEqual(vistos, [[pedido["id"]]])

    def test_dedup_fuera_de_unittest_tambien_asegura(self):
        with _sin_unittest():
            primero = self._encolo("c" * 40)
            otra_vez = self._encolo("c" * 40)
        self.assertEqual(primero["id"], otra_vez["id"])
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)
        self.assertEqual(self.asegurar_doble.call_count, 2)

    def test_asegurar_roto_no_rompe_encolar(self):
        self.asegurar_doble.side_effect = RuntimeError("sin fork")
        with _sin_unittest():
            pedido = self._encolo("d" * 40)
        self.assertEqual(pedido["estado"], "encolado")
        self.assertEqual(len(gate_cola._leer(self.gest)), 1)


class MuerteDejaRastroTest(BaseVivo):
    def setUp(self):
        super().setUp()
        self._previas = {}
        for nombre in ("SIGTERM", "SIGINT", "SIGHUP"):
            numero = getattr(signal, nombre, None)
            if numero is not None:
                self._previas[numero] = signal.getsignal(numero)
        self.addCleanup(self._restaurar_seniales)

    def _restaurar_seniales(self):
        for numero, previa in self._previas.items():
            try:
                signal.signal(numero, previa)
            except (OSError, ValueError):
                pass

    def test_excepcion_deja_pid_y_causa_en_el_log(self):
        real_mkdir = os.mkdir
        candado = str(Path(gate_cola._candado_worker(self.gest)))

        def _falla(ruta, *args, **kw):
            if ruta == candado:
                raise RuntimeError("boom-xyz-123")
            return real_mkdir(ruta, *args, **kw)

        with mock.patch.object(gate_cola.os, "mkdir", side_effect=_falla):
            with self.assertRaises(RuntimeError):
                gate_cola.worker_main(self.gest, intervalo=0)
        linea = self._log()
        self.assertIn(f"[gate-worker pid={os.getpid()}]", linea)
        self.assertIn("boom-xyz-123", linea)

    def test_senal_instalada_deja_causa_y_sale(self):
        instalada = {}
        real_signal = signal.signal

        def _captura(signo, manejador):
            instalada[signo] = manejador
            return None

        with mock.patch.object(gate_cola.signal, "signal",
                               side_effect=_captura), \
             mock.patch.object(gate_cola, "avanzar",
                               side_effect=_Alto()), \
             mock.patch.object(gate_cola.os, "_exit",
                               side_effect=SystemExit(143)) as salir:
            with self.assertRaises(_Alto):
                gate_cola.worker_main(self.gest, intervalo=0)
            self.assertIn(signal.SIGTERM, instalada)
            with self.assertRaises(SystemExit):
                instalada[signal.SIGTERM](signal.SIGTERM, None)
        salir.assert_called_once_with(128 + signal.SIGTERM)
        linea = self._log()
        self.assertIn(f"[gate-worker pid={os.getpid()}]", linea)
        self.assertIn("SIGTERM", linea)
        self.assertNotEqual(real_signal, None)

    def test_perdedor_de_la_carrera_sale_en_silencio_sin_log(self):
        candado = Path(gate_cola._candado_worker(self.gest))
        candado.mkdir(parents=True, exist_ok=True)
        (candado / "pid").write_text("123456789")
        with mock.patch("pid_vivo.pid_vivo", return_value=True), \
                mock.patch.object(gate_cola, "avanzar",
                                  side_effect=_Alto()) as _avanzar:
            self.assertIsNone(gate_cola.worker_main(self.gest, intervalo=0))
        _avanzar.assert_not_called()
        self.assertEqual(self._log(), "")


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
        with mock.patch("pid_vivo.pid_vivo", return_value=False):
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
        with mock.patch("pid_vivo.pid_vivo", return_value=False):
            gate_cola.reclamar_huerfanos(self.gest)
        self.assertEqual(len(gate_cola._leer(self.gest)), 2)


if __name__ == "__main__":
    unittest.main()
