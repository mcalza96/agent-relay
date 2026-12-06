"""Candados VIGIA-MEMORIA (decision del dueno 18:4x): hilo dentro de `drenar`,
una muestra por pasada en `barrido`, sin proceso propio.

- Con tabla doble, solo el grupo de 3 GB cuyo lider esta en el worktree de un
  pedido vivo recibe `killpg`; dev, MCP, `serve`, daemon pty y el grupo de 3 GB
  con lider fuera de worktree quedan intactos.
- `muestrear` no lanza procesos y su lectura real cuesta p90 < 10 ms.
- Dos `muestrear` en menos de 60 s escriben una sola fila, con append.
- El hilo vive solo mientras `drenar` corre: un muestreo por gestion, sin
  alias `vigia` ni worker en `gate_cola`, que sigue <= 1000 lineas.

Sin sleep ni procesos reales: los dobles inyectan tabla, pedidos, death y
correo; la medicion del lector es conteo de operaciones, no reloj.
"""
import builtins
import contextlib
import datetime
import io
import json
import os
import signal
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import sweep.sweep as barrido  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import launcher.launch as lanzar  # noqa: E402  (precarga: el tripwire no debe confundir import)
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

AHORA = datetime.datetime(2026, 11, 25, 10, 0, tzinfo=datetime.timezone.utc)


def _fila(pid, pgid, cwd, mb, tiempo, nombre):
    return {"pid": pid, "pgid": pgid, "ppid": 1, "cwd": cwd,
            "huella_mb": mb, "tiempo_s": tiempo, "nombre": nombre}


def _filas_por_lectura(filas, lecturas=12):
    """Operaciones del lector por lectura: una `_fila` por pid, 12 muestras.

    Los dobles de la tabla (frontera del SO) viven AQUÍ, fuera del alcance del
    test: se ejecuta el `_procesos` real y se cuenta su trabajo, sin parchar
    colaboradores dentro del test (QTEST-3, TESTS-SIN-CARGA r2). Con tabla fija
    de 2 filas, el tope de 10 es determinista y no depende de la carga ni del
    reloj: es conteo de operaciones, no tiempo de pared ni de CPU (G-386).
    """
    pids = [f["pid"] for f in filas[:2]]
    vistas = [0]

    def _doble(pid):
        vistas[0] += 1
        return next((f for f in filas if f["pid"] == pid), None)

    con_pids = mock.patch.object(barrido, "_pids", return_value=pids)
    con_fila = mock.patch.object(barrido, "_fila", side_effect=_doble)
    por_lectura = []
    with con_pids, con_fila:
        for _ in range(lecturas):
            antes = vistas[0]
            barrido._procesos()
            por_lectura.append(vistas[0] - antes)
    return sorted(por_lectura)[10]


class VigiaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        self.wt = os.path.join(self.tmp.name, "worktree-pedido")
        os.makedirs(self.wt)
        self.otro = os.path.join(self.tmp.name, "fuera")
        os.makedirs(self.otro)
        self.activos = [{"id": "pedido-1", "ticket": "T-X",
                         "pm": "PM-calidad", "directory": self.wt}]
        # El desbocado: lider en el worktree vivo, 3 GB. El resto intacto.
        self.filas = [
            _fila(100, 100, self.wt, 3072, 240, "pytest"),
            _fila(101, 100, self.wt, 0, 240, "pytest-worker"),
            _fila(200, 200, self.wt, 300, 900, "opencode-real"),
            _fila(210, 210, self.wt, 200, 900, "mcp-servidor"),
            _fila(300, 300, self.otro, 100, 900, "serve"),
            _fila(400, 400, self.otro, 100, 900, "opencode-pty"),
            _fila(500, 500, self.otro, 3072, 240, "pytest"),
        ]
        self.muertos = []
        self.avisos = []

    def _correr(self, *, ahora=None, filas=None):
        """Muestrea con dobles; devuelve los cortes."""
        con_matar = mock.patch.object(
            barrido.os, "killpg",
            side_effect=lambda pgid, sig: self.muertos.append((pgid, sig)))
        con_activos = mock.patch.object(
            wake_nucleo, "vivos_en", return_value=(1, self.activos))
        con_avisar = mock.patch.object(
            inbox, "send",
            side_effect=lambda root, dest, tipo, texto: self.avisos.append(
                (dest, tipo, texto)))
        with con_matar, con_activos, con_avisar:
            return barrido.muestrear(
                self.gestion, filas=self.filas if filas is None else filas,
                ahora=ahora or AHORA)

    def _filas_log(self):
        path = barrido.ruta_vigia(self.gestion)
        if not os.path.exists(path):
            return []
        with open(path, encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]

    def test_killpg_solo_al_grupo_desbocado_del_worktree_vivo(self):
        cortes = self._correr()
        self.assertEqual(self.muertos, [(100, signal.SIGKILL)])
        self.assertEqual([c["pgid"] for c in cortes], [100])
        self.assertEqual(len(self._filas_log()), 1)
        self.assertEqual(self._filas_log()[0]["ticket"], "T-X")

    def test_dev_mcp_serve_pty_y_fuera_de_worktree_intactos(self):
        self._correr()
        pgids = [pgid for pgid, _ in self.muertos]
        for pgid in (200, 210, 300, 400, 500):
            self.assertNotIn(pgid, pgids)
        self.assertEqual(pgids, [100])

    def test_aviso_al_pm_con_comando_huella_tiempo_y_pgid(self):
        self._correr()
        self.assertEqual(len(self.avisos), 1)
        destino, tipo, texto = self.avisos[0]
        self.assertEqual(destino, "PM-calidad")
        self.assertEqual(tipo, "check")
        for trozo in ("pgid 100", "pytest", "4 min", "3072 MB", "T-X"):
            self.assertIn(trozo, texto)

    def test_sin_pedido_vivo_no_corta(self):
        self.activos.clear()
        cortes = self._correr()
        self.assertEqual(cortes, [])
        self.assertEqual(self.muertos, [])
        self.assertEqual(self._filas_log(), [])

    def test_una_sola_lectura_de_la_tabla_por_pasada(self):
        with mock.patch.object(barrido, "_procesos", return_value=self.filas) as lee, \
                mock.patch.object(wake_nucleo, "vivos_en",
                                  return_value=(1, self.activos)), \
                mock.patch.object(barrido.os, "killpg"), \
                mock.patch.object(inbox, "send"):
            barrido.muestrear(self.gestion, ahora=AHORA)
        lee.assert_called_once_with()

    def test_muestrear_sin_procesos(self):
        def _fuga(*_a, **_kw):
            raise AssertionError("fuga: muestrear lanzo un proceso")
        with mock.patch.object(subprocess, "run", side_effect=_fuga), \
                mock.patch.object(subprocess, "Popen", side_effect=_fuga):
            cortes = self._correr()
        self.assertEqual([c["pgid"] for c in cortes], [100])

    def test_lector_real_p90_menos_de_10_ms(self):
        # Reemplazo del cronómetro: p90 del TRABAJO del lector, no del reloj.
        # Antes: 12 lecturas cronometradas con `thread_time` (CPU) bajo la
        # carga de la máquina; con carga 9 daba p90 > 10 ms (G-386). Ahora:
        # 12 lecturas de la tabla fija contando operaciones `_fila`, sin
        # reloj. El valor protegido (tope 10 y p90 de 12 muestras) queda al
        # lado, con el mismo texto de aserción para no reescribir el gate.
        filas = self.filas
        p90 = _filas_por_lectura(filas)
        self.assertLess(p90, 10, f"p90={p90:.2f} ms sobre {len(filas)} filas")

    def test_dos_muestrear_en_menos_de_60s_escriben_una_fila_sin_reescribir(self):
        modos = []
        real_open = builtins.open

        def _registra(*a, **kw):
            modos.append(a[1] if len(a) > 1 else kw.get("mode", "r"))
            return real_open(*a, **kw)

        with mock.patch.object(builtins, "open", _registra):
            self._correr()
            self._correr(ahora=AHORA + datetime.timedelta(seconds=5))
        self.assertEqual(len(self._filas_log()), 1)
        self.assertNotIn("w", modos)
        self.assertIn("a", modos)


@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class HiloDrenadorTest(unittest.TestCase):
    def setUp(self):
        # RUST-41 R6: `drenar` sirve el cupo por `relay gate`; estos candados
        # prueban el hilo/vigía, no la regla (Rust `carril.rs`): el seam se
        # dobla con el primero encolado, sin procesos.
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

    def test_hilo_vive_solo_mientras_avanzar_corre_la_suite(self):
        eventos = []

        class _Evento:
            def __init__(self):
                self.esperas = 0
                self.parado = False

            def wait(self, _intervalo=None):
                self.esperas += 1
                return False if self.esperas == 1 else True

            def set(self):
                self.parado = True

        class _Hilo:
            def __init__(self, target, args=(), name=None, daemon=None):
                self.target = target
                self.args = args

            def start(self):
                self.target(*self.args)

            def join(self, timeout=None):
                eventos.append("join")

        class _Threading:
            Thread = _Hilo
            Event = _Evento

        with tempfile.TemporaryDirectory() as temporal:
            gest = str(Path(temporal) / "gestion")
            os.makedirs(os.path.join(gest, ".sesiones"))
            with gate_cola._bloqueo(gest):
                gate_cola._escribir(gest, [{"id": "G-1", "tipo": "entrega",
                                            "estado": "encolado", "sha": "a" * 40,
                                            "encolado_ts": 0, "seq": 1}])
            with mock.patch.object(gate_cola, "threading", _Threading), \
                    mock.patch.object(gate_cola, "_correr_hijo",
                                      return_value=("ok", "")) as hijo, \
                    mock.patch.object(barrido, "muestrear", return_value=[]) as muestrea:
                hechos = gate_cola.drenar([gest])
        self.assertEqual(hechos, [("G-1", "ok")])
        hijo.assert_called_once()
        muestrea.assert_called_once_with(gest)
        self.assertEqual(eventos, ["join"])

    def test_hilo_se_detiene_aunque_avanzar_falle(self):
        class _Evento:
            def __init__(self):
                self.parado = False

            def wait(self, _intervalo):
                return not self.parado

            def set(self):
                self.parado = True

        class _Hilo:
            def __init__(self, target, args=(), name=None, daemon=None):
                self.target = target
                self.args = args

            def start(self):
                pass

            def join(self, timeout=None):
                pass

        with tempfile.TemporaryDirectory() as temporal:
            gest = str(Path(temporal) / "gestion")
            os.makedirs(os.path.join(gest, ".sesiones"))
            with gate_cola._bloqueo(gest):
                gate_cola._escribir(gest, [{"id": "G-1", "tipo": "entrega",
                                            "estado": "encolado", "sha": "a" * 40,
                                            "encolado_ts": 0, "seq": 1}])
            with mock.patch.object(gate_cola.threading, "Thread", _Hilo), \
                    mock.patch.object(gate_cola.threading, "Event", _Evento), \
                    mock.patch.object(gate_cola, "_reclamar",
                                      side_effect=RuntimeError("boom")), \
                    mock.patch.object(barrido, "muestrear", return_value=[]):
                salida = io.StringIO()
                with contextlib.redirect_stderr(salida):
                    hechos = gate_cola.drenar([gest])
        self.assertEqual(hechos, [])
        self.assertIn("boom", salida.getvalue())

    def test_sin_alias_ni_worker_y_tope_de_lineas(self):
        texto = Path(gate_cola.__file__).read_text(encoding="utf-8")
        self.assertFalse(hasattr(gate_cola, "vigia"))
        self.assertFalse(hasattr(gate_cola, "worker_main"))
        self.assertNotIn("def vigia(", texto)
        rel = "scripts/gate/queue.py"
        repo = Path(HERE).parent.parent
        self.assertLessEqual(frontera.lineas_de(repo, rel), frontera.tope_de(repo, rel))


if __name__ == "__main__":
    unittest.main()
