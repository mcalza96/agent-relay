"""RETRY-PERSISTE-RAMA R2: round-trip real por `_record_session_locked`.

Dobles: `rama_de_pr` y `_binding`; sin git, red ni worktree real. `reusar_rama`,
`_record_session_locked`, `inbox.launch_records` y `nucleo._entry` son reales.
Las aserciones usan `.get()` y `self.fail()` para que, sobre la base sin el fix,
un campo perdido sea FAIL de aserción y nunca ERROR de carga.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import inbox  # noqa: E402
import launcher.launch as launch  # noqa: E402
from dw import abrir_pr, nucleo  # noqa: E402

CANDADO_GLOBAL = True
MOTIVO_GLOBAL = "candado del registro de lanzamiento: cubre a abrir_pr y a entregar"
PID = "ENTREGA-CLASE-POR-TICKET--PM-urgencias--20261129152910-17241"
TICKET = "ENTREGA-CLASE-POR-TICKET"
VIEJO = "CLASE-POR-TICKET--PM-urgencias--20261129150000-11111"
RAMA = f"dev/{VIEJO}"
PR = 729
BASE = "0" * 40


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        self.root = raiz / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.gestion = raiz / "gestion"
        self.project = raiz / "app"
        self.project.mkdir()
        self.addCleanup(patch.stopall)

    def _entrada(self):
        directorio, branch = nucleo._location(str(self.project), PID)
        return {"id": PID, "ticket": TICKET, "pm": "PM-urgencias", "retry": True,
                "prompt": "entrega el retry", "from": "PM-urgencias", "expected": "1",
                "title": "clase por ticket", "project": str(self.project),
                "directory": directorio, "branch": branch, "base": BASE,
                "gestion": str(self.gestion), "isolation": 1, "linea": None,
                "harness": "opencode", "auto": False,
                "_path": str(self.root / f"{PID}.json")}

    def _con_rama_de_pr(self, entrada):
        """reusar_rama real contra un recibo con PR abierta, sin git ni red."""
        with patch.object(abrir_pr, "rama_de_pr", return_value=(RAMA, PR)):
            return abrir_pr.reusar_rama(str(self.root), entrada)

    def _registrar(self, entrada):
        launch._record_session_locked(str(self.root), entrada, "ses_retry")
        registros = inbox.launch_records(str(self.root))
        self.assertEqual(len(registros), 1)
        return registros[0]


class PersisteRamaTest(Base):
    def test_todo_campo_que_abrir_pr_escribe_sobrevive_al_registro(self):
        entrada = self._con_rama_de_pr(self._entrada())
        registro = self._registrar(entrada)
        # `.get()`: si el registro pierde el campo, falla la aserción (FAIL),
        # no el acceso a una clave ausente (ERROR) sobre la base sin el fix.
        for campo in ("rama_pr", "branch", "pr_retry"):
            self.assertEqual(registro.get(campo), entrada[campo], campo)
        self.assertEqual(registro.get("rama_pr"), RAMA)
        self.assertEqual(registro.get("pr_retry"), PR)
        self.assertEqual(registro.get("branch"), RAMA)

    def test_caso_m1904_la_validacion_de_retry_pasa_con_la_rama_registrada(self):
        entrada = self._con_rama_de_pr(self._entrada())
        registro = self._registrar(entrada)
        with patch.object(nucleo, "_binding", return_value=str(self.project)):
            try:
                validada = nucleo._entry(str(self.root), PID)
            except ValueError as exc:
                self.fail(f"entregar rechazó el retry con la rama registrada: {exc}")
        # Sobre la base `_entry` no llega aquí: `self.fail` ya dejó un FAIL.
        for campo in ("rama_pr", "branch", "pr_retry"):
            self.assertEqual(validada.get(campo), entrada[campo], campo)
        self.assertEqual(validada, registro)

    def test_sin_rama_pr_registrada_sigue_rechazando_el_worktree(self):
        """El candado sigue vivo: perder rama_pr debe volver a rechazar, no a aprobar."""
        self._registrar(self._con_rama_de_pr(self._entrada()))
        log = self.root / ".lanzar" / "log"
        fila = json.loads(log.read_text().splitlines()[-1])
        fila.pop("rama_pr", None)
        log.write_text(json.dumps(fila) + "\n")
        with patch.object(nucleo, "_binding", return_value=str(self.project)):
            with self.assertRaisesRegex(ValueError,
                                       "pedido sin worktree administrado verificable"):
                nucleo._entry(str(self.root), PID)


if __name__ == "__main__":
    unittest.main()
