"""Candados GATE-COLA-REEMPLAZO: una entrega nueva retira a la anterior.

Cubre el reemplazo por ticket en `encolar` (encolado y corriendo), el árbol rojo
conocido que no corre la suite (`rojo-cache`) y el retiro de la cola desde
`descartar`. Sin suites completas: todo con dobles en las costuras de la cola.
"""
import contextlib
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import inbox  # noqa: E402
from dw import cierre  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from dw import gate as dw_gate  # noqa: E402


class ColaBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(self.root)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % self.gest)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def tearDown(self):
        self.temp.cleanup()

    def encolo(self, sha, ticket="T-1", **kw):
        kw.setdefault("etapa", "entrega")
        return gate_cola.encolar(self.project, sha=sha, tipo="entrega",
                                 ticket=ticket, **kw)

    def filas(self):
        return {p["id"]: p for p in gate_cola._leer(self.gest)}


class ReemplazoTest(ColaBase):
    def test_dos_entregas_del_mismo_ticket_dejan_una_encolado(self):
        vieja = self.encolo("a" * 40, quien="PM-A")
        nueva = self.encolo("b" * 40, quien="PM-B")
        filas = self.filas()
        self.assertEqual(filas[vieja["id"]]["estado"], "reemplazado")
        self.assertEqual(filas[vieja["id"]]["reemplazado_por"], nueva["id"])
        self.assertEqual(filas[nueva["id"]]["estado"], "encolado")
        self.assertEqual(len([p for p in filas.values() if p["estado"] == "encolado"]), 1)

    def test_vieja_corriendo_termina_proceso_y_grupo(self):
        vieja = self.encolo("c" * 40, quien="PM-A")
        gate_cola._terminar(self.gest, vieja["id"], "corriendo", {"dueno": 4321})
        with mock.patch.object(gate_cola.os, "killpg") as grupo, \
             mock.patch.object(gate_cola.os, "kill") as proceso:
            nueva = self.encolo("d" * 40, quien="PM-B")
        self.assertEqual(grupo.call_args_list,
                         [mock.call(4321, gate_cola.signal.SIGKILL)])
        self.assertEqual(proceso.call_args_list,
                         [mock.call(4321, gate_cola.signal.SIGKILL)])
        self.assertEqual(self.filas()[vieja["id"]]["estado"], "reemplazado")
        self.assertEqual(self.filas()[nueva["id"]]["estado"], "encolado")

    def test_veredicto_tardio_no_resucita_la_reemplazada(self):
        vieja = self.encolo("e" * 40)
        self.encolo("f" * 40)
        final = gate_cola._terminar(self.gest, vieja["id"], "ok")
        self.assertEqual(final["estado"], "reemplazado")
        self.assertEqual(self.filas()[vieja["id"]]["estado"], "reemplazado")

    def test_ticket_distinto_o_sin_ticket_no_reemplaza(self):
        a = self.encolo("1" * 40, ticket="T-A")
        b = self.encolo("2" * 40, ticket="T-B")
        c = self.encolo("3" * 40, ticket=None)
        estados = [self.filas()[p["id"]]["estado"] for p in (a, b, c)]
        self.assertEqual(estados, ["encolado", "encolado", "encolado"])

    def test_solo_entregas_se_reemplazan(self):
        entrega = self.encolo("4" * 40)
        registro = gate_cola.encolar(self.project, sha="5" * 40, tipo="registro",
                                     ticket="T-1", etapa=None)
        self.assertEqual(self.filas()[entrega["id"]]["estado"], "encolado")
        self.assertEqual(self.filas()[registro["id"]]["estado"], "encolado")


class RojoCacheTest(ColaBase):
    def _pedido(self, sha="6" * 40, base=None):
        return {"project": self.project, "sha": sha, "ticket": "T-1",
                "root": self.root, "request_id": "R-1", "gate_base": base,
                "espera_s": 0.0, "tipo": "entrega"}

    def _git(self, repo, *args):
        if args[0] == "rev-parse":
            return "arbol-rojo"
        if args[0] == "merge-base":
            return "base-roja"
        return ""

    def test_arbol_rojo_sobre_la_misma_base_no_corre(self):
        roja = {"tree": "arbol-rojo", "gate_base": "base-roja",
                "resultado": "rojo", "modo": "completa",
                "tests": {"corridos": 12, "fallidos": 1, "errores": 0, "saltados": 0},
                "fallos": ["tests.test_x"], "sha": "7" * 40}
        with mock.patch.object(dw_entrega, "pedido_vivo", return_value={}), \
             mock.patch.object(dw_gate, "git", side_effect=self._git), \
             mock.patch.object(dw_gate, "con_main", side_effect=lambda p, sha: sha), \
             mock.patch.object(dw_gate, "_filas_gate", return_value=[roja]), \
             mock.patch.object(dw_gate, "_registrar_gate") as registrar, \
             mock.patch.object(dw_gate, "_gate_registro") as registro:
            estado, detalle = gate_cola._ejecutar_entrega(self._pedido())
        registro.assert_not_called()
        self.assertEqual(estado, "rojo-cache")
        self.assertIn("tests.test_x", detalle)
        fila = registrar.call_args[0][1]
        self.assertEqual(fila["resultado"], "rojo-cache")
        self.assertEqual(fila["fallos"], ["tests.test_x"])
        self.assertEqual(fila["tree"], "arbol-rojo")
        self.assertEqual(fila["gate_base"], "base-roja")

    def test_otra_base_si_corre_la_suite(self):
        # Otra base ⇒ otro árbol: el fusionado incluye la base (rojo_por_arbol
        # distingue por tree, no por gate_base).
        roja = {"tree": "arbol-otro", "gate_base": "otra-base",
                "resultado": "rojo", "modo": "completa",
                "tests": {"corridos": 12, "fallidos": 1, "errores": 0, "saltados": 0},
                "fallos": ["tests.test_x"]}
        with mock.patch.object(dw_entrega, "pedido_vivo", return_value={}), \
             mock.patch.object(dw_gate, "git", side_effect=self._git), \
             mock.patch.object(dw_gate, "con_main", side_effect=lambda p, sha: sha), \
             mock.patch.object(dw_gate, "_filas_gate", return_value=[roja]), \
             mock.patch.object(dw_gate, "_registrar_gate"), \
             mock.patch.object(dw_gate, "_gate_registro", return_value="arbol-rojo") as registro, \
             mock.patch.object(dw_entrega, "completar"):
            estado, _ = gate_cola._ejecutar_entrega(self._pedido())
        registro.assert_called_once()
        self.assertEqual(estado, "ok")


class DescartarTest(ColaBase):
    def test_retirar_pedido_saca_encolado_y_corriendo(self):
        encolado = self.encolo("8" * 40, ticket="R-2", request_id="R-2", root=self.root)
        corriendo = self.encolo("9" * 40, ticket="R-3", request_id="R-3", root=self.root)
        gate_cola._terminar(self.gest, corriendo["id"], "corriendo", {"dueno": 999})
        with mock.patch.object(gate_cola.os, "killpg"):
            ids = gate_cola.retirar_pedido(self.gest, self.root, "R-2")
        self.assertEqual(ids, [encolado["id"]])
        self.assertEqual([p["id"] for p in gate_cola._leer(self.gest)],
                         [corriendo["id"]])

    def test_descartar_enganca_el_retiro_de_la_cola(self):
        pedido = self.encolo("a" * 40, request_id="R-4", root=self.root)
        with mock.patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()), \
             mock.patch.object(cierre, "_entry",
                               side_effect=ValueError("pedido sin lanzamiento único registrado")), \
             mock.patch.object(cierre, "_descartar_pendiente",
                               return_value={"id": "R-4", "status": "descartado"}):
            cierre.descartar(self.root, "R-4", "ya no sirve", "")
        self.assertNotIn(pedido["id"], [p["id"] for p in gate_cola._leer(self.gest)])


if __name__ == "__main__":
    unittest.main()
