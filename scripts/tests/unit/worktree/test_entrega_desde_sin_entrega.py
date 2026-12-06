"""ENTREGA-DESDE-SIN-ENTREGA: un recibo caído a `sin_entrega` vuelve a `en_gate`.

Semilla del ticket Rust equivalente `RUST-ENTREGA-DESDE-SIN-ENTREGA` (M-2792).
`entregar` se ejerce de verdad (deliver → encolar → transicionar) con dobles
para git, la proyección Rust y el despertar: sin red, sin login, sin binario.
En la base los dos casos fallan por aserción, no por error de import.
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
from config_fixture import config_local  # noqa: E402
from worktree import delivery as entrega  # noqa: E402
from worktree import engine as motor  # noqa: E402
from messaging import store as tienda  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HEAD = "a" * 40
AJENO = "b" * 40


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class EntregaDesdeSinEntregaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.worktree = base / "wt-dev"
        self.project.mkdir()
        self.worktree.mkdir()
        self.gestion = base / "gestion"
        inbox = self.gestion / "inbox"
        (inbox / ".lanzar").mkdir(parents=True)
        self.root = str(inbox)
        config_local(str(self.project)).write_text(
            'gestion = "%s"\n' % self.gestion, encoding="utf-8")
        self.pid = "T-1--PM-urgencias--001"
        self._recibo_inicial()

        def escribir(root, ruta, vigente):
            # Misma proyección que el escritor Rust: claves privadas fuera y archivo escrito.
            datos = {k: v for k, v in vigente.items() if not k.startswith("_")}
            Path(ruta).write_text(json.dumps(datos), encoding="utf-8")
            return datos

        dobles = (
            mock.patch.object(gate_cola, "despertar", return_value=None),
            mock.patch.object(motor, "despertar", return_value=None),
            mock.patch.object(tienda, "_proyectar", side_effect=escribir),
            mock.patch("worktree.state.git", return_value=HEAD),
        )
        for doble in dobles:
            doble.start()
            self.addCleanup(doble.stop)

    def _recibo_inicial(self, **campos):
        datos = {"id": self.pid, "project": str(self.project),
                 "directory": str(self.worktree), "base": "c" * 40,
                 "status": "sin_entrega", "ticket": "T-1"}
        datos.update(campos)
        (Path(self.root) / ".lanzar" / (self.pid + ".delivery")).write_text(
            json.dumps(datos), encoding="utf-8")

    def _leer(self):
        ruta = Path(self.root) / ".lanzar" / (self.pid + ".delivery")
        return json.loads(ruta.read_text(encoding="utf-8"))

    def _entry(self):
        return {"id": self.pid, "project": str(self.project), "base": "c" * 40,
                "gestion": str(self.gestion), "directory": str(self.worktree),
                "branch": "dev/T-1", "session": "ses-T-1", "ticket": "T-1",
                "pm": "PM-urgencias"}

    def _entregar(self, commit):
        """La ruta real de `entregar`; las validaciones de contenido van dobladas."""
        dobles = (
            mock.patch.object(entrega, "_validar_entrega",
                              return_value=(self._entry(), commit)),
            mock.patch.object(entrega, "_recibo_previo", return_value=None),
            mock.patch.object(entrega._tempranas, "exigir", return_value=None),
            mock.patch.object(entrega, "git", return_value="arbol"),
            mock.patch.object(entrega._evidencia, "evidencia_verde", return_value=None),
            mock.patch.object(entrega._gate, "_verdes", return_value=False),
        )
        for doble in dobles:
            doble.start()
        try:
            return entrega.deliver(self.root, self.pid, commit, str(self.worktree))
        finally:
            for doble in reversed(dobles):
                doble.stop()

    def test_commit_del_worktree_vuelve_a_en_gate(self):
        """M-2879: el mismo commit del worktree se entrega sin relanzar un retry."""
        try:
            resultado = self._entregar(HEAD)
        except ValueError as exc:
            self.fail("entregar desde sin_entrega rechazó el commit del worktree: " + str(exc))
        self.assertEqual(resultado["status"], "gate-encolado")
        self.assertEqual(self._leer()["status"], "en_gate")
        # `_commit` es privado: el recibo no guarda un commit nuevo.
        self.assertNotIn("commit", self._leer())

    def test_commit_ajeno_sigue_rechazado(self):
        """El puente de vuelta no abre la puerta a un commit de otro worktree."""
        try:
            self._entregar(AJENO)
        except ValueError as exc:
            self.assertIn("worktree", str(exc))
        else:
            self.fail("entregar desde sin_entrega aceptó un commit ajeno al worktree")
        self.assertEqual(self._leer()["status"], "sin_entrega")
        self.assertNotIn("commit", self._leer())


if __name__ == "__main__":
    unittest.main()
