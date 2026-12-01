"""ESTADO-UNA-LECTURA: contar devs vivos abre la cola del gate una sola vez.

Rojo sin el fix: `wake_nucleo.estado_pedido` abria `gate-cola.jsonl` por cada
lanzamiento sin recibo (137 aperturas sobre la gestion real). El arreglo vive en
el punto unico `wake_nucleo.vivos_en`, que lee la cola una vez y se la pasa al
predicado. Se cuentan APERTURAS, no milisegundos. Tests unitarios: dobles del
puerto y de `_leer`, sin cola real ni procesos.
"""
import contextlib
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.normpath(os.path.join(HERE, ".."))
import gate.queue as gate_cola  # noqa: E402
from core import records  # noqa: E402 -- CORTE-CAPAS-BOARD: casa nueva del lector de la cola
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
# D-49 (M-975, núcleo primero): un `import lanzar` pelado resolvería al adapter si
# un test antepuso `adapters/opencode` al sys.path, y el adapter ya no define
# `_puerto`. El núcleo se carga por ruta bajo el nombre canónico, sin depender del
# orden del sys.path ni inyectar atributos en el adapter.
def _cargar_lanzar():
    lanzar = sys.modules.get("lanzar")
    if lanzar is None or not hasattr(lanzar, "_puerto"):
        _spec = importlib.util.spec_from_file_location("lanzar", script("lanzar"))
        lanzar = importlib.util.module_from_spec(_spec)
        sys.modules["lanzar"] = lanzar
        _spec.loader.exec_module(lanzar)
    return lanzar


lanzar = _cargar_lanzar()
import wakeup.wake_loop as wake_nucleo  # noqa: E402

LANZAMIENTOS = 50


class UnaLecturaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(self.qdir)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.entradas = []
        for i in range(LANZAMIENTOS):
            entrada = {"id": f"p{i}", "session": f"ses-{i}", "ticket": f"T-{i}",
                       "pm": "PM-a", "status": "launching", "harness": "falso"}
            self.entradas.append(entrada)
        with open(os.path.join(self.qdir, "log"), "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(e) for e in self.entradas) + "\n")
        self.puerto = mock.Mock()
        self.puerto.activas.return_value = []

    @contextlib.contextmanager
    def _contar_aperturas(self):
        """Envuelve los dos lectores sin cambiar qué leen: solo cuenta aperturas.

        CORTE-CAPAS-BOARD: `vivos_en` lee la cola en `core.records.gate_leer`;
        el predicado suelto sigue pasando por `gate_cola._leer` (vía `worktree.state_store`).
        """
        leidas = []

        def envolver(real):
            def contar(gestion):
                leidas.append(gestion)
                return real(gestion)
            return contar

        with mock.patch.object(records, "gate_leer", side_effect=envolver(records.gate_leer)), \
                mock.patch.object(gate_cola, "_leer", side_effect=envolver(gate_cola._leer)):
            yield leidas

    def test_cincuenta_lanzamientos_abren_la_cola_a_lo_mas_una_vez(self):
        with self._contar_aperturas() as leidas, \
                mock.patch.object(lanzar, "_puerto", return_value=self.puerto):
            total, activos = wake_nucleo.vivos_en(self.root)
        self.assertEqual(len(leidas), 1)
        self.assertEqual(leidas, [self.gestion])
        # Ningun lanzamiento sin recibo cuenta por proceso: el doble no ve vivos.
        self.assertEqual((total, activos), (0, []))

    def test_una_linea_en_cola_da_vida_a_su_pedido_con_una_sola_apertura(self):
        ruta = os.path.join(self.gestion, ".sesiones", "gate-cola.jsonl")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": "G-1", "tipo": "entrega", "ticket": "T-7",
                                "request_id": "p7", "estado": "encolado"}) + "\n")
        with self._contar_aperturas() as leidas, \
                mock.patch.object(lanzar, "_puerto", return_value=self.puerto):
            total, activos = wake_nucleo.vivos_en(self.root)
        self.assertEqual(len(leidas), 1)
        self.assertEqual([e["id"] for e in activos], ["p7"])
        self.assertEqual(total, 1)
        # El predicado sigue funcionando suelto: abre la cola cuando nadie se la pasa.
        with self._contar_aperturas() as leidas2, \
                mock.patch.object(lanzar, "_puerto", return_value=self.puerto):
            self.assertEqual(wake_nucleo.estado_pedido(self.entradas[7], self.root), "vivo")
        leidas.extend(leidas2)
        self.assertEqual(len(leidas), 2)  # 1 de la pasada + 1 de la llamada suelta

    def test_predicado_con_cola_ya_leida_no_vuelve_a_abrir(self):
        fila = {"id": "G-1", "tipo": "entrega", "ticket": "T-7",
                "request_id": "p7", "estado": "encolado"}
        with mock.patch.object(gate_cola, "_leer") as leer, \
                mock.patch.object(lanzar, "_puerto", return_value=self.puerto):
            self.assertEqual(
                wake_nucleo.estado_pedido(self.entradas[7], self.root, pedidos=[fila]),
                "vivo")
        leer.assert_not_called()


if __name__ == "__main__":
    unittest.main()
