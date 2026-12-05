"""RETRY-PERSISTE-RAMA R3: el registro conserva `rama_pr` y `pr_retry`.

E1: el módulo del test es el MISMO que usa producción. `nucleo.lanzar_modulo()`
carga `scripts/launcher/launch.py` por ruta bajo su nombre canónico; un
`import launcher.launch` aparte da otro objeto y su constante no sería la que
lee `_record_session_locked`. La identidad se afirma en el primer test.

E2: sin `_entry`, sin git, sin red y sin worktree real. La entrada se arma
directo como la deja `abrir_pr.reusar_rama` (`entry.update(...)`) y pasa por el
`_record_session_locked` real a un log temporal. Sobre la base sin el fix los
campos faltan y las aserciones fallan (FAIL); nunca hay AttributeError ni
ValueError de carga (ERROR).
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import messaging.mailbox as inbox  # noqa: E402
from worktree import state as nucleo  # noqa: E402

launch = nucleo.lanzar_modulo()  # objeto canónico de producción, no un alias aparte

PID = "ENTREGA-CLASE-POR-TICKET--PM-urgencias--20261129152910-17241"
TICKET = "ENTREGA-CLASE-POR-TICKET"
RAMA = "dev/CLASE-POR-TICKET--PM-urgencias--20261129150000-11111"
PR = 729
BASE = "0" * 40
CAMPOS = ("rama_pr", "branch", "pr_retry")


class PersisteRamaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        raiz = Path(self.tmp.name)
        self.root = raiz / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.gestion = raiz / "gestion"
        self.project = raiz / "app"
        self.project.mkdir()
        entrada = {
            "id": PID, "ticket": TICKET, "pm": "PM-urgencias", "retry": True,
            "prompt": "entrega el retry", "from": "PM-urgencias", "expected": "1",
            "title": "clase por ticket", "project": str(self.project),
            "directory": str(self.project / "wt"), "branch": "dev/" + PID,
            "base": BASE, "gestion": str(self.gestion), "isolation": 1,
            "linea": None, "harness": "opencode", "auto": False,
            "_path": str(self.root / f"{PID}.json"),
        }
        # Lo que `abrir_pr.reusar_rama` deja en la entrada (abrir_pr.py:92).
        entrada.update(rama_pr=RAMA, branch=RAMA, pr_retry=PR)
        self.entrada = entrada

    def _registro(self):
        launch._record_session_locked(str(self.root), dict(self.entrada), "ses_retry")
        registros = inbox.launch_records(str(self.root))
        self.assertEqual(len(registros), 1)
        return registros[0]

    def test_la_constante_afirmada_es_la_que_lee_produccion(self):
        """E1: `launch` es el módulo canónico y su constante es la de la función."""
        self.assertIs(launch, nucleo.lanzar_modulo())
        self.assertIs(launch._record_session_locked.__globals__, launch.__dict__)
        self.assertIs(
            getattr(launch, "CAMPOS_REGISTRO", None),
            launch._record_session_locked.__globals__.get("CAMPOS_REGISTRO"),
            "el CAMPOS_REGISTRO del test debe ser el que lee _record_session_locked",
        )

    def test_registro_persiste_rama_pr_y_pr_retry(self):
        registro = self._registro()
        for campo in CAMPOS:
            # `.get()`: sobre la base el campo falta y da FAIL, no ERROR.
            self.assertEqual(registro.get(campo), self.entrada[campo], campo)
        self.assertEqual(registro.get("rama_pr"), RAMA)
        self.assertEqual(registro.get("pr_retry"), PR)

    def test_el_lanzador_registra_la_sesion_del_dev(self):
        from core import hash_tree, session_archive
        (agent_relay := self.project / "wt" / ".agent-relay").mkdir(parents=True)
        [(agent_relay / nombre).write_text(nombre, encoding="utf-8") for nombre in hash_tree.ARCHIVOS_GENERADOS]
        self._registro()
        filas = [(f.get("rol"), f.get("hash")) for f in session_archive.registrados(str(self.gestion)) if f.get("sesion") == "ses_retry"]
        self.assertEqual(filas, [("dev", hash_tree.hash_archivos(agent_relay.parent))])


if __name__ == "__main__":
    unittest.main()
