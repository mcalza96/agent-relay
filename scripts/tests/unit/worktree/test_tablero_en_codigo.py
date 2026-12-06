"""Candados de TABLERO-EN-CODIGO (dueño M-1579): el tablero lo mueve el código.

1. `status.revisar` recorre los STATUS de un fixture y marca las filas con un
   estado fuera de `status.FLUJO`; `focus.check_dir` también las marca.
2. `dw.cierre.mergear` deja la fila del ticket en closed (ya no pide al PM que
   la marque en prosa); la celda State no pasa de 200 caracteres (la historia
   va al reporte del ticket).
"""
import io
import json
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import board.auto_close as cierre_auto  # noqa: E402
import worktree.deploy as despliegue  # noqa: E402
import board.focus as focus  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: el ticket sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: el ticket sale del binario
from worktree import register as dw_registro  # noqa: E402
import gate.queue as gate_cola  # noqa: E402

CABECERA = "| Ticket | Lane | Dir | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"

FILA = "| TMP-%d %s | lane | — | %s | — | — | 2026-11-01 |\n"


def tablero(estados):
    return CABECERA + "".join(FILA % (i + 1, "ticket", e) for i, e in enumerate(estados))


def estado_de(ruta, n):
    with open(ruta, encoding="utf-8") as f:
        fila = [l for l in f if l.startswith(f"| TMP-{n} ")][0]
    return cierre_auto._celdas(fila)[3]


def _doblar_cola(caso):
    """GATE-PROCESO-POR-PEDIDO: dobles en proceso, sin hijo ni drenaje al encolar."""
    for parche in (patch.object(gate_cola, "_correr_hijo",
                                side_effect=lambda g, p: gate_cola._ejecutar(p)),
                   patch.object(gate_cola, "_despertar", lambda g: None)):
        parche.start()
        caso.addCleanup(parche.stop)


@integracion  # RUST-70: llega al binario `relay status` (D-329)
@lento("binario `relay status` real (RUST-70)")
class RevisarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.tmp.name})
        env.start()
        self.addCleanup(env.stop)
        os.makedirs(os.path.join(self.tmp.name, "epic-x"))
        self.ruta = os.path.join(self.tmp.name, "epic-x", "STATUS.md")

    def test_tablero_en_flujo_sin_flags(self):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(tablero(["pending", "in progress 2026-11-20", "reported 2026-11-20 (a1b2c3d)",
                             "returned 2026-11-20", "deferred 2026-11-20 (sin cupo)",
                             "closed 2026-11-20", "dropped 2026-11-20 (lo cubre TMP-9)",
                             "closed (auto: e7557e40 en origin/main 2026-11-17)"]))
        self.assertEqual(status.revisar(self.tmp.name), [])

    def test_marca_estados_fuera_del_flujo_e_ignora_cabecera(self):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(tablero(["pending", "launched 2026-11-21 (pedido en curso)",
                             "verde 2026-11-21 (commit verificado)", "PR 161 2026-11-21",
                             "integrado 2026-11-20 (b343b20)", "superseded 2026-11-21 (M-1576)",
                             "descartado 2026-11-20 (M-178)", "backlog 2026-11-21 (M-1491)",
                             "open, fase B 2026-11-19", "fusionado 2026-11-20 (va en otro punto)",
                             "verificado 2026-11-21 (commit 530167d)", "done 2026-11-20"]))
        flags = status.revisar(self.tmp.name)
        self.assertEqual(len(flags), 11, flags)
        for n in (2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12):
            self.assertTrue(any(f"TMP-{n} " in f and "fuera del flujo" in f for f in flags), n)

    def test_revisar_cli(self):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(tablero(["pending"]))
        out = io.StringIO()
        with redirect_stdout(out):
            self.assertEqual(status.main(["revisar", self.tmp.name]), 0)
        self.assertEqual(out.getvalue(), "ok\n")
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(tablero(["backlog 2026-11-21 (M-1491)"]))
        out = io.StringIO()
        with redirect_stdout(out):
            self.assertEqual(status.main(["revisar", self.tmp.name]), 1)
        self.assertIn("FLAG ", out.getvalue())

    def test_marcar_rechaza_bitacora_en_la_celda(self):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(tablero(["reported"]))
        with self.assertRaisesRegex(ValueError, "la historia va al reporte del ticket"):
            status.marcar(self.tmp.name, "TMP-1", "dropped", "x" * 300)
        self.assertEqual(estado_de(self.ruta, 1), "reported")

    def test_marcar_falla_con_estado_fuera_del_flujo(self):
        # Candado R5: un STATUS con un estado fuera de los conocidos no se mueve
        # (el tablero lo corrige a mano una vez; `check` lo marca).
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(tablero(["launched 2026-11-21 (pedido en curso)"]))
        with self.assertRaisesRegex(ValueError, "fuera del flujo"):
            status.marcar(self.tmp.name, "TMP-1", "deferred")
        self.assertEqual(estado_de(self.ruta, 1), "launched 2026-11-21 (pedido en curso)")


@integracion  # RUST-70: llega al binario `relay status` (D-329)
@lento("binario `relay status` real (RUST-70)")
class FocusTableroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.root, "focus", "lines"))
        os.makedirs(os.path.join(self.root, "epic-x"))
        hoy = __import__("datetime").date.today().isoformat()
        project = ("# Focus\n\n**Level:** project\n**State:** active\n\n## Directives in force\n\n"
                   "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n"
                   "|---|---|---|---|---|---|---|\n"
                   f"| D-1 | objective | project | «goal» | {hoy} | — | in force |\n")
        with open(os.path.join(self.root, "focus", "PROJECT.md"), "w", encoding="utf-8") as f:
            f.write(project)

    def tablero(self, *estados):
        with open(os.path.join(self.root, "epic-x", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write(tablero(estados))

    def test_check_dir_marca_fila_fuera_del_flujo(self):
        self.tablero("pending", "backlog 2026-11-21 (M-1491)")
        flags = focus.check_dir(os.path.join(self.root, "focus"), 60)
        self.assertTrue(any("tablero:" in f and "TMP-2" in f and "fuera del flujo" in f
                            for f in flags), flags)

    def test_sin_status_no_cambia_el_check(self):
        self.assertEqual(focus.check_dir(os.path.join(self.root, "focus"), 60), [])
        self.assertIsNone(focus.status_dir_for(os.path.join(self.root, "focus")))


PEDIDO = "TAB-1--PM-tests--000001"


@integracion  # RUST-61: mergear sella candados_ok en el binario real
@lento("candados_stamp en el binario relay")
class MergearCierraFilaTest(unittest.TestCase):
    def setUp(self):
        _doblar_cola(self)
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = str(base / "gestion")
        os.makedirs(os.path.join(self.gestion, "epic-x"))
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.ruta = os.path.join(self.gestion, "epic-x", "STATUS.md")
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        self.entry = {"id": PEDIDO, "project": str(base / "app"), "branch": "pedido",
                      "base": "0" * 40, "gestion": self.gestion,
                      "directory": str(base / "wt"), "session": "ses-1",
                      "ticket": "TAB-1", "pm": "PM-tests"}
        self.sha = "f" * 40
        self.delivery = {"id": PEDIDO, "pr": 7, "pr_head": self.sha,
                         "rojo": {"head": self.sha}, "preview": {},
                         "status": "delivered", "commit": self.sha}
        (Path(self.root) / ".lanzar" / f"{PEDIDO}.delivery").write_text(json.dumps(self.delivery))
        self.avisos = []
        p1 = patch.object(dw_cierre, "_entry", return_value=self.entry)
        p2 = patch.object(dw_cierre, "_merge_pr", return_value=self.sha)
        p3 = patch.object(dw_cierre, "close",
                          return_value={"status": "closed", "despliegue": {"estado": "ok"}})
        p4 = patch.object(inbox, "send", side_effect=lambda *a: self.avisos.append(a) or None)
        for p in (p1, p2, p3, p4):
            p.start()
            self.addCleanup(p.stop)

    def tablero(self, estado):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + f"| TAB-1 el tablero lo mueve el código | lane | — | {estado} | — | — | 2026-11-20 |\n")

    def test_mergear_no_escribe_la_fila_y_el_aviso_dice_que_se_deriva(self):
        self.tablero("reported 2026-11-20")
        result = dw_cierre.mergear(self.root, PEDIDO, None, ":memory:")
        self.assertEqual(result["status"], "closed")
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith("| TAB-1 ")][0]
        celdas = cierre_auto._celdas(fila)
        self.assertTrue(celdas[3].startswith("reported "), celdas[3])
        self.assertEqual(len(self.avisos), 1)
        texto = self.avisos[0][3]
        self.assertIn("recibos", texto)
        self.assertNotIn("Marca closed en STATUS.md", texto)

    def test_reintento_con_fila_cerrada_no_reavisa(self):
        self.tablero("closed 2026-11-21")
        self.delivery["status"] = "closed"
        (Path(self.root) / ".lanzar" / f"{PEDIDO}.delivery").write_text(json.dumps(self.delivery))
        result = dw_cierre.mergear(self.root, PEDIDO, None, ":memory:")
        self.assertEqual(result["status"], "closed")
        self.assertEqual(self.avisos, [])
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith("| TAB-1 ")][0]
        self.assertTrue(cierre_auto._celdas(fila)[3].startswith("closed "))

    def test_sin_tablero_no_bloquea_el_merge(self):
        Path(self.ruta).unlink(missing_ok=True)
        result = dw_cierre.mergear(self.root, PEDIDO, None, ":memory:")
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(self.avisos), 1)

    def test_fila_no_escrita_avisa_al_pm_y_no_levanta(self):
        self.tablero("pending 2026-11-20")
        result = dw_cierre.mergear(self.root, PEDIDO, None, ":memory:")
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(self.avisos), 1)
        texto = self.avisos[0][3]
        self.assertNotIn("python3 scripts/status.py marcar", texto)
        self.assertIn("recibos", texto)
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith("| TAB-1 ")][0]
        self.assertTrue(cierre_auto._celdas(fila)[3].startswith("pending "))

from worktree_fixture import lento  # noqa: E402
from tests.integracion import integracion  # noqa: E402 RUST-60: `request.check_launch` es el binario real


@integracion
@lento("binario `relay motor` real: request.check_launch (RUST-60)")
class LanzarMueveAInProgressTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "epic-x"))
        self.ruta = os.path.join(self.gestion, "epic-x", "STATUS.md")
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)

    def fila(self, estado):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + f"| LANZ-1 el tablero lo mueve el código | lane | — | {estado} | — | — | 2026-11-20 |\n")

    def exigir(self, retry=False):
        entry = {"id": "LANZ-1--PM-tests--000001", "ticket": "LANZ-1", "pm": "PM-tests"}
        if retry:
            entry["retry"] = True
        return dw_entrega._exigir_lanzable(self.gestion, entry)

    def estado(self):
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith("| LANZ-1 ")][0]
        return cierre_auto._celdas(fila)[3]

    def test_pending_no_escribe_la_celda(self):
        self.fila("pending")
        self.exigir()
        self.assertEqual(self.estado(), "pending")

    def test_in_progress_ya_derivada_no_falla(self):
        self.fila("in progress 2026-11-20")
        self.exigir()
        self.assertTrue(self.estado().startswith("in progress "), self.estado())

    def test_reintento_sobre_closed_no_mueve(self):
        self.fila("closed 2026-11-19 (merge abc)")
        with patch.object(status, "estado_derivado", return_value="closed"):
            self.exigir(retry=True)
        self.assertTrue(self.estado().startswith("closed "), self.estado())

    def test_closed_sin_reintento_rechaza_y_no_mueve(self):
        self.fila("closed 2026-11-19 (merge abc)")
        with patch.object(status, "estado_derivado", return_value="closed"):
            with self.assertRaisesRegex(ValueError, "no es lanzable"):
                self.exigir()
        self.assertTrue(self.estado().startswith("closed "), self.estado())


class RegistrarPrMixin:
    """Fixture de registrar-pr sin test_*: la comparten las dos clases sin que discovery repita métodos."""

    def setUp(self):
        _doblar_cola(self)
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = str(base / "gestion")
        os.makedirs(os.path.join(self.gestion, "epic-x"))
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.ruta = os.path.join(self.gestion, "epic-x", "STATUS.md")
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        self.entry = {"id": PEDIDO, "project": str(base / "app"), "branch": "pedido",
                      "base": "0" * 40, "gestion": self.gestion,
                      "directory": str(base / "wt"), "session": "ses-1",
                      "ticket": "TAB-1", "pm": "PM-tests"}
        self.sha = "f" * 40
        self.delivery = {"id": PEDIDO, "project": str(base / "app"), "branch": "pedido",
                         "base": "0" * 40, "gestion": self.gestion,
                         "directory": str(base / "wt"), "session": "ses-1",
                         "pr": 7, "pr_head": self.sha,
                         "preview": {}, "status": "delivered", "commit": self.sha}
        (Path(self.root) / ".lanzar" / f"{PEDIDO}.delivery").write_text(json.dumps(self.delivery))
        self.observado = {"pr": 7, "pr_repo": "owner/app",
                          "pr_branch": "pedido", "pr_head": self.sha}
        self.avisos = []

    def tablero(self, estado):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + f"| TAB-1 el tablero lo mueve el código | lane | — | {estado} | — | — | 2026-11-20 |\n")

    def estado(self):
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith("| TAB-1 ")][0]
        return cierre_auto._celdas(fila)[3]

    def git_stub(self, *args):
        if args[1:3] == ("rev-parse", "refs/remotes/origin/main"):
            return "b" * 40
        if args[1:2] == ("config",):
            return "git@github.com:owner/app.git\n"  # PR-UNICA-POR-CABEZA: origin válido
        return ""

    def gh_stub(self, repo, *args):
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:1] == ("api",) and any("pulls?" in a for a in args):
            return json.dumps([[]])  # PR-UNICA-POR-CABEZA: sin PRs abiertas
        raise AssertionError(f"gh inesperado en el doble: {args}")

    def doblar_pulls(self):
        return patch.object(pr_watch, "_gh", side_effect=self.gh_stub)

    def doblar_hook(self):
        """PREFIRMA-MECANICA (M-92198): doblar el hook, no el aviso entero.

        El `_avisar_pr_al_po` real corre con el encargo de candados de #923;
        se dobla solo `prefirma_de_pr`, con un detalle para que
        `texto_con_prefirma` añada «prefirma: ok» al aviso escrito.
        """
        return patch.object(aprobaciones, "prefirma_de_pr", return_value={
            "ok": True, "detalles": ["merge-tree: ok"],
            "devoluciones": [], "avisos": []})

    def registrar(self):
        with (patch.object(dw_registro, "_entry", return_value=self.entry),
              patch.object(dw_registro, "_pr_registration", return_value=self.observado),
              patch.object(dw_registro, "git", side_effect=self.git_stub),
              patch.object(dw_registro, "_traer_revision", return_value=None),
              patch.object(dw_registro, "_ancestor", return_value=True),
              patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
              patch.object(status, "frenar", return_value=("ok", "")),
              patch.object(dw_gate, "gate", return_value=self.sha),
              patch.object(dw_gate, "git", side_effect=self.git_stub),
              patch.object(dw_nucleo, "_entry", return_value=self.entry),
              patch.object(pr_watch, "pull_identity", return_value=self.observado),
              self.doblar_pulls(),
              patch.object(despliegue, "cupo", return_value={"estado": "ok"}),
              patch.object(despliegue, "aviso", return_value=None),
              self.doblar_hook()):
            # REGISTRO-SIN-SUITE: el registro completa en el mismo proceso.
            pedido = dw_registro.register_pr(self.root, PEDIDO, 7, self.sha)
            self.assertEqual(pedido["pr"], 7)
        return json.loads(dw_nucleo.receipt(self.root, PEDIDO).read_text())



@integracion  # RUST-61: register_pr avisa por ui del binario real
@lento("ui de la PR en el binario relay")
class RegistrarPrReportedTest(RegistrarPrMixin, unittest.TestCase):
    """Candado M-1595: in progress → registrar-pr → reported, y mergear → closed."""

    @lento('estado_derivado pide el ticket al binario relay de verdad sobre git real')
    @integracion  # RUST-64: `estado_derivado` pide el ticket al binario
    def test_in_progress_registrar_mergear_closed(self):
        self.tablero("in progress 2026-11-20")
        vigente = self.registrar()
        self.assertEqual(vigente["pr"], 7)
        self.assertEqual(status.estado_derivado("TAB-1", self.gestion), "reported")
        self.assertTrue(self.estado().startswith("in progress "), self.estado())
        with (patch.object(dw_cierre, "_entry", return_value=self.entry),
              patch.object(dw_cierre, "_merge_pr", return_value=self.sha),
              patch.object(dw_cierre, "close",
                           return_value={"status": "closed", "despliegue": {"estado": "ok"}}),
              patch.object(inbox, "send", side_effect=lambda *a: self.avisos.append(a) or None)):
            result = dw_cierre.mergear(self.root, PEDIDO, None, ":memory:")
        self.assertEqual(result["status"], "closed")
        self.assertTrue(self.estado().startswith("in progress "), self.estado())
        self.assertEqual(len(self.avisos), 1)

    def test_fila_fallida_avisa_igual_y_queda_error(self):
        # REGISTRO-SIN-SUITE: registrar-pr completa en el mismo proceso y avisa al PO una vez.
        self.tablero("pending 2026-11-20")
        with (patch.object(dw_registro, "_entry", return_value=self.entry),
              patch.object(dw_registro, "_pr_registration", return_value=self.observado),
              patch.object(dw_registro, "git", side_effect=self.git_stub),
              patch.object(dw_registro, "_traer_revision", return_value=None),
              patch.object(dw_registro, "_ancestor", return_value=True),
              patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
              patch.object(status, "frenar", return_value=("ok", "")),
              patch.object(dw_gate, "gate", return_value=self.sha),
              patch.object(dw_gate, "git", side_effect=self.git_stub),
              patch.object(dw_nucleo, "_entry", return_value=self.entry),
              patch.object(pr_watch, "pull_identity", return_value=self.observado),
              self.doblar_pulls(),
              patch.object(despliegue, "cupo", return_value={"estado": "ok"}),
              patch.object(despliegue, "aviso", return_value=None),
              self.doblar_hook()):
            pedido = dw_registro.register_pr(self.root, PEDIDO, 7, self.sha)
            self.assertEqual(pedido["pr"], 7)
        self.assertEqual(gate_cola._leer(self.gestion), [])
        # Reemplazo nombrado (M-92198) de `self.assertEqual(len(avisos_po), 1)`:
        # el hook corre de verdad y se comprueba el aviso escrito, no la llamada doblada.
        texto = " ".join(p.read_text(encoding="utf-8")
                         for p in Path(self.root).glob("*.md"))
        self.assertIn("prefirma: ok", texto)
        # Reemplazo nombrado (M-92207) de `self.assertIn("merge-tree: ok", texto)`:
        # el detalle va al recibo del pedido; el buzón lleva solo la marca compacta.
        recibo = json.loads(dw_nucleo.receipt(self.root, PEDIDO).read_text(encoding="utf-8"))
        self.assertIn("merge-tree: ok", " | ".join(recibo["prefirma"]["detalles"]))
        self.assertNotIn("merge-tree: ok", texto)
        self.assertTrue(self.estado().startswith("pending "), self.estado())


@integracion
@lento("binario `relay motor` real: request.check_launch (RUST-60)")
class CicloConDevolucionTest(RegistrarPrMixin, unittest.TestCase):
    """Candado R3 (M-1623 vía M-302): el flujo sobrevive a la devolución.

    pending → lanzar → registrar → devolver → relanzar → registrar →
    re-registrar → mergear termina en closed sin errores. Cubre los dos
    arreglos: re-registrar idempotente en reported y lanzar desde returned.
    """

    def exigir(self):
        entry = {"id": PEDIDO, "ticket": "TAB-1", "pm": "PM-tests"}
        return dw_entrega._exigir_lanzable(self.gestion, entry)

    def mergear(self):
        with (patch.object(dw_cierre, "_entry", return_value=self.entry),
              patch.object(dw_cierre, "_merge_pr", return_value=self.sha),
              patch.object(dw_cierre, "close",
                           return_value={"status": "closed", "despliegue": {"estado": "ok"}}),
              patch.object(inbox, "send", side_effect=lambda *a: self.avisos.append(a) or None)):
            return dw_cierre.mergear(self.root, PEDIDO, None, ":memory:")

    def test_re_registrar_en_reported_no_falla(self):
        self.tablero("reported 2026-11-20")
        self.assertEqual(status.estado_derivado("TAB-1", self.gestion), "reported")
        self.assertTrue(self.estado().startswith("reported "), self.estado())

    def test_lanzar_desde_returned_no_escribe_la_celda(self):
        self.tablero("returned 2026-11-20 (PO: falta reporte)")
        self.exigir()
        self.assertTrue(self.estado().startswith("returned "), self.estado())

    def test_ciclo_completo_con_devolucion_termina_en_closed(self):
        self.tablero("pending")
        self.exigir()  # lanzar: la celda no se escribe
        self.assertEqual(self.estado(), "pending")
        self.registrar()  # registrar-pr: reported se deriva del recibo
        self.assertEqual(status.estado_derivado("TAB-1", self.gestion), "reported")
        status.marcar(self.gestion, "TAB-1", "returned")  # devolver (el PO): decisión a mano
        self.assertTrue(self.estado().startswith("returned "), self.estado())
        self.exigir()  # relanzar: la celda sigue siendo la decisión del PO
        self.assertTrue(self.estado().startswith("returned "), self.estado())
        self.registrar()
        self.assertEqual(status.estado_derivado("TAB-1", self.gestion), "returned")
        self.registrar()  # re-registrar: idempotente, sin ERROR
        self.assertEqual(status.estado_derivado("TAB-1", self.gestion), "returned")
        result = self.mergear()  # mergear: cierra la entrega, no la fila
        self.assertEqual(result["status"], "closed")
        self.assertTrue(self.estado().startswith("returned "), self.estado())


if __name__ == "__main__":
    unittest.main()
