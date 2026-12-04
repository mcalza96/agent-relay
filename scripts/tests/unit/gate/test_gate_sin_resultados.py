"""Candado MERGE-INTERRUMPIDO-NO-ROJO: sin JUnit por infra es interrumpido.

Dobles en las costuras de la cola: ni suite, ni git, ni procesos reales.
Solo se usan las entradas públicas de `gate_cola` (`encolar`, `actualizar`,
`avanzar` y `main`).
"""
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock


import gate.queue as gate_cola  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


CAUSA = "gate sin resultados: JUnit declarado ausente, inválido o vacío"
DETALLE = f"sin-resultados: {CAUSA}"
MAIN = "50aebf438533"
HEAD = "4" * 40


class SinResultadosBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        self.root = os.path.join(self.gest, "inbox")
        os.makedirs(self.root)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n' % self.gest)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def tearDown(self):
        self.temp.cleanup()

    def pedido(self, **datos):
        base = dict(sha=HEAD, tipo="merge", etapa="merge", pr=951,
                    head=HEAD, root=self.root, quien="PM-urgencias")
        base.update(datos)
        return gate_cola.encolar(self.project, **base)

    def cambiar(self, id_gate, **campos):
        def aplicar(pedidos):
            return [p.update(**campos) for p in pedidos if p["id"] == id_gate]
        gate_cola.actualizar(self.gest, aplicar)

    def filas(self):
        vistas = []

        def capturar(pedidos):
            vistas.extend(dict(p) for p in pedidos)
            return []

        gate_cola.actualizar(self.gest, capturar)
        return vistas


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class InterrumpidoTest(SinResultadosBase):
    def _hijo_real(self, gestion, pedido):
        gate_cola.main(["ejecutar", gestion, pedido["id"]])
        fila = next(f for f in self.filas() if f["id"] == pedido["id"])
        return fila["veredicto"]["estado"], fila["veredicto"]["detalle"]

    def test_temporal_sin_junit_queda_interrumpido_y_reintenta_una_vez(self):
        pedido = self.pedido(main_sha=MAIN)
        with mock.patch.object(dw_gate, "verificar_head", lambda p: None), \
             mock.patch.object(gate_cola, "continuar_merge",
                               side_effect=ValueError(CAUSA)), \
             mock.patch.object(gate_cola, "_correr_hijo",
                               side_effect=self._hijo_real), \
             mock.patch.object(gate_cola, "_avisar"):
            gate_cola.avanzar(self.gest)
        filas = self.filas()
        original = next(f for f in filas if f["id"] == pedido["id"])
        self.assertEqual(original["veredicto"]["estado"], "interrumpido")
        self.assertIn("sin-resultados", original["veredicto"]["detalle"])
        self.assertIn(CAUSA, original["veredicto"]["detalle"])
        retries = [f for f in filas if f.get("reencolado_de") == pedido["id"]]
        self.assertEqual(len(retries), 1)
        self.assertEqual((retries[0]["pr"], retries[0]["head"],
                          retries[0]["main_sha"]), (951, HEAD, MAIN))
        self.assertEqual(len(filas), 2)

    def test_segundo_sin_resultados_no_tercer_intento_y_escala_una_vez_al_po(self):
        vieja = self.pedido(main_sha=MAIN)
        self.cambiar(vieja["id"], estado="interrumpido", detalle=DETALLE,
                     reintentos=0)
        reintento = self.pedido(main_sha=MAIN, reencolado=True, reintentos=1)
        enviados, vistos = [], set()

        def _enviar(root, clase, remitente, texto, **kw):
            enviados.append((clase, texto))
            vistos.add((kw.get("hecho"), kw.get("objeto"), kw.get("head")))
            return "M-1"

        def _visto(root, clase, objeto, head):
            return (clase, objeto, head) in vistos

        with mock.patch.object(gate_cola, "_correr_hijo",
                               side_effect=lambda g, p: ("interrumpido", DETALLE)), \
             mock.patch.object(ruteo, "enviar", side_effect=_enviar), \
             mock.patch.object(ruteo, "hecho_enviado", side_effect=_visto):
            gate_cola.avanzar(self.gest)
            self.cambiar(reintento["id"], estado="encolado")
            gate_cola.avanzar(self.gest)
        self.assertEqual(len(enviados), 1)
        self.assertEqual(enviados[0][0], "bloqueo")
        self.assertIn("interrumpido por infraestructura, reintentado",
                      enviados[0][1])
        self.assertIn("JUnit declarado ausente", enviados[0][1])
        self.assertIn("sin firma ni devolución al PM", enviados[0][1])
        self.assertNotIn("Pide autorización", enviados[0][1])
        self.assertNotIn("vuelve al PM", enviados[0][1])
        self.assertEqual([f["id"] for f in self.filas()],
                         [vieja["id"], reintento["id"]])

    def test_junit_con_fallos_sigue_rojo(self):
        filas = []
        resumen = {"tests": 2, "fallos": 1, "fallidos": 1, "errores": 0, "saltados": 0,
                   "flaky": 0, "nombres": ["mod.Clase > test_x"]}

        def _git(*args):
            if any(str(a).endswith("^{tree}") for a in args):
                return "ARBOL"
            if any("--git-common-dir" in str(a) for a in args):
                return self.gest
            return "TIP"

        with mock.patch.object(dw_gate, "_exigir_junit", lambda p: None), \
             mock.patch.object(dw_gate, "git", side_effect=_git), \
             mock.patch.object(dw_gate, "_commit", lambda p, s: "TIP"), \
             mock.patch.object(dw_gate, "_carga_1m", lambda: 0.0), \
             mock.patch.object(dw_gate, "_verdes", lambda *a, **k: False), \
             mock.patch.object(dw_gate, "_registrar_gate", lambda p, f: filas.append(f)), \
             mock.patch.object(dw_gate, "_verificar_gate",
                               return_value=(1, (resumen, []), "")), \
             mock.patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            with self.assertRaises(ValueError) as atrapada:
                dw_gate.gate(self.project, "SHA")
        self.assertIn("tests fallidos", str(atrapada.exception))
        self.assertEqual(filas[-1]["resultado"], "rojo")
        self.assertEqual(filas[-1]["fallos"], ["mod.Clase > test_x"])

    def test_caso_real_no_abre_intento_duplicado_por_el_mismo_triple(self):
        original = self.pedido(gate_base="50aebf438533")
        self.cambiar(original["id"], estado="interrumpido", detalle=DETALLE,
                     reintentos=0)
        primero = self.pedido(gate_base="50aebf438533", reencolado=True,
                             reintentos=1)
        ids = [original["id"], primero["id"]]
        with mock.patch.object(gate_cola, "_correr_hijo",
                               side_effect=lambda g, p: ("interrumpido", DETALLE)), \
             mock.patch.object(gate_cola, "_avisar"), \
             mock.patch.object(ruteo, "enviar", return_value="M-1"):
            gate_cola.avanzar(self.gest)
        self.assertEqual([f["id"] for f in self.filas()], ids)
        self.assertFalse(any(f.get("reencolado_de") == primero["id"]
                             for f in self.filas()))


if __name__ == "__main__":
    unittest.main()
