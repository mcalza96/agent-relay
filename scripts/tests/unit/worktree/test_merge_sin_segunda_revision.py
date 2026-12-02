"""MERGE-SIN-SEGUNDA-REVISION · la firma técnica basta para encolar; el PM conserva el freno.

Tres criterios sobre `exigir` sin reloj, git ni suite: sin `revisar` no hay espera;
`devuelve` vigente nombra al pedido y el motivo; `devuelve` sobre un commit anterior
no toca la entrega nueva. El cuarto candado conserva que `revisar ok` sigue
llamando a `merge_si_cumple`.

En main estos tests FALLAN por aserción, no por excepción: `_juzgar` devuelve el
ValueError viejo como valor, así que nunca se cuenta como ERROR de carga.
"""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import tests  # noqa: E402,F401 — guard de protocolo y aislamiento
from worktree import approvals as aprobaciones; from worktree import review as revision  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

SHA = "a" * 40
SHA_NUEVO = "b" * 40
PR = 7
PEDIDO = "MERGE-SIN-SEGUNDA-REVISION--PM-urgencias--candado"
TICKET = "MERGE-SIN-SEGUNDA-REVISION"
PM = "PM-urgencias"
MOTIVO = "faltó evidencia"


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

    def test_sin_revision_no_espera_al_pm(self):
        estado, resultado = self._juzgar()
        self.assertEqual(estado, "ok", resultado)
        self.assertEqual({f["por"] for f in resultado}, {"po", "tecnica"})

    def test_devuelve_vigente_bloquea_con_id_y_motivo(self):
        self._revision("devuelve", SHA, MOTIVO)
        estado, resultado = self._juzgar()
        self.assertEqual(estado, "error")
        self.assertEqual(resultado, f"el PM devolvió el pedido {PEDIDO}: {MOTIVO}")

    def test_devuelve_de_commit_anterior_no_bloquea_la_entrega_nueva(self):
        self._revision("devuelve", SHA, MOTIVO)
        datos = json.loads(self._ruta().read_text(encoding="utf-8"))
        datos["commit"] = SHA_NUEVO
        self._recibo(datos)
        estado, resultado = self._juzgar(SHA_NUEVO)
        self.assertEqual(estado, "ok", resultado)
        self.assertEqual({f["por"] for f in resultado}, {"po", "tecnica"})

    def test_revisar_ok_sigue_disparando_merge_si_cumple(self):
        with patch.object(aprobaciones, "merge_si_cumple",
                          return_value={"estado": "merge-encolado"}) as merge:
            resultado = revision.revisar(str(self.root), PEDIDO, "ok", "", PM)
        self.assertEqual(merge.call_args.args, (str(self.root), PR))
        self.assertEqual(resultado["veredicto"], "ok")


if __name__ == "__main__":
    unittest.main()
