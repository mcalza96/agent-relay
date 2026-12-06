"""ESTADO-DERIVADO: la celda no se escribe; el estado sale de recibos y de main.

Candados del ticket: rojo sin el fix, partes declaradas, sin retención por fila
quieta, decisiones a mano respetadas, punto único (AST) y sin red.
"""
import ast
import json
import os
import subprocess
import sys
import tempfile

import unittest
from pathlib import Path
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import board.status as status  # noqa: E402
import worktree_fixture  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from tests.integracion import integracion  # RUST-52: `lanzables` es el binario real

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def fila(ticket, estado, dep="—"):
    return f"| {ticket} título | pm/a | {dep} | {estado} | PM-a | - | 2026-11-25 |"


class EstadoDerivadoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        with open(os.path.join(self.root, "PM-a.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-a"))
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        # Dobles de git y de commit: sin red, sin subprocesos reales. Solo el
        # test de partes usa git de verdad (vía `_repo_real`): RUST-52 decide
        # `en_main` en el binario y el doble de Python no cruza el puente.
        self.proj = os.path.join(self.tmp.name, "proj")
        os.makedirs(os.path.join(self.proj, ".git"))  # marcador de repo para el doble de git
        self._run_real = subprocess.run  # se guarda antes del doble de abajo
        self.en_main, self.contador, self.ultimo = set(), 0, None
        self.git_real = False
        self.n_recibos = 0
        git = patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)
        commitear = patch.object(status.gmod, "commitear", return_value=None)
        commitear.start()
        self.addCleanup(commitear.stop)

    def _git(self, args, **kw):
        self.assertNotIn("fetch", args)  # nunca fetch: sin red (merge-tree de RECIBO-CERRADO-DERIVA falla aquí)
        return type("R", (), {"returncode": 0 if args[-2] in self.en_main else 1})()

    def _repo_real(self):
        """Repo git de verdad para el test de partes (`@integracion`).

        El binario decide `en_main` con git real; `origin/main` se finge con
        un ref local, sin red. Solo lo llama el test marcado: los unitarios
        no lanzan procesos (protocolo de `tests/__init__.py`).
        """
        self.git_real = True
        self._git_real("init", "-q", "-b", "main")
        self._git_real("config", "user.email", "t@local")
        self._git_real("config", "user.name", "t")
        with open(os.path.join(self.proj, "base.txt"), "w", encoding="utf-8") as f:
            f.write("base\n")
        self._git_real("add", "-A")
        self._git_real("commit", "-qm", "base")
        self._git_real("update-ref", "refs/remotes/origin/main", "main")

    def _git_real(self, *args):
        salida = self._run_real(["git", "-C", self.proj, *args],
                                capture_output=True, text=True)
        assert salida.returncode == 0, salida.stderr
        return salida.stdout.strip()

    def commit(self, texto):
        self.contador += 1
        if not self.git_real:
            self.ultimo = f"{self.contador:040x}"
            return self.ultimo
        with open(os.path.join(self.proj, f"f{self.contador}.txt"), "w",
                  encoding="utf-8") as f:
            f.write(texto + "\n")
        self._git_real("add", "-A")
        self._git_real("commit", "-qm", texto)
        self.ultimo = self._git_real("rev-parse", "HEAD")
        return self.ultimo

    def push(self):
        self.en_main.add(self.ultimo)
        if self.git_real:
            self._git_real("update-ref", "refs/remotes/origin/main", self.ultimo)

    def tablero(self, *filas):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")

    def ticket(self, nombre, cuerpo):
        with open(os.path.join(self.gestion, "epic-x", "tickets", nombre + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def recibo(self, ticket, commit, *, pr=False, terminado=False, estado="delivered"):
        self.n_recibos += 1
        pid = f"{ticket}--PM-a--20261125120000-{self.n_recibos}"
        datos = {"id": pid, "ticket": ticket, "project": self.proj,
                 "commit": commit, "status": estado, "gestion": self.gestion}
        if pr:
            datos["pr"] = 42
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)
        if pr:
            worktree_fixture.revisar_ok(self.root, pid, commit)
        return pid

    def celda(self, ticket):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), encoding="utf-8") as f:
            for linea in f:
                celdas = cierre_auto._celdas(linea)
                if celdas and celdas[0].startswith(ticket + " "):
                    return celdas[3]
        raise AssertionError(f"sin fila de {ticket}")

    @integracion
    @worktree_fixture.lento("binario `relay lanzables` real + git real"
                            " (en_main no cruza los dobles de Python)")
    def test_rojo_sin_fix_entrega_en_main_y_fila_in_progress_sale_closed_sin_escribir(self):
        sha = self.commit("entrega T-1")
        self.push()
        self.tablero(fila("T-1", "in progress"))
        self.recibo("T-1", sha)
        antes = self.celda("T-1")
        self.assertEqual(status.estado_derivado("T-1", self.gestion), "closed")
        self.assertEqual(dict((f["ticket"], f["motivo"]) for f in
                              lanzables.lanzables(self.gestion)).get("T-1"), None)
        self.assertEqual(dict((t, c[3]) for _, t, c in
                              inbox._filas_status(self.gestion)).get("T-1"), "closed")
        self.assertEqual(self.celda("T-1"), antes)
        self.assertNotIn("closed", antes)

    @integracion
    @worktree_fixture.lento("binario `relay lanzables` real + git real"
                            " (en_main no cruza los dobles de Python)")
    def test_partes_declaradas_la_siguiente_es_lanzable_sin_editar_la_fila(self):
        self._repo_real()
        sha = self.commit("entrega p1")
        self.push()
        self.tablero(fila("T-2", "pending"), fila("OTRO-CERRADO", "closed"))
        self.ticket("T-2", "# T-2\n\n## Partes\n\n- p1 — depende: —\n"
                           "- p2 — depende: OTRO-CERRADO\n\n## Files\n\n- `scripts/t2.py`\n")
        self.ticket("OTRO-CERRADO", "# OTRO-CERRADO\n\n## Files\n\n- `scripts/x.py`\n")
        self.recibo("T-2", sha)
        self.recibo("OTRO-CERRADO", sha)
        self.assertEqual(status.siguiente_parte("T-2", self.gestion),
                         ("p2", True, ["OTRO-CERRADO"]))
        por_ticket = dict((f["ticket"], f) for f in lanzables.lanzables(self.gestion))
        self.assertEqual(por_ticket["T-2"]["motivo"], None)
        self.assertEqual(self.celda("T-2"), "pending")

    @worktree_fixture.lento("binario `relay rules` real: `ticket_de_pedido` sale del puente")
    @integracion  # RUST-64: `ticket_de_pedido` sale de `relay rules`
    def test_parte_anterior_sin_integrar_bloquea_la_siguiente(self):
        sha = self.commit("p1 solo local")
        self.tablero(fila("T-3", "pending"))
        self.ticket("T-3", "# T-3\n\n## Partes\n\n- p1 — depende: —\n- p2 — depende: —\n")
        self.recibo("T-3", sha)
        self.assertEqual(status.siguiente_parte("T-3", self.gestion), ("p2", False, []))
        self.assertEqual(status.estado_derivado("T-3", self.gestion), "in progress")

    @integracion
    @worktree_fixture.lento("binario `relay lanzables` real + git real"
                            " (en_main no cruza los dobles de Python)")
    def test_fila_in_progress_sin_vida_ni_entrega_no_retiene_archivos(self):
        self.tablero(fila("T-4", "in progress"), fila("T-5", "in progress"))
        self.ticket("T-4", "# T-4\n\n## Files\n\n- `scripts/a.py`\n")
        self.ticket("T-5", "# T-5\n\n## Files\n\n- `scripts/b.py`\n")
        self.assertEqual(status.estado_derivado("T-4", self.gestion), "pending")
        self.assertEqual(status.estado_derivado("T-5", self.gestion), "pending")
        por_ticket = dict((f["ticket"], f) for f in lanzables.lanzables(self.gestion))
        self.assertEqual(por_ticket["T-4"]["motivo"], None)
        self.assertEqual(por_ticket["T-5"]["motivo"], None)

    @worktree_fixture.lento("binario `relay rules` real: `ticket_de_pedido` sale del puente")
    @integracion  # RUST-64: `ticket_de_pedido` sale de `relay rules`
    def test_deferred_y_dropped_a_mano_se_respetan(self):
        sha = self.commit("entrega manuales")
        self.push()
        self.tablero(fila("T-6", "deferred (espera dueño)"),
                     fila("T-7", "dropped 2026-11-25 (lo cubre OTRO)"))
        self.recibo("T-6", sha)
        self.recibo("T-7", sha)
        self.assertEqual(status.estado_derivado("T-6", self.gestion), "deferred")
        self.assertEqual(status.estado_derivado("T-7", self.gestion), "dropped")
        cambios = "\n".join(status.migrar(self.gestion))
        self.assertNotIn("T-6", cambios)
        self.assertNotIn("T-7", cambios)

    def test_marcar_rechaza_los_derivados_y_dice_que_se_derivan(self):
        self.tablero(fila("T-8", "pending"))
        for derivado in status.DERIVADOS:
            with self.subTest(derivado=derivado):
                with self.assertRaisesRegex(ValueError, "se deriva de los recibos y de main"):
                    status.marcar(self.gestion, "T-8", derivado)
        self.assertEqual(self.celda("T-8"), "pending")

    @worktree_fixture.lento("binario `relay rules` real: `ticket_de_pedido` sale del puente")
    @integracion  # RUST-64: `ticket_de_pedido` sale de `relay rules`
    def test_migracion_reporta_cambios_con_motivo(self):
        sha = self.commit("entrega migrar")
        self.push()
        self.tablero(fila("T-9", "in progress"))
        self.recibo("T-9", sha)
        cambios = status.migrar(self.gestion)
        self.assertEqual(len(cambios), 1)
        self.assertIn("T-9: in progress → closed", cambios[0])
        self.assertIn("entrega en origin/main", cambios[0])

    def test_punto_unico_ast_sin_escritura_de_derivados_fuera_de_status(self):
        raiz = Path(HERE).parents[2]
        modulos = list(raiz.glob("*.py")) + list(raiz.glob("dw/*.py"))
        self.assertGreater(len(modulos), 0)
        escriben = []
        for modulo in modulos:
            if modulo.name == "status.py":
                continue
            texto = modulo.read_text(encoding="utf-8")
            for nodo in ast.walk(ast.parse(texto)):
                if not isinstance(nodo, ast.Call):
                    continue
                if not isinstance(nodo.func, ast.Attribute):
                    continue
                nombre = nodo.func.attr
                dueño = getattr(nodo.func.value, "id", "")
                if (nombre == "marcar" and dueño == "status") or (
                        nombre == "escribir_estado" and dueño in ("status", "cierre_auto")):
                    escriben.append(f"{modulo.name}:{nodo.lineno}:{dueño}.{nombre}")
        self.assertEqual(escriben, [])
        fuente = (raiz / script("status")).read_text(encoding="utf-8")
        self.assertEqual(fuente.count("def estado_derivado("), 1)
        self.assertNotIn("FLUJO =", fuente)
        self.assertNotIn('"fetch"', fuente)  # sin red
        self.assertNotIn("'fetch'", fuente)

    @worktree_fixture.lento("binario `relay rules` real: `ticket_de_pedido` sale del puente")
    @integracion  # RUST-64: `ticket_de_pedido` sale de `relay rules`
    def test_pr_registrada_abierta_da_reported_y_sin_pr_da_in_progress(self):
        sha = self.commit("entrega con PR")
        self.tablero(fila("T-10", "reported"), fila("T-11", "in progress"))
        self.recibo("T-10", sha, pr=True)
        self.recibo("T-11", sha)
        self.assertEqual(status.estado_derivado("T-10", self.gestion), "reported")
        self.assertEqual(status.estado_derivado("T-11", self.gestion), "in progress")

    @integracion
    @worktree_fixture.lento("binario `relay lanzables` real + git real"
                            " (en_main no cruza los dobles de Python)")
    def test_recibo_descartado_despues_de_entrega_en_main_no_la_desplaza(self):
        sha = self.commit("entrega cerrada en main")
        self.push()
        self.tablero(fila("FRONTERA-UNICA", "in progress"))
        self.recibo("FRONTERA-UNICA", sha, pr=True, estado="closed")
        self.recibo("FRONTERA-UNICA", None, estado="descartado")
        self.assertEqual(status.estado_derivado("FRONTERA-UNICA", self.gestion), "closed")
        self.assertEqual(dict((f["ticket"], f["motivo"]) for f in
                              lanzables.lanzables(self.gestion)).get("FRONTERA-UNICA"), None)

    def test_solo_recibo_descartado_y_fila_pending_sigue_pending(self):
        self.tablero(fila("T-13", "pending"))
        self.recibo("T-13", None, estado="descartado")
        self.assertEqual(status.estado_derivado("T-13", self.gestion), "pending")

    def test_todos_descartados_con_fila_closed_aplica_gracia_de_migracion(self):
        self.tablero(fila("T-14", "closed"))
        self.recibo("T-14", None, estado="descartado")
        self.assertEqual(status.estado_derivado("T-14", self.gestion), "closed")

    def test_recibo_superseded_no_cuenta_como_parte_ni_como_vigente(self):
        sha = self.commit("entrega superada")
        self.push()
        self.tablero(fila("T-15", "pending"))
        self.ticket("T-15", "# T-15\n\n## Partes\n\n- p1 — depende: —\n"
                             "- p2 — depende: —\n")
        self.recibo("T-15", sha, estado="superseded")
        self.assertEqual(status.estado_derivado("T-15", self.gestion), "pending")
        self.assertEqual(status.siguiente_parte("T-15", self.gestion), ("p1", True, []))


if __name__ == "__main__":
    unittest.main()
