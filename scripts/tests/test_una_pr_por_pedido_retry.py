"""UNA-PR-POR-PEDIDO-RETRY: un retry de un retry reusa la rama y la PR.

Todo con dobles: no hay red, no hay git real nuevo y no hay harness. Se usan las
primitivas reales (`transicionar`, `_record_session`, `rama_de_pr`, `reusar_rama`)
sobre recibos de una gestión temporal; solo se dobla `motor.despertar` para que
ninguna transición despierte al fondo.

C1: R1, R2 y R3 resuelven la misma rama/PR aunque R1 y R2 pasen a `superseded`.
C2: el recibo `lanzado` nace con `ticket` y `pm`, con y sin `--retry`.

Sobre la base sin el fix, R2/R3 nacen sin `ticket`: cuando R1 pasa a
`superseded`, `rama_de_pr` no halla recibo vivo y R3 abre rama/PR nueva; los
tests dan FAIL, no ERROR de carga. El lanzador se toma de `nucleo.lanzar_modulo()`
en cada prueba, sin cachear un alias que otro test pueda reemplazar.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import state as nucleo; from worktree import transition as transicion  # noqa: E402

TICKET = "UNA-PR-POR-PEDIDO-RETRY"
PM = "PM-ejecutable"
PR = 762
RAMA = "dev/UNA-PR-POR-PEDIDO-RETRY--PM-ejecutable--20261129181100-10001"
BASE = "0" * 40
HEAD0, HEAD1, HEAD2 = "a" * 40, "b" * 40, "c" * 40
R1 = f"{TICKET}--{PM}--20261129180100-10001"
R2 = f"{TICKET}--{PM}--20261129181100-10002"
R3 = f"{TICKET}--{PM}--20261129182100-10003"


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class UnaPrPorPedidoRetryTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="una-pr-por-pedido-retry-")
        self.addCleanup(tmp.cleanup)
        raiz = Path(tmp.name)
        self.root = str(raiz / "gestion" / "inbox")
        (raiz / "gestion" / "inbox" / ".lanzar").mkdir(parents=True)
        self.gestion = raiz / "gestion"
        self.project = raiz / "app"
        self.project.mkdir()
        self.addCleanup(mock.patch.stopall)
        mock.patch.object(motor, "despertar", return_value=None).start()

    def _entry(self, pid, *, retry):
        """Pedido tal como llega a `_record_session` (sin `rama_pr` ni `pr_retry`)."""
        entrada = {
            "id": pid, "pm": PM, "ticket": TICKET, "prompt": f"TO: dev {TICKET}\nretry\n",
            "from": PM, "expected": f"reports/{TICKET}.md", "retry": retry,
            "title": TICKET, "project": str(self.project),
            "directory": str(self.project / ("wt-" + pid)), "branch": "dev/" + pid,
            "base": BASE, "gestion": str(self.gestion), "isolation": 1,
            "linea": None, "harness": "opencode", "auto": False,
            "_path": str(Path(self.root) / ".lanzar" / (pid + ".json.claim")),
        }
        # Sin archivo de cola: `transicionar` no materializa un estado migado
        # desde el claim, que es lo que haría fallar `None → lanzado`.
        return entrada

    def _launch(self):
        """El lanzador canónico al momento de correr, sin cachear el módulo:
        otro test puede registrar `launcher.launch` después de importar este."""
        return nucleo.lanzar_modulo()

    def _recibo(self, pid):
        return json.loads(nucleo.receipt(self.root, pid).read_text())

    def _encolado(self, pid, entrada):
        """Lo que `inbox.lanzar` escribe al encolar (sin `--retry`)."""
        datos = {k: entrada[k] for k in self._launch().CAMPOS_REGISTRO
                 if k in entrada and k not in ("id", "rama_pr", "pr_retry")}
        transicion.transicionar(self.root, pid, "encolado", **datos)

    def _vuelo(self, pid):
        """Doble de la migración: el pedido en vuelo se materializa con SOLO
        `status=encolado` (sin ticket ni pm), como el claim del que nace el
        retry. `_record_session` es quien debe completar los datos."""
        transicion.transicionar(self.root, pid, "encolado")

    def _entregado(self, pid, head):
        transicion.transicionar(self.root, pid, "delivered", commit=head,
                                pr=PR, pr_branch=RAMA, pr_head=head,
                                pr_repo="owner/app", pr_title=TICKET)

    def _supersede(self, anterior, posterior):
        transicion.transicionar(self.root, anterior, "superseded",
                                superseded_by=posterior)

    def test_modulo_de_produccion_es_el_que_prueba(self):
        modulo = self._launch()
        self.assertTrue(str(Path(modulo.__file__)).endswith("launcher/launch.py"))
        self.assertIs(modulo._record_session.__globals__, modulo.__dict__)
        self.assertIs(modulo._record_session_locked.__globals__, modulo.__dict__)

    def test_recibo_lanzado_con_retry_nace_con_ticket_y_pm(self):
        # `--retry` no crea recibo `encolado`: nace aquí, con los datos del pedido.
        self._encolado(R1, self._entry(R1, retry=False))
        transicion.transicionar(self.root, R1, "lanzado")
        self._entregado(R1, HEAD0)
        entrada = self._entry(R2, retry=True)
        self._vuelo(R2)  # recibo sin datos, tal como nace el retry
        abrir_pr.reusar_rama(self.root, entrada)
        self.assertEqual(entrada["pr_retry"], PR)
        self.assertEqual(entrada["branch"], RAMA)

        self.assertEqual(self._launch()._record_session(self.root, entrada, "ses_2"), "ses_2")
        recibo = self._recibo(R2)
        self.assertEqual(recibo["status"], "lanzado")
        self.assertEqual(recibo["ticket"], TICKET)
        self.assertEqual(recibo["pm"], PM)
        self.assertIs(recibo["retry"], True)
        self.assertEqual(recibo["rama_pr"], RAMA)
        self.assertEqual(recibo["pr_retry"], PR)
        registro = inbox.launch_records(self.root)
        self.assertEqual(len(registro), 1)
        self.assertEqual((registro[0]["ticket"], registro[0]["pm"]), (TICKET, PM))
        self.assertEqual(registro[0]["session"], "ses_2")

    def test_recibo_lanzado_sin_retry_conserva_ticket_y_pm(self):
        entrada = self._entry(R1, retry=False)
        self._encolado(R1, entrada)  # `inbox.lanzar` ya lo creó con ticket/pm
        self.assertEqual(self._recibo(R1)["ticket"], TICKET)

        self._launch()._record_session(self.root, entrada, "ses_1")
        recibo = self._recibo(R1)
        self.assertEqual(recibo["status"], "lanzado")
        self.assertEqual(recibo["ticket"], TICKET)
        self.assertEqual(recibo["pm"], PM)
        self.assertIs(recibo["retry"], False)

    def test_r1_r2_r3_reutilizan_la_misma_rama_y_pr(self):
        # R1: entrega original con PR registrada.
        self._encolado(R1, self._entry(R1, retry=False))
        transicion.transicionar(self.root, R1, "lanzado")
        self._entregado(R1, HEAD0)
        self.assertEqual(abrir_pr.rama_de_pr(self.root, TICKET), (RAMA, PR))

        # R2: retry de R1. El recibo en vuelo no trae datos; `_record_session`
        # se los pone y así reusa la PR de R1.
        entrada2 = self._entry(R2, retry=True)
        self._vuelo(R2)
        abrir_pr.reusar_rama(self.root, entrada2)
        self.assertEqual((entrada2["rama_pr"], entrada2["branch"], entrada2["pr_retry"]),
                         (RAMA, RAMA, PR))
        self._launch()._record_session(self.root, entrada2, "ses_2")
        self.assertEqual((self._recibo(R2)["ticket"], self._recibo(R2)["pm"]), (TICKET, PM))
        self.assertEqual(abrir_pr.rama_de_pr(self.root, TICKET), (RAMA, PR))
        self._supersede(R1, R2)  # entregar el retry marca `superseded` el original
        self._entregado(R2, HEAD1)

        # R3: retry del retry. R1 ya no sirve: solo el recibo de R2 (con ticket)
        # mantiene viva la PR. Sin el fix, aquí se abre `dev/R3` y PR nueva.
        entrada3 = self._entry(R3, retry=True)
        self._vuelo(R3)
        abrir_pr.reusar_rama(self.root, entrada3)
        self.assertEqual((entrada3["rama_pr"], entrada3["branch"], entrada3["pr_retry"]),
                         (RAMA, RAMA, PR))
        self._launch()._record_session(self.root, entrada3, "ses_3")
        self.assertEqual((self._recibo(R3)["ticket"], self._recibo(R3)["pm"]), (TICKET, PM))
        self.assertEqual(abrir_pr.rama_de_pr(self.root, TICKET), (RAMA, PR))
        self._supersede(R2, R3)
        self._entregado(R3, HEAD2)

        prs = {d["pr"] for _pid, d, _ruta in nucleo.recibos(self.root) if d.get("pr")}
        ramas = {d["pr_branch"] for _pid, d, _ruta in nucleo.recibos(self.root) if d.get("pr_branch")}
        self.assertEqual(prs, {PR})
        self.assertEqual(ramas, {RAMA})
        self.assertEqual([self._recibo(pid)["status"] for pid in (R1, R2, R3)],
                         ["superseded", "superseded", "delivered"])


if __name__ == "__main__":
    unittest.main()
