"""STATUS-UN-RECORRIDO: un generador de filas y evidencia por celda de estado.

Candado funcional: `GATE` en `pending` y `GATE-NO-REPITE` en `reported` — la
evidencia de entrega de `GATE` es falsa (antes la búsqueda por subcadena la daba
por cierta). Candado estático: el literal `STATUS.md` dentro de un `glob` solo
vive en `scripts/status.py`, dentro de los Files del ticket.
"""
import ast
import inspect
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.status as status
from tests.integracion import integracion  # noqa: E402 RUST-70: `status` decide en el binario real
import worktree_fixture  # noqa: E402 RUST-70: `status` decide en el binario real  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
FILAS = (
    "| GATE título | LANE | — | pending 2026-11-27 | PM-x | - | 2026-11-27 |",
    "| GATE-NO-REPITE título | LANE | — | reported 2026-11-27 | PM-x | - | 2026-11-27 |",
)

# Files `.py` del ticket, relativos a la raíz de la aplicación.
FILES = (
    script("status"), script("cierre_auto"), "scripts/messaging/mailbox.py",
    str(script("vigilar")), "scripts/wakeup/wake_loop.py",
    "scripts/observe/dream.py", script("lanzar"),
    "scripts/worktree/state.py", "scripts/worktree/delivery.py", "scripts/worktree/lines.py",
    "scripts/worktree/register.py", "adapters/opencode/wake.py",
)


def _cadenas(nodo):
    return [n.value for n in ast.walk(nodo)
            if isinstance(n, ast.Constant) and isinstance(n.value, str)]


class StatusUnRecorridoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "epic-a", "tickets"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        with open(os.path.join(self.gestion, "epic-a", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(FILAS) + "\n")
        with open(os.path.join(self.gestion, "inbox", "PM-x.md"), "w",
                  encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-x"))
        anterior = os.environ.get("SCRUM_GESTION")
        os.environ["SCRUM_GESTION"] = self.gestion
        self.addCleanup(lambda: os.environ.__setitem__("SCRUM_GESTION", anterior)
                        if anterior is not None
                        else os.environ.pop("SCRUM_GESTION", None))

    @integracion  # RUST-70: llega al binario `relay status` (D-329)
    @worktree_fixture.lento("binario `relay status` real (RUST-70)")
    def test_gate_no_se_da_por_entregado_por_la_fila_de_gate_no_repite(self):
        # Los tres lectores de evidencia de entrega preguntan la celda del ticket.
        for lector in (status.reportado,
                       lambda gr, t: vigilar._reportado(t, gr),
                       lambda gr, t: wake_nucleo._is_reported(t, gr)):
            with self.subTest(lector=lector):
                self.assertFalse(lector(self.gestion, "GATE"))
                self.assertTrue(lector(self.gestion, "GATE-NO-REPITE"))

    def test_el_generador_compara_el_id_de_la_primera_celda(self):
        encontradas = [(r, i, c[0]) for r, i, c in status.filas(self.gestion, "GATE")]
        self.assertEqual([f[2].split(" ", 1)[0] for f in encontradas], ["GATE"])
        self.assertEqual(encontradas[0][0],
                         os.path.join(self.gestion, "epic-a", "STATUS.md"))
        self.assertEqual([c[0].split(" ", 1)[0] for _, _, c in status.filas(self.gestion)],
                         ["Ticket", "---", "GATE", "GATE-NO-REPITE"])

    @integracion  # RUST-70: llega al binario `relay status` (D-329)
    @worktree_fixture.lento("binario `relay status` real (RUST-70)")
    def test_una_nota_con_reported_no_es_evidencia(self):
        ruta = os.path.join(self.gestion, "epic-a", "STATUS.md")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA +
                    "| GATE título | LANE | — | pending 2026-11-27 |"
                    " reported en la nota | - | 2026-11-27 |\n")
        self.assertFalse(status.reportado(self.gestion, "GATE"))

    def test_parser_historico_no_guarda_logica_duplicada(self):
        self.assertIs(cierre_auto._celdas, status._celdas)
        self.assertIs(cierre_auto.CELDA, status.CELDA)
        self.assertIs(cierre_auto.ticket_de_pedido, status.ticket_de_pedido)
        self.assertIs(cierre_auto.pm_de_pedido, status.pm_de_pedido)
        self.assertFalse(hasattr(cierre_auto, "glob"))


class EstructuraTest(unittest.TestCase):
    def test_filas_es_generador(self):
        self.assertTrue(inspect.isgeneratorfunction(status.filas))

    def test_el_glob_de_status_md_solo_esta_en_status_py(self):
        raiz = os.path.abspath(os.path.join(HERE, "..", ".."))
        hallados = []
        for rel in FILES:
            arbol = ast.parse(Path(raiz, rel).read_text(encoding="utf-8"))
            for nodo in ast.walk(arbol):
                if (isinstance(nodo, ast.Call)
                        and isinstance(nodo.func, ast.Attribute)
                        and nodo.func.attr == "glob"
                        and any("STATUS.md" in s for s in _cadenas(nodo))):
                    hallados.append((rel, nodo.lineno))
        self.assertTrue(hallados)
        self.assertEqual({rel for rel, _ in hallados}, {script("status")},
                         hallados)


if __name__ == "__main__":
    unittest.main()
