"""MERGE-SIN-SEGUNDA-REVISION: restored RUST-61 R4 pin (the rest maps to Rust).

`test_revisar_ok_sigue_disparando_merge_si_cumple` keeps the review-to-merge
handoff wired through the bridge; the brake cases live in
`crates/relay-engine/tests/revisar.rs`.
"""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import tests  # noqa: E402,F401 — guard de protocolo y aislamiento
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import approvals as aprobaciones; from worktree import review as revision  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

SHA = "a" * 40
SHA_NUEVO = "b" * 40
PR = 7
PEDIDO = "MERGE-SIN-SEGUNDA-REVISION--PM-urgencias--candado"
TICKET = "MERGE-SIN-SEGUNDA-REVISION"
PM = "PM-urgencias"
MOTIVO = "faltó evidencia"


@integracion
@lento('reaches the binary: revisar goes through request.review')
class MergeSinSegundaRevisionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8")
        ruta = self.gestion / ".sesiones/aprobaciones.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a", encoding="utf-8") as archivo:
            for sha in (SHA, SHA_NUEVO):
                for rol in ("po", "tecnica"):
                    archivo.write(json.dumps({"pr": PR, "sha": sha, "por": rol}) + "\n")
        self._recibo({"id": PEDIDO, "status": "delivered", "commit": SHA,
                      "pr": PR, "ticket": TICKET, "project": str(self.project)})
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": PEDIDO, "ticket": TICKET, "pm": PM,
                        "project": str(self.project)}) + "\n", encoding="utf-8")

    def _ruta(self):
        return self.root / ".lanzar" / f"{PEDIDO}.delivery"

    def _recibo(self, datos):
        self._ruta().write_text(json.dumps(datos), encoding="utf-8")

    def _revision(self, veredicto, commit, motivo=""):
        datos = json.loads(self._ruta().read_text(encoding="utf-8"))
        datos["revision"] = {"veredicto": veredicto, "commit": commit, "por": PM,
                             "motivo": motivo, "fecha": "2026-11-30T00:00:00+00:00"}
        self._recibo(datos)

    def _juzgar(self, sha=SHA):
        """('ok', firmas) o ('error', mensaje); en main el ValueError no es ERROR."""
        try:
            return "ok", aprobaciones.exigir(str(self.project), str(self.root),
                                             PR, sha, ui=True)
        except ValueError as exc:
            return "error", str(exc)

    def test_revisar_ok_sigue_disparando_merge_si_cumple(self):
        with patch.object(aprobaciones, "merge_si_cumple",
                          return_value={"estado": "merge-encolado"}) as merge:
            resultado = revision.revisar(str(self.root), PEDIDO, "ok", "", PM)
        self.assertEqual(merge.call_args.args, (str(self.root), PR))
        self.assertEqual(resultado["veredicto"], "ok")


if __name__ == "__main__":
    unittest.main()
