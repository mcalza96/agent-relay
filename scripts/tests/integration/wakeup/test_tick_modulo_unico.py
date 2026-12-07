"""TICK-MODULO-UNICO (dueño, 2026-11-23): el tick ve una sola copia de la política.

Al correr `adapters/opencode/lanzar.py` como script, el núcleo se carga como
`lanzar_nucleo` y resuelve `propio()` desde la config. `wake_nucleo.estado_pedido`
hace `from lanzar import _puerto`. Si `lanzar` no es ese mismo módulo, se carga
una segunda copia de scripts/lanzar.py que no ve la config: los pedidos sin
campo harness quedan «desconocido», cuentan para el cupo y el tick lo ve lleno
(medido el 2026-11-23: 10/10 con 3 devs vivos, despacho detenido).

Desde este ticket el núcleo se registra a sí mismo en `sys.modules["lanzar"]`:
el adapter ya no inyecta nada y cualquier nombre de carga da la misma copia.
Además, el cupo lleno deja rastro en tick.log (antes salía en silencio).
"""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest


class _PuertoReconcilia:
    """Doble del puerto: la reconciliación ya no es un atributo inyectado."""

    def _reconcile_claims(self, root, db_path=None):
        return None

from pathlib import Path
from unittest import mock

from integracion import integracion
from worktree_fixture import lento  # noqa: E402
from core.paths import script  # fuente real del módulo movido

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.abspath(os.path.join(HERE, ".."))
# Núcleo primero, con scripts/ al frente: con adapters/opencode antepuesto,
# `import lanzar` daría el adapter (sin MAX_GLOBAL, _puerto_lecturas ni
# try_launch_one) y lo heredaría todo el proceso. El adapter ya no inyecta
# nada en el núcleo desde R1; el path del adapter se antepone después.
import launcher.launch as lanzar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

ADAPTER = os.path.normpath(os.path.join(HERE, "../../adapters/opencode/lanzar.py"))

# Igual que el plugin: el adapter corre como __main__ y él mismo antepone scripts/.
SONDA = f"""
import runpy, sys
sys.argv = ["lanzar.py", "--help"]
try:
    runpy.run_path({ADAPTER!r}, run_name="__main__")
except SystemExit:
    pass
import launcher.launch as lanzar
print(hasattr(lanzar, "_puerto_lecturas"), lanzar.propio())
"""

# Núcleo cargado como `lanzar_nucleo` SIN la línea del adapter. Si
# `estado_pedido` resolviera `lanzar` a una segunda copia, usaría el puerto
# real contra la DB (sesión muerta → «terminal») en vez del puerto del núcleo.
SONDA_NUCLEO = """
import importlib.util, json, os, sys
sys.path.insert(0, {scripts!r})
spec = importlib.util.spec_from_file_location(
    "lanzar_nucleo", {ruta_nucleo!r})
nucleo = importlib.util.module_from_spec(spec)
sys.modules["lanzar_nucleo"] = nucleo
spec.loader.exec_module(nucleo)

class PuertoVivo:
    def activas(self, root, entradas):
        return entradas

nucleo._puerto = lambda entry, root, **kw: PuertoVivo()

from wakeup import wake_loop as wake_nucleo
with open({entrada!r}, encoding="utf-8") as f:
    entry = json.load(f)
print(wake_nucleo.estado_pedido(entry, {root!r}, db_path={db!r}))
"""


@integracion
@lento('subprocesos Python reales cargan el adapter como __main__ y aíslan módulos')
class TickModuloUnico(unittest.TestCase):
    def _correr_sonda(self, sonda, cwd):
        """Lanza la sonda aislada, fuera del cuerpo del test (T1)."""
        return subprocess.run([sys.executable, "-c", sonda], cwd=cwd,
                              capture_output=True, text=True, timeout=120)

    def test_import_lanzar_en_el_tick_es_el_nucleo_configurado(self):
        with tempfile.TemporaryDirectory() as cwd:
            out = self._correr_sonda(SONDA, cwd)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(out.stdout.strip().splitlines()[-1], "True opencode", out.stdout + out.stderr)

    def test_pedido_sin_harness_en_nucleo_renombrado_no_es_desconocido(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        qdir = os.path.join(root, ".lanzar")
        os.makedirs(qdir)
        # Pedido histórico: sin campo `harness`, con sesión muerta en la DB.
        entry = {"id": "p-viejo", "pm": "PM-a", "ticket": "T-viejo",
                 "session": "ses-muerta", "title": "dev T-viejo [p-viejo]",
                 "status": "launching"}
        with open(os.path.join(qdir, "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        with open(os.path.join(tmp.name, "entrada.json"), "w", encoding="utf-8") as f:
            json.dump(entry, f)
        db = os.path.join(tmp.name, "opencode.db")
        con = sqlite3.connect(db)
        con.execute("CREATE TABLE session_v2 (id TEXT PRIMARY KEY, "
                    "time_busy INTEGER, time_idle INTEGER)")
        con.execute("INSERT INTO session_v2 VALUES ('ses-muerta', 0, 5)")
        con.commit()
        con.close()
        sonda = SONDA_NUCLEO.format(scripts=SCRIPTS,
                                   ruta_nucleo=str(script("lanzar")),
                                   entrada=os.path.join(tmp.name, "entrada.json"),
                                   root=root, db=db)
        with tempfile.TemporaryDirectory() as cwd:
            out = self._correr_sonda(sonda, cwd)
        self.assertEqual(out.returncode, 0, out.stderr)
        # Con la segunda copia el puerto real diría «terminal»; con la copia
        # única se usa el puerto del núcleo y el pedido queda «vivo».
        self.assertEqual(out.stdout.strip().splitlines()[-1], "vivo",
                         out.stdout + out.stderr)


class CupoLlenoRastroTest(unittest.TestCase):
    """El cupo lleno escribe el conteo en tick.log y no repite sin cambios."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root, exist_ok=True)
        self.entradas = [{"id": f"p{i}"} for i in range(lanzar.MAX_GLOBAL)]
        self.estados = {e["id"]: "vivo" for e in self.entradas}
        parches = (
            mock.patch.object(
                wake_nucleo, "vivos_en",
                side_effect=lambda root, **kw: (len(self.entradas), self.entradas)),
            mock.patch.object(lanzar, "_puerto_lecturas", return_value=_PuertoReconcilia()),
            mock.patch.object(
                wake_nucleo, "estado_pedido",
                side_effect=lambda e, root, db_path=None, puerto=None, pedidos=None: self.estados[e["id"]]),
        )
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _lineas(self):
        p = Path(self.root, ".lanzar", "tick.log")
        return p.read_text(encoding="utf-8").splitlines() if p.exists() else []

    def _intenta(self):
        return lanzar.try_launch_one(self.root, runner=lambda *a: None)

    def test_tope_lleno_deja_conteo_y_no_repite_sin_cambios(self):
        self.estados["p0"] = "desconocido"
        self.assertIsNone(self._intenta())
        lineas = self._lineas()
        self.assertEqual(len(lineas), 1, lineas)
        self.assertIn(f"cupo lleno {lanzar.MAX_GLOBAL}/{lanzar.MAX_GLOBAL}", lineas[0])
        self.assertIn("1 en desconocido", lineas[0])

        self.assertIsNone(self._intenta())
        self.assertEqual(len(self._lineas()), 1)  # sin cambios: línea nueva no

        self.estados["p1"] = "desconocido"  # cambia el conteo: sí escribe
        self.assertIsNone(self._intenta())
        lineas = self._lineas()
        self.assertEqual(len(lineas), 2, lineas)
        self.assertIn("2 en desconocido", lineas[-1])

    def test_rechazo_por_disco_deja_el_motivo_y_vuelve_a_anotarse_tras_lanzar(self):
        """CUPO-MOTIVO-EN-LOG: con 0 vivos y disco bajo el piso, la firma 0/0 callaba."""
        self.entradas.clear()
        razon = "free disk 18.5 GB < 20 GB"
        decision = [(False, razon)]
        with mock.patch.object(wake_nucleo, "puede_lanzar", side_effect=lambda *a, **k: decision[0]), \
                mock.patch.object(lanzar, "_load_queue", return_value=[]):
            self.assertIsNone(self._intenta())
            self.assertIn(razon, self._lineas()[-1])
            self.assertIsNone(self._intenta())
            self.assertEqual(len(self._lineas()), 1)  # mismo motivo: no repite
            decision[0] = (True, None)
            self.assertIsNone(self._intenta())  # con cupo (cola vacía): olvida la firma
            decision[0] = (False, razon)
            self.assertIsNone(self._intenta())
            lineas = self._lineas()
        self.assertEqual(len(lineas), 2, lineas)
        self.assertIn(razon, lineas[-1])


if __name__ == "__main__":
    unittest.main()
