"""MOTOR-AVANZAR: un motor bajo `consumidor` avanza el pedido entregado a integrado, sin PM.

Todo con dobles: ni consumidores, ni devs, ni integraciones reales.
"""
import json
import re
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

import messaging.mailbox as inbox  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import lines as lineas; from worktree import state as nucleo; from worktree import register as registro; from worktree import transition as transicion  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[3]
SHA = "a" * 40
PID = "T-1--PM-test--001"


def _importa_motor():
    import worktree.engine as motor
    return motor


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class MotorAvanzarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        self.proyecto = base / "proj"
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (self.proyecto / ".agent-relay").mkdir(parents=True)
        self.entry = {"id": PID, "pm": "PO", "ticket": "T-1", "linea": "L",
                      "project": str(self.proyecto)}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        self.p_despierta = patch("worktree.engine.despertar")
        self.despierta = self.p_despierta.start()
        self.motor = _importa_motor()

    def _enciende(self, valor="true"):
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(f"motor = {valor}\n")

    def _recibo(self, **campos):
        datos = {"id": PID, "project": str(self.proyecto), "status": "delivered",
                 "commit": SHA, **campos}
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)

    def _leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text())

    def _encargos(self):
        ruta = Path(inbox.path_of(self.root, "PO"))
        return [m for m in inbox.parse(ruta.read_text()) if m.text.startswith("[encargo]")] \
            if ruta.exists() else []

    def _integrar_doble(self):
        def integra(root, rid, db):
            transicion.transicionar(root, rid, linea_integrada="b" * 40)
        return patch.object(lineas, "integrate", side_effect=integra)

    def test_entregado_se_integra_solo(self):
        self._enciende()
        self._recibo()
        with self._integrar_doble() as integra, \
                patch("worktree.engine_integrate._espera", return_value=False):
            self.assertTrue(self.motor.avanzar(self.root))
        integra.assert_called_once_with(self.root, PID, "")
        self.assertEqual(self._leer()["linea_integrada"], "b" * 40)

    def test_apagado_no_hace_nada(self):
        self._recibo()
        with self._integrar_doble() as integra, \
                patch("worktree.engine_integrate._espera", return_value=False):
            self.assertFalse(self.motor.avanzar(self.root))
            self._enciende("false")
            self.assertFalse(self.motor.avanzar(self.root))
        integra.assert_not_called()
        self.assertNotIn("linea_integrada", self._leer())

    def test_idempotente(self):
        self._enciende()
        self._recibo()
        with self._integrar_doble() as integra, \
                patch("worktree.engine_integrate._espera", return_value=False), \
                patch("worktree.engine_register.aplica", return_value=False):
            self.motor.avanzar(self.root)
            self.assertFalse(self.motor.avanzar(self.root))
        self.assertEqual(integra.call_count, 1)
        self.assertEqual(self._encargos(), [])

    def test_pedido_sin_linea_se_registra_por_pedido(self):
        self._enciende()
        self._recibo()
        self.entry.pop("linea")
        registrados = []

        def registrar(root, pid, pr, sha, *, via_linea):
            registrados.append((pid, pr, sha, via_linea))

        with self._integrar_doble() as integra, \
                patch.object(abrir_pr, "asegurar", return_value=(17, SHA)), \
                patch.object(registro, "register_pr", side_effect=registrar):
            self.assertTrue(self.motor.avanzar(self.root))
        integra.assert_not_called()
        self.assertEqual(registrados, [(PID, 17, SHA, False)])

    def test_rechazo_es_una_sola_excepcion(self):
        self._enciende()
        self._recibo()
        with patch.object(lineas, "integrate", side_effect=ValueError("conflicto al integrar")), \
                patch("worktree.engine_integrate._espera", return_value=False):
            self.motor.avanzar(self.root)
            self.motor.avanzar(self.root)
        exc = self._leer()["excepcion"]
        self.assertEqual(exc, {"regla": "integrar", "motivo": "conflicto al integrar", "commit": SHA})
        self.assertEqual(len(self._encargos()), 1)

    def test_excepcion_se_quita_al_cambiar_el_commit(self):
        self._enciende()
        self._recibo(excepcion={"regla": "integrar", "motivo": "x", "commit": "c" * 40})
        with self._integrar_doble(), patch("worktree.engine_integrate._espera", return_value=False):
            self.motor.avanzar(self.root)
        self.assertNotIn("excepcion", self._leer())

    def test_linea_congelada_espera_sin_encargo(self):
        self._enciende()
        self._recibo()
        with self._integrar_doble() as integra, \
                patch.object(lineas, "_pr_de_linea", return_value=7), \
                patch.object(lineas, "_corrige_devuelto", return_value=False):
            self.assertFalse(self.motor.avanzar(self.root))
        integra.assert_not_called()
        self.assertNotIn("excepcion", self._leer())
        self.assertEqual(self._encargos(), [])

    def test_retenido_se_salta(self):
        self._enciende()
        self._recibo(retenido=True)
        with self._integrar_doble() as integra, \
                patch("worktree.engine_integrate._espera", return_value=False):
            self.assertFalse(self.motor.avanzar(self.root))
        integra.assert_not_called()

    def test_transicionar_despierta_al_motor(self):
        self._recibo(status="delivered")
        fuera = []

        def despierta(root, proyecto=None):
            with inbox.launch_lock(root):  # ValueError si el hilo aún lo tiene
                fuera.append(root)
            raise RuntimeError("el aviso falla")

        self.despierta.side_effect = despierta
        transicion.transicionar(self.root, PID, "delivered", pr=5)
        self.assertEqual(fuera, [self.root])
        self.assertEqual(self.despierta.call_count, 1)
        self.assertEqual(self._leer()["pr"], 5)

    def test_despertar_solo_con_el_motor_encendido(self):
        self.p_despierta.stop()
        self._recibo()
        with patch("worktree.engine.proyectos.suelto") as suelto:
            transicion.transicionar(self.root, PID, "delivered", pr=1)
            suelto.assert_not_called()
            self.motor.despertar(self.root)
            suelto.assert_not_called()
            self._enciende()
            transicion.transicionar(self.root, PID, "delivered", pr=2)
            suelto.assert_called_once_with("motor", self.root)
            suelto.reset_mock()
            self.motor.despertar(self.root)  # sin proyecto: lo resuelve por los recibos
            suelto.assert_called_once_with("motor", self.root)

    def test_el_motor_usa_la_primitiva(self):
        fuente = (SCRIPTS / "worktree/engine.py").read_text(encoding="utf-8")
        for prohibido in ("subprocess", "Popen", "launchctl", "time.sleep"):
            self.assertNotIn(prohibido, fuente)
        self.assertIn("consumidor.correr", fuente)
        self.assertIn("proyectos.suelto", fuente)

    def test_regla_nueva_no_edita_el_motor(self):
        self._enciende()
        self._recibo()
        reglas = Path(self.tmp.name) / "reglas"
        reglas.mkdir()
        marca = Path(self.tmp.name) / "marca"
        for nombre, orden in (("motor_tarde", 20), ("motor_prueba", 5)):
            (reglas / f"{nombre}.py").write_text(textwrap.dedent(f"""
                ORDEN = {orden}
                def aplica(root, entry, data):
                    return True
                def avanzar(root, entry, data):
                    open({str(marca)!r}, "a").write({nombre!r})
            """))
        self.assertTrue(self.motor.avanzar(self.root, directorio=str(reglas)))
        self.assertEqual(marca.read_text(), "motor_prueba")


@integracion
class MotorDescubreReglasTest(unittest.TestCase):
    def test_integrar_esta_descubierta(self):
        motor = _importa_motor()
        self.assertIn("dw.motor_integrar", [m.__name__ for m in motor.reglas()])

    def test_ningun_nombre_de_harness_en_el_motor(self):
        for ruta in (SCRIPTS / "worktree/engine.py", SCRIPTS / "worktree/engine_integrate.py"):
            self.assertIsNone(re.search(r"opencode|codex|claude", ruta.read_text(), re.I), str(ruta))


if __name__ == "__main__":
    unittest.main()
