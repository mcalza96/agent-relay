"""MOTOR-RETENER: `retenido` frena la integración del motor hasta `soltar`.

Todo con dobles: recibos en un temporal, sin git, gate ni procesos reales.
Candados: la decisión vive en `integrable.exigir` (una sola llamada en
`integrate`), el campo lo escriben solo `retener`/`soltar` vía `transicionar`,
y `soltar` despierta al consumidor del motor si el módulo existe.
"""
import contextlib
import inspect
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

AQUI = Path(__file__).resolve().parents[2]

from worktree import lines as lineas; from worktree import state as nucleo; from worktree import transition as transicion  # noqa: E402
import cli.dev_worktree as dev_worktree  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402

PID = "T-RET--PM-test--001"
SHA = "a" * 40


class MotorRetenerTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.proyecto = base / "app"
        self.proyecto.mkdir()
        self.entry = {"id": PID, "project": str(self.proyecto), "ticket": "T-RET",
                      "pm": "PM-test", "linea": "L"}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(lineas, "_entry", lambda root, rid: dict(self.entry)).start()
        self.despierta = patch("worktree.engine.despertar").start()
        self.suelto = patch("core.projects.suelto").start()

    def recibo(self, **campos):
        datos = {"id": PID, "project": str(self.proyecto), "status": "delivered",
                 "commit": SHA, **campos}
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)

    def leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text())

    def integrar_doble(self):
        """`integrate` hasta el final sin git: la integra queda en el recibo."""
        pila = contextlib.ExitStack()
        pila.enter_context(patch.object(lineas, "_idle"))
        pila.enter_context(patch.object(lineas, "line",
                                       return_value={"linea": "L", "directory": str(self.proyecto)}))
        pila.enter_context(patch.object(lineas, "_pr_de_linea", return_value=None))
        pila.enter_context(patch.object(lineas, "_commit", return_value=SHA))
        pila.enter_context(patch.object(lineas, "_ancestor", return_value=True))
        pila.enter_context(patch.object(lineas, "git", return_value="b" * 40))
        pila.enter_context(patch.object(lineas, "_aplicado_en_linea", return_value=(None, "fuera")))
        return pila

    def test_retenido_no_integra(self):
        self.recibo(retenido="esperando al dueño")
        # `_idle` está detrás de la decisión: si se alcanza, se integró.
        with patch.object(lineas, "_idle", side_effect=AssertionError("integró con retenido")):
            with self.assertRaisesRegex(ValueError, "retenido: esperando al dueño"):
                lineas.integrate(self.root, PID, "")
        self.assertEqual(self.leer()["status"], "delivered")
        self.assertEqual(self.leer()["retenido"], "esperando al dueño")
        self.assertNotIn("linea_integrada", self.leer())

    def test_soltar_deja_integrar(self):
        from worktree import integrable as integrable  # módulo nuevo: se importa aquí para que la base falle aquí
        self.recibo(retenido="esperando al dueño")
        integrable.soltar(self.root, PID)
        self.assertNotIn("retenido", self.leer())
        self.suelto.assert_called_once_with("motor", self.root)
        with self.integrar_doble():
            integrado = lineas.integrate(self.root, PID, "")
        self.assertEqual(integrado["linea_integrada"], "b" * 40)
        self.assertEqual(self.leer()["linea_integrada"], "b" * 40)
        self.assertNotIn("retenido", self.leer())

    def test_retener_pasa_por_transicionar(self):
        from worktree import integrable as integrable  # módulo nuevo: se importa aquí para que la base falle aquí
        with self.assertRaisesRegex(ValueError, "falta una entrega con commit"):
            integrable.retener(self.root, PID, "motivo")
        self.recibo(status="closed")
        with self.assertRaisesRegex(ValueError, "el recibo está en «closed»"):
            integrable.retener(self.root, PID, "motivo")
        self.recibo()
        with patch.object(integrable, "transicionar", side_effect=transicion.transicionar) as escribir:
            integrable.retener(self.root, PID, "motivo")
        escribir.assert_called_once_with(self.root, PID, None, retenido="motivo")
        self.assertEqual(self.leer()["retenido"], "motivo")
        self.assertEqual(self.leer()["status"], "delivered")

    def test_cli_retener_y_soltar(self):
        from worktree import integrable as integrable  # módulo nuevo: se importa aquí para que la base falle aquí
        self.recibo()
        self.assertEqual(dev_worktree.main(
            ["retener", self.root, "--pedido", PID, "--motivo", "esperando al dueño"]), 0)
        self.assertEqual(self.leer()["retenido"], "esperando al dueño")
        self.assertEqual(self.leer()["status"], "delivered")
        self.assertEqual(dev_worktree.main(["soltar", self.root, "--pedido", PID]), 0)
        self.assertNotIn("retenido", self.leer())
        self.assertEqual(self.leer()["status"], "delivered")

    def test_integrate_llama_a_exigir_una_vez(self):
        codigo = inspect.getsource(lineas.integrate)
        self.assertEqual(codigo.count("integrable.exigir("), 1)
        self.assertLess(codigo.index("solo una entrega pendiente"),
                        codigo.index("integrable.exigir("))

    def test_soltar_sin_modulo_motor_no_despierta(self):
        """Candado determinista: el motor ausente se dobla en la importación, no en `sys.modules`."""
        from worktree import integrable as integrable
        self.recibo(retenido="motivo")
        self.suelto.reset_mock()
        importar = __import__

        def sin_motor(nombre, *args, **kwargs):
            if nombre == "worktree.engine":
                raise ImportError("motor ausente (doble del test)")
            return importar(nombre, *args, **kwargs)

        with patch("builtins.__import__", side_effect=sin_motor):
            integrable.soltar(self.root, PID)
        self.assertNotIn("retenido", self.leer())
        self.suelto.assert_not_called()


if __name__ == "__main__":
    unittest.main()
