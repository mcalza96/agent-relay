"""CLASE-POR-TICKET: la clase del pedido sale del ticket en una sola primitiva.

Criterios 1 a 3 de ENTREGA-CLASE-POR-TICKET:

1. la entrega encola `bug`/`mejora` según la cabecera del ticket, con doble de
   `gate_cola.encolar` y sin git real;
2. entrega y aprobaciones obtienen la clase solo por `clase_del_pedido`: ningún
   `encolar(` del árbol de producción lleva un literal de clase;
3. `status.alta` rechaza una cabecera de clase inválida con el formato correcto
   en el mensaje y no escribe la fila.

Sin `sys.path` ni `sys.modules` a nivel de módulo: los módulos bajo prueba se
importan una sola vez en `setUpModule`, desde `scripts/`.
"""
import ast
import contextlib
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from integracion import integracion  # noqa: E402 RUST-70: `alta` decide en `relay status`
from worktree_fixture import lento  # noqa: E402 RUST-70: `alta` decide en `relay status`


CANDADO_GLOBAL = True  # recorre scripts/: el gate incremental lo corre siempre
SCRIPTS = Path(__file__).resolve().parents[1]


def setUpModule():
    global focus, status, gate_cola, roles, dw_nucleo, dw_entrega, dw_aprobaciones
    if str(SCRIPTS) not in sys.path:
        sys.path.insert(0, str(SCRIPTS))
    import board.focus as focus
    import board.status as status
    import gate.queue as gate_cola
    import core.roles as roles
    from worktree import approvals as dw_aprobaciones
    from worktree import delivery as dw_entrega
    from worktree import state as dw_nucleo


def _es_encolar(nodo: ast.Call) -> bool:
    """Llamada a `encolar`/`gate_cola.encolar` (no a `encolar_merge`)."""
    f = nodo.func
    return (isinstance(f, ast.Name) and f.id == "encolar") or \
        (isinstance(f, ast.Attribute) and f.attr == "encolar")


class ClaseAlEncolarTest(unittest.TestCase):
    """Criterio 1: una sola clase, leída del ticket, al encolar la entrega."""

    ID = "T-1--PM-x--001"
    SHA = "a" * 40

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        (self.gestion / "epic-x" / "tickets").mkdir(parents=True)
        self.entry = {"id": self.ID, "ticket": "T-1", "project": str(self.base / "app"),
                      "gestion": str(self.gestion), "pm": "PM-x"}
        self.entrar = contextlib.ExitStack()
        self.addCleanup(self.entrar.close)
        self.entrar.enter_context(
            mock.patch.object(roles, "buzones_del_rol", return_value=["PO", "claude"]))
        self.entrar.enter_context(mock.patch.object(
            dw_entrega, "_validar_entrega", return_value=(self.entry, self.SHA)))
        self.entrar.enter_context(
            mock.patch.object(dw_entrega, "_recibo_previo", return_value=None))
        self.entrar.enter_context(mock.patch.object(dw_entrega, "git", return_value="arbol"))
        self.entrar.enter_context(mock.patch.object(
            dw_entrega._evidencia, "evidencia_verde", return_value=None))
        self.entrar.enter_context(
            mock.patch.object(dw_entrega._gate, "_verdes", return_value=False))
        self.encolar = self.entrar.enter_context(
            mock.patch.object(gate_cola, "encolar", return_value={"id": "gate-1"}))

    def ticket(self, texto: str) -> None:
        (self.gestion / "epic-x" / "tickets" / "T-1.md").write_text(texto, encoding="utf-8")

    def entregar(self) -> dict:
        return dw_entrega.deliver(str(self.gestion / "inbox"), self.ID, self.SHA,
                                  str(self.base))

    def test_ticket_con_clase_bug_se_encola_como_bug(self):
        self.ticket("# T-1\n\nclase: bug\nclase-validada: claude\n")
        resultado = self.entregar()
        self.assertEqual(resultado["gate_pedido"], "gate-1")
        self.assertEqual(self.encolar.call_args.kwargs["clase"], "bug")
        self.assertEqual(self.encolar.call_args.kwargs["ticket"], "T-1")

    def test_ticket_sin_cabecera_se_encola_como_mejora(self):
        self.ticket("# T-1\n\nCuerpo sin cabecera de clase.\n")
        self.entregar()
        self.assertEqual(self.encolar.call_args.kwargs["clase"], "mejora")


class UnaSolaPrimitivaTest(unittest.TestCase):
    """Criterio 2: la clase no se escribe a mano en ningún `encolar(`."""

    def test_entrega_y_aprobaciones_usan_solo_clase_del_pedido(self):
        for nombre in ("worktree/delivery.py", "worktree/approvals.py"):
            arbol = ast.parse((SCRIPTS / nombre).read_text(encoding="utf-8"))
            llamadas = [n for n in ast.walk(arbol)
                        if isinstance(n, ast.Call) and _es_encolar(n)]
            self.assertTrue(llamadas, f"{nombre}: no encola nada")
            for nodo in llamadas:
                clase = next((k.value for k in nodo.keywords if k.arg == "clase"), None)
                self.assertIsInstance(clase, ast.Call,
                                      f"{nombre}:{nodo.lineno}: clase no viene de una primitiva")
                self.assertIsInstance(clase.func, ast.Name)
                self.assertEqual(clase.func.id, "clase_del_pedido",
                                 f"{nombre}:{nodo.lineno}: clase no sale de clase_del_pedido")

    def test_ningun_encolar_del_arbol_lleva_literal_de_clase(self):
        for ruta in sorted(SCRIPTS.rglob("*.py")):
            partes = ruta.relative_to(SCRIPTS).parts
            if any(p in ("tests", "fixtures", "__pycache__") for p in partes):
                continue
            arbol = ast.parse(ruta.read_text(encoding="utf-8"))
            for nodo in ast.walk(arbol):
                if not (isinstance(nodo, ast.Call) and _es_encolar(nodo)):
                    continue
                for kw in nodo.keywords:
                    if kw.arg == "clase":
                        self.assertFalse(
                            isinstance(kw.value, ast.Constant)
                            and isinstance(kw.value.value, str),
                            f"{ruta}:{nodo.lineno}: literal de clase al encolar")

    def test_clase_del_pedido_usa_la_misma_funcion_de_focus(self):
        with mock.patch.object(dw_nucleo, "_ruta_ticket", return_value="t.md"), \
                mock.patch.object(focus, "clase_ticket", return_value="bug") as clase_ticket:
            self.assertEqual(dw_nucleo.clase_del_pedido({"id": "T-1--PM-x--001"}), "bug")
        clase_ticket.assert_called_once_with("t.md")


@integracion  # RUST-70: `alta` compone la fila en `relay status` (D-329)
@lento("binario `relay status` real (RUST-70)")
class AltaCabeceraTest(unittest.TestCase):
    """Criterio 3: el alta es fail-closed con la cabecera de clase."""

    CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                "|---|---|---|---|---|---|---|\n")

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = Path(tmp.name) / "gestion"
        (self.gestion / "epic-x" / "tickets").mkdir(parents=True)
        self.status = self.gestion / "epic-x" / "STATUS.md"
        self.status.write_text(self.CABECERA, encoding="utf-8")
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)})
        env.start()
        self.addCleanup(env.stop)
        commitear = mock.patch.object(status.gmod, "commitear", return_value="abc1234")
        self.commitear = commitear.start()
        self.addCleanup(commitear.stop)
        buzones = mock.patch.object(roles, "buzones_del_rol", return_value=["claude"])
        buzones.start()
        self.addCleanup(buzones.stop)

    def ticket(self, ticket_id: str, texto: str) -> None:
        (self.gestion / "epic-x" / "tickets" / (ticket_id + ".md")).write_text(
            texto, encoding="utf-8")

    def alto(self, ticket_id: str) -> str:
        return status.alta(str(self.gestion), ticket_id, "Titulo", "PM-x",
                           hoy="2026-11-29")

    def contenido(self) -> str:
        return self.status.read_text(encoding="utf-8")

    def test_cabecera_mal_escrita_falla_con_el_formato_y_no_escribe_fila(self):
        self.ticket("CLASE-1", "# CLASE-1\n\n**clase:** bug de flujo · **PM:** PM-x\n")
        antes = self.contenido()
        with self.assertRaises(ValueError) as ctx:
            self.alto("CLASE-1")
        mensaje = str(ctx.exception)
        self.assertIn("bug de flujo", mensaje)
        self.assertIn("\n\n# Titulo\n\nclase: bug\nclase-validada: claude\n", mensaje)
        self.assertEqual(self.contenido(), antes)
        self.assertEqual(self.commitear.call_count, 0)

    def test_cabecera_valida_sigue_dando_alta(self):
        self.ticket("CLASE-2", "# CLASE-2\n\nclase: bug\nclase-validada: claude\n")
        self.alto("CLASE-2")
        self.assertIn("| CLASE-2 Titulo | PM-x | — | pending 2026-11-29", self.contenido())
        self.assertEqual(self.commitear.call_count, 1)

    def test_sin_cabecera_de_clase_sigue_dando_alta(self):
        self.ticket("CLASE-3", "# CLASE-3\n\nCuerpo sin cabecera de clase.\n")
        self.alto("CLASE-3")
        self.assertIn("| CLASE-3 Titulo | PM-x | — | pending 2026-11-29", self.contenido())
        self.assertEqual(self.commitear.call_count, 1)


if __name__ == "__main__":
    unittest.main()
