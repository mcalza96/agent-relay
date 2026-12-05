"""PREDECESOR-EN-LINEA: un predecesor integrado en la misma línea abierta no frena.

La fila del predecesor llega a closed recién al merge a main; mientras tanto un
recibo con `linea_integrada` en la línea abierta del pedido ya lo pone dentro del
lanzamiento. En otra línea o sin línea rige la regla de hoy (predecesor abierto).
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
import messaging.mailbox as inbox  # noqa: E402
from messaging import mailbox as opportunities  # noqa: E402 -- RUST-32: readers live in the mailbox facade
from worktree import delivery as dw_entrega  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


from tests.integracion import integracion  # RUST-52: `lanzables` es el binario real


@integracion
class PredecesorEnLineaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        self.status = os.path.join(self.gestion, "epic-x", "STATUS.md")
        os.makedirs(os.path.dirname(self.status))
        os.makedirs(self.root)
        self.tablero([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)

    def tablero(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write(CABECERA + "".join(filas))

    @staticmethod
    def fila(ticket, depende="-", estado="pending 2026-11-25"):
        return f"| {ticket} | pm/x | {depende} | {estado} | dev | rep | 2026-11-25 |\n"

    def linea(self, nombre):
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", nombre + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": nombre, "pm": "PM-x", "branch": "pm/" + nombre}, f)

    def recibo(self, ticket, linea, integrada=True, estado="delivered"):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        pid = f"{ticket}--PM-x--001"
        datos = {"id": pid, "ticket": ticket, "status": estado, "linea": linea}
        if integrada:
            datos["linea_integrada"] = "a" * 40
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)

    @staticmethod
    def entry(ticket, linea=None):
        datos = {"id": f"{ticket}--PM-x--002", "ticket": ticket, "pm": "PM-x"}
        if linea:
            datos["linea"] = linea
        return datos

    def cadena(self, estado="in progress (auto: pedido vivo) 2026-11-25"):
        self.tablero([self.fila("PRED", estado=estado),
                      self.fila("SUC", "depende: PRED")])

    # --- rojo sin el fix: integrado en x abierta + fila in progress, lanzar en x ---

    def test_1_integrado_en_misma_linea_abierta_pasa(self):
        self.cadena()
        self.linea("x")
        self.recibo("PRED", "x", integrada=True)
        self.assertIsNone(
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC", "x")))

    def test_2_otra_linea_sigue_rechazando(self):
        self.cadena()
        self.linea("x")
        self.linea("y")
        self.recibo("PRED", "x", integrada=True)
        with self.assertRaisesRegex(ValueError, "predecesor abierto PRED"):
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC", "y"))

    def test_3_delivered_sin_linea_integrada_sigue_rechazando(self):
        self.cadena()
        self.linea("x")
        self.recibo("PRED", "x", integrada=False)
        with self.assertRaisesRegex(ValueError, "predecesor abierto PRED"):
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC", "x"))

    def test_4_sin_linea_sigue_rechazando(self):
        self.cadena()
        self.linea("x")
        self.recibo("PRED", "x", integrada=True)
        with self.assertRaisesRegex(ValueError, "predecesor abierto PRED"):
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC"))

    def test_5_linea_cerrada_sigue_rechazando(self):
        self.cadena()
        # Línea cerrada de verdad: repo git con `pm/x` ya dentro de
        # `origin/main` (RUST-52 decide en el binario con git real; el doble
        # de `_linea_en_main` no cruza el puente).
        repo = os.path.join(self.tmp.name, "proj")
        os.makedirs(repo)
        self._git(repo, "init", "-q", "-b", "main")
        self._git(repo, "config", "user.email", "t@local")
        self._git(repo, "config", "user.name", "t")
        with open(os.path.join(repo, "f.txt"), "w") as f:
            f.write("base\n")
        self._git(repo, "add", "-A")
        self._git(repo, "commit", "-qm", "base")
        self._git(repo, "update-ref", "refs/remotes/origin/main", "main")
        self._git(repo, "checkout", "-qb", "pm/x")
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", "x.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": "x", "pm": "PM-x", "project": repo,
                       "branch": "pm/x", "base": "b" * 40}, f)
        self.recibo("PRED", "x", integrada=True)
        with self.assertRaisesRegex(ValueError, "predecesor abierto PRED"):
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC", "x"))

    @staticmethod
    def _git(repo, *args):
        import subprocess
        salida = subprocess.run(["git", "-C", repo, *args],
                                capture_output=True, text=True)
        assert salida.returncode == 0, salida.stderr

    # --- candados actuales de `_exigir_predecesores_cerrados` siguen verdes ---

    def test_6_excepcion_citada_sigue_admiendo(self):
        self.tablero([self.fila("PRED", estado="in progress 2026-11-25"),
                      self.fila("SUC", "depende: PRED [decisión-dueño] M-999 autoriza")])
        self.assertIsNone(
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC", "x")))

    def test_7_dependencia_inexistente_sigue_rechazando(self):
        self.tablero([self.fila("SUC", "depende: INEXISTENTE")])
        with self.assertRaisesRegex(ValueError, "dependencia inexistente INEXISTENTE"):
            dw_entrega._exigir_predecesores_cerrados(self.gestion, self.entry("SUC", "x"))

    # --- el aviso usa el mismo conjunto `cerrados`, solo en la línea abierta ---

    def test_8_lanzables_muestra_sucesor_con_la_linea_abierta(self):
        import board.launchable as lanzables
        self.cadena()
        self.linea("x")
        self.recibo("PRED", "x", integrada=True)
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"), exist_ok=True)
        for ticket, archivo in (("PRED", "scripts/pred.py"), ("SUC", "scripts/suc.py")):
            with open(os.path.join(self.gestion, "epic-x", "tickets", ticket + ".md"),
                      "w", encoding="utf-8") as f:
                f.write(f"# {ticket}\n\n## Files\n\n- `{archivo}`\n")
        motivos = {r["ticket"]: r["motivo"] for r in lanzables.lanzables(self.gestion)}
        self.assertIsNone(motivos["SUC"])

    def test_9_lanzables_sin_linea_abierta_sigue_bloqueando(self):
        import board.launchable as lanzables
        self.cadena()
        self.recibo("PRED", "x", integrada=True)
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"), exist_ok=True)
        for ticket, archivo in (("PRED", "scripts/pred.py"), ("SUC", "scripts/suc.py")):
            with open(os.path.join(self.gestion, "epic-x", "tickets", ticket + ".md"),
                      "w", encoding="utf-8") as f:
                f.write(f"# {ticket}\n\n## Files\n\n- `{archivo}`\n")
        motivos = {r["ticket"]: r["motivo"] for r in lanzables.lanzables(self.gestion)}
        self.assertEqual(motivos["SUC"], "dependencia abierta: PRED")


if __name__ == "__main__":
    unittest.main()
