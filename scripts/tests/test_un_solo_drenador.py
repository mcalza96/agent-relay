"""UN-SOLO-DRENADOR: un solo proceso drena la cola del gate por gestión.

El candado es de drenador (no de escritura de la cola): `drenar` lo toma con
`flock` no bloqueante y lo mantiene mientras corren las suites; `avanzar(g)` es
`drenar([g])`. Dos drenadores a la vez duplicaban la carga (hasta 4 suites con
`gate_concurrencia = 2`).

Sin procesos reales: dos hilos con `flock` sobre la misma gestión simulan dos
procesos (en macOS dos `open()` distintos chocan); `_ejecutar` es un doble que
bloquea y señala para hacer determinista la carrera.
"""
import ast
import contextlib
import io
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import umbrales  # noqa: E402


def _proyecto(base: Path):
    project = str(base / "app")
    os.makedirs(project)
    gest = str(base / "gestion")
    os.makedirs(gest)
    Path(project, ".scrum.toml").write_text(
        'gestion = "%s"\ngate = "python3 -m unittest discover -s scripts/tests"\n' % gest)
    return project, gest


class DrenadorBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.project, self.gest = _proyecto(Path(self.temp.name))
        self._turnos = mock.patch.dict(
            os.environ, {gate_cola.TURNOS_DIR_ENV: str(Path(self.temp.name) / "turnos")})
        self._turnos.start()
        self.addCleanup(self._turnos.stop)
        # Sin procesos reales: el doble de `_ejecutar` corre tras el seam del
        # lanzador; `encolar` no arranca al drenador en segundo plano.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def encolo(self, n):
        return gate_cola.encolar(self.project, sha=str(n) * 40, tipo="entrega",
                                 etapa="entrega")


class UnSoloDrenadorTest(DrenadorBase):
    def test_segundo_avanzar_sale_sin_reclamar_con_el_primero_drenando(self):
        """Rojo sin el fix: dos drenadores corren 4 suites a la vez."""
        with mock.patch.object(umbrales, "gate_concurrencia", 2):
            for n in range(4):
                self.encolo(n)
            primero_dentro = threading.Event()
            lote_dentro = threading.Event()
            liberar = threading.Event()
            segundo_entro = threading.Event()
            cerrojo = threading.Lock()
            activos = [0]
            pico = [0]
            llamadas = [0]

            def falso(pedido):
                # El primer lote del drenador 1 se queda adentro hasta que el
                # segundo haya intentado drenar; así la carrera no depende de
                # sleeps ni de la carga de la máquina. Con el fix, el segundo
                # `avanzar` no llama a este doble (hechos y segundo_entro vacíos).
                with cerrojo:
                    llamadas[0] += 1
                    numero = llamadas[0]
                    activos[0] += 1
                    pico[0] = max(pico[0], activos[0])
                try:
                    if numero <= 2:
                        primero_dentro.set()
                        if numero == 2:
                            lote_dentro.set()
                        self.assertTrue(liberar.wait(5))
                    else:
                        segundo_entro.set()
                finally:
                    with cerrojo:
                        activos[0] -= 1
                return "ok", ""

            hechos = {}
            salidas = {}

            def correr(nombre):
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    hechos[nombre] = gate_cola.avanzar(self.gest)
                salidas[nombre] = buf.getvalue()

            with mock.patch.object(gate_cola, "_ejecutar", side_effect=falso):
                t1 = threading.Thread(target=correr, args=("drenador-1",))
                t1.start()
                try:
                    self.assertTrue(primero_dentro.wait(5))
                    self.assertTrue(lote_dentro.wait(5))
                    t2 = threading.Thread(target=correr, args=("drenador-2",))
                    t2.start()
                    t2.join(timeout=5)
                    self.assertFalse(t2.is_alive(), "el segundo avanzar no salió de inmediato")
                    # Antes de soltar al primero: lo que haya ejecutado es del
                    # segundo drenador, no la segunda tanda del primero.
                    self.assertEqual(hechos["drenador-2"], [], "el segundo reclamó pedidos")
                    self.assertFalse(segundo_entro.is_set(), "el segundo ejecutó un pedido")
                    self.assertIn(
                        f"la cola la drena el worker {os.getpid()}; se encola y listo",
                        salidas["drenador-2"])
                finally:
                    liberar.set()
                    t1.join(timeout=5)
            self.assertFalse(t1.is_alive())

            self.assertEqual(pico[0], 2, "hubo más suites a la vez que gate_concurrencia")
            self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)], ["ok"] * 4)

    def test_candado_libre_drena_igual_que_hoy(self):
        with mock.patch.object(umbrales, "gate_concurrencia", 1):
            for n in range(2):
                self.encolo(n)
            with mock.patch.object(gate_cola, "_ejecutar", return_value=("ok", "")):
                hechos = gate_cola.avanzar(self.gest)
            self.assertEqual([e for _, e in hechos], ["ok", "ok"])
            self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)], ["ok", "ok"])

    def test_drenar_toma_el_candado_y_avanzar_delega_en_el(self):
        """El drenaje del fondo no tiene atajo: `avanzar(g)` es `drenar([g])`."""
        arbol = ast.parse(Path(gate_cola.__file__).read_text(encoding="utf-8"))
        funciones = {n.name: n for n in arbol.body if isinstance(n, ast.FunctionDef)}

        def llamadas(nodo):
            return {c.func.id for c in ast.walk(nodo)
                    if isinstance(c, ast.Call) and isinstance(c.func, ast.Name)}

        self.assertIn("_drenador", llamadas(funciones["drenar"]))
        self.assertIn("drenar", llamadas(funciones["avanzar"]))
        self.assertEqual([a.arg for a in funciones["avanzar"].args.args], ["gestion"])
        leidas = set()
        for nodo in ast.walk(arbol):
            if (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute)
                    and nodo.func.attr == "get" and isinstance(nodo.func.value, ast.Attribute)
                    and nodo.func.value.attr == "environ" and nodo.args):
                arg = nodo.args[0]
                if isinstance(arg, ast.Constant):
                    leidas.add(arg.value)
                elif isinstance(arg, ast.Name):
                    leidas.add(getattr(gate_cola, arg.id, arg.id))
        self.assertEqual(leidas, {gate_cola.TURNOS_DIR_ENV})


if __name__ == "__main__":
    unittest.main()
