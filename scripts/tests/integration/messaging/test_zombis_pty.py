"""ZOMBIS-PTY (dueno via claude M-833/PO M-252): el daemon que acumula zombis
se reinicia solo sin trabajo vivo (hijos directos sin Z, regla claude
M-1/M-2); con trabajo vivo no se toca y deja aviso; el chequeo corre en
--reap bajo candado, nunca en sweep (M-242). El doble es un proceso propio
(doble_pty.py): el daemon real no se toca jamas."""
import ast
import inspect
import json
import os
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest

from integracion import integracion
from worktree_fixture import lento, reloj_simulado  # noqa: E402

HERE = os.path.dirname(__file__)
import messaging.mailbox as inbox  # noqa: E402
import importlib.util  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
# P10: la politica del reap vive en el nucleo; el adapter es solo un stub.
def _cargar_wake():
    _spec_wake = importlib.util.spec_from_file_location("wake_nucleo_cli", str(script("wake")))
    wake = importlib.util.module_from_spec(_spec_wake)
    sys.modules["wake_nucleo_cli"] = wake
    _spec_wake.loader.exec_module(wake)
    return wake


wake = _cargar_wake()

# El modulo puerto opencode (R2 M-432): pty y plist viven ahi. Se obtiene
# por el loader cacheado de wake: un solo objeto en el proceso.
puerto_opencode = wake._puerto_mod()

DOBLE = os.path.join(HERE, "..", "..", "doble_pty.py")


@integracion
@lento('procesos reales: dobles PTY con zombis y vivos, sin reloj ni sleep en el test')
class ZombisPtyTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        self.dobles = []

    def tearDown(self):
        for p in self.dobles:
            try:
                p.kill()
            except Exception:
                pass
            try:
                p.wait(timeout=5)
            except Exception:
                pass
        self.tmp.cleanup()

    def doble(self, zombis=3, vivo_s=0, nombre=None):
        """Lanza el doble y espera a que sus zombis existan. Devuelve el Popen.
        `nombre` viaja como argumento (el lanzador de python resetea argv[0,
        asi que exec -a no sirve con dobles python): basta que el patron lo
        vea en la linea de comando, igual que al daemon real."""
        args = [sys.executable, DOBLE, str(zombis), str(vivo_s)]
        if nombre is not None:
            args.append(nombre)
        # DEVNULL: un hijo que hereda el pipe de la suite lo mantiene abierto
        # y la corrida colgada no termina nunca de imprimir (los sleep del
        # doble sobrevivian al test y sostenian el `| tail`).
        nulo = {"stdin": subprocess.DEVNULL, "stdout": subprocess.DEVNULL,
                "stderr": subprocess.DEVNULL}
        p = subprocess.Popen(args, **nulo)
        self.dobles.append(p)
        for _ in range(100):
            z, _ = puerto_opencode._pty_hijos(p.pid)
            if z >= zombis:
                break
            time.sleep(0.05)
        return p

    def _esperar_zombis_en_cero(self, pid, reloj):
        """T2: el plazo lo mide reloj_simulado; el dormir real queda en el helper."""
        z2, v2 = (None, None)
        while reloj.ahora() < 5.0:  # 100 sondeos de 0.05 s, como antes
            z2, v2 = puerto_opencode._pty_hijos(pid)
            if (z2, v2) == (0, 0):
                break
            time.sleep(0.05)
            reloj.avanzar(0.05)
        return z2, v2

    def lineas_log(self):
        try:
            with open(os.path.join(self.root, puerto_opencode.PTY_LOG), encoding="utf-8") as f:
                return [l for l in f.read().splitlines() if l.strip()]
        except FileNotFoundError:
            return []

    def avisos_po(self):
        return [m.text for m in inbox.messages(self.root, "PO")]

    def test_sin_trabajo_vivo_reinicia_y_zombis_en_cero(self):
        """Candado 1: doble con zombis y sin vivos -> reinicio, zombis en 0."""
        p = self.doble(zombis=3)
        z, v = puerto_opencode._pty_hijos(p.pid)
        self.assertGreaterEqual(z, 3)
        self.assertEqual(v, 0)
        lines = puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p.pid],
                                 tope_zombis=2, tope_espera_s=0)
        self.assertEqual(len(lines), 1)
        self.assertIn("reiniciado", lines[0])
        p.wait(timeout=10)
        self.assertIsNotNone(p.poll())
        z2, v2 = self._esperar_zombis_en_cero(p.pid, reloj_simulado())
        self.assertEqual((z2, v2), (0, 0))
        log = self.lineas_log()
        self.assertEqual(len(log), 1)
        self.assertIn("reinicio", log[0])
        self.assertIn(f"pid={p.pid}", log[0])
        self.assertIn("vivos=0", log[0])

    def test_con_trabajo_vivo_no_toca_y_avisa_una_vez(self):
        """Candado 2: mismo doble CON un hijo vivo -> sin reinicio ni kill,
        aviso registrado una sola vez (solo cambios de estado)."""
        p = self.doble(zombis=3, vivo_s=120)
        z, v = puerto_opencode._pty_hijos(p.pid)
        self.assertGreaterEqual(z, 3)
        self.assertEqual(v, 1)
        lines = puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p.pid],
                                 tope_zombis=2, tope_espera_s=0)
        self.assertEqual(len(lines), 1)
        self.assertIn("sin reinicio", lines[0])
        self.assertIsNone(p.poll())  # sigue vivo: ni reinicio ni kill
        z3, v3 = puerto_opencode._pty_hijos(p.pid)
        self.assertGreaterEqual(z3, 3)
        log = self.lineas_log()
        self.assertEqual(len(log), 1)
        self.assertIn("espera", log[0])
        self.assertIn(f"pid={p.pid}", log[0])
        self.assertEqual(puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p.pid],
                                         tope_zombis=2, tope_espera_s=0), [])
        self.assertEqual(len(self.lineas_log()), 1)  # sin ruido repetido

    def test_espera_la_ventana_y_reinicia(self):
        """Con zombis altos y un vivo que termina, pilla la ventana (cada 5 s)
        y reinicia en el mismo barrido."""
        # Topes cortos por parámetro: los defaults de producción (5 s / 45 s)
        # no se tocan; el vivo termina rápido y la ventana se sondea rápido.
        p = self.doble(zombis=2, vivo_s=0.05)
        lines = puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p.pid],
                                 tope_zombis=2, espera_s=0.01,
                                 tope_espera_s=1)
        self.assertEqual(len(lines), 1)
        self.assertIn("reiniciado", lines[0])
        p.wait(timeout=10)
        self.assertIsNotNone(p.poll())

    def test_bajo_umbral_no_hace_nada(self):
        p = self.doble(zombis=2)
        self.assertEqual(puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p.pid],
                                         tope_zombis=100, tope_espera_s=0), [])
        self.assertEqual(self.lineas_log(), [])
        self.assertIsNone(p.poll())

    def test_en_seco_no_mata_ni_anota(self):
        p = self.doble(zombis=2)
        lines = puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p.pid],
                                 tope_zombis=2, en_seco=True)
        self.assertEqual(len(lines), 1)
        self.assertIn("reiniciaria", lines[0])
        self.assertIsNone(p.poll())
        self.assertEqual(self.lineas_log(), [])
        p2 = self.doble(zombis=2, vivo_s=60)
        lines2 = puerto_opencode._vigilar_pty(self.project, descubrir=lambda: [p2.pid],
                                  tope_zombis=2, en_seco=True,
                                  tope_espera_s=0)
        self.assertTrue(any("sin reinicio" in l for l in lines2))
        self.assertEqual(self.lineas_log(), [])

    def test_bloqueo_al_po_una_sola_vez(self):
        """A >=tope_bloqueo con vivos, un [bloqueo] al PO una sola vez."""
        p = self.doble(zombis=3, vivo_s=120)
        kw = dict(descubrir=lambda: [p.pid], tope_zombis=2, tope_bloqueo=3,
                  tope_espera_s=0)
        lines = puerto_opencode._vigilar_pty(self.project, **kw)
        self.assertTrue(any("sin reinicio" in l for l in lines))
        self.assertTrue(any("[bloqueo]" in l for l in lines))
        self.assertTrue(any("[bloqueo]" in t for t in self.avisos_po()))
        n = len(self.avisos_po())
        lines2 = puerto_opencode._vigilar_pty(self.project, **kw)
        self.assertEqual(lines2, [])
        self.assertEqual(len(self.avisos_po()), n)
        self.assertIsNone(p.poll())

    def test_sweep_no_llama_a_vigilar_pty(self):
        """Candado 3a (M-242): `vigilar_pty` corre solo en `--reap` bajo
        `_reap_try_lock`. Si `sweep()` lo llamara, un sweep y un reap
        concurrentes verian el mismo estado y duplicarian el reinicio o el
        aviso."""
        llamados = [n.func.attr if isinstance(n.func, ast.Attribute) else n.func.id
                    for n in ast.walk(ast.parse(inspect.getsource(wake._sweep)))
                    if isinstance(n, ast.Call) and isinstance(n.func, (ast.Name, ast.Attribute))]
        self.assertNotIn("vigilar_pty", llamados,
                         "sweep() llama a vigilar_pty: doble chequeo con --reap (M-242)")

    def test_reap_corre_vigilar_pty_bajo_candado(self):
        """Candado 3b: la unica llamada viva a `vigilar_pty` esta en el bloque
        `--reap` de `main()`, despues de `_reap_try_lock`."""
        src = inspect.getsource(wake.main)
        self.assertIn("vigilar_pty", src)
        self.assertIn("_reap_try_lock", src)
        self.assertLess(src.index("_reap_try_lock"), src.index("vigilar_pty"))

    def test_conteo_solo_hijos_directos(self):
        """Nietos no cuentan: solo ppid == daemon."""
        self.assertEqual(puerto_opencode._pty_hijos(1, lineas=[" 1 Z ", " 2 Z",
                                                   "99999 S", "mal",
                                                   " 1 S"]), (1, 1))

    def test_descubrimiento_excluye_ancestros(self):
        """La proteccion que pgrep trae de fabrica: un shell que menciona al
        patron (el propio chequeo, un grep a mano) no es el daemon."""
        lineas = ["100 1 /sbin/launchd",
                  "200 100 /bin/zsh -c pgrep -f \"opencode-pty daemon\"",
                  "300 200 pgrep -f x",
                  "400 1 /x/opencode-pty daemon --runtime-dir d --name n"]
        self.assertEqual(puerto_opencode._pty_daemons(lineas=lineas, yo=300), [400])

    def test_descubrimiento_y_conteo_reales(self):
        """El descubrimiento (ps) y el conteo (ps) reales ven al doble."""
        p = self.doble(zombis=2, vivo_s=60,
                       nombre=f"opencode-pty daemon-test-{os.getpid()}")
        self.assertIn(p.pid, puerto_opencode._pty_daemons())
        z, v = puerto_opencode._pty_hijos(p.pid)
        self.assertGreaterEqual(z, 2)
        self.assertEqual(v, 1)


if __name__ == "__main__":
    unittest.main()
