#!/usr/bin/env python3
"""CIERRE-POR-PR-MERGEADA y CIERRE-POR-PARTES: cierre por PR mergeada a main.

Candados (todos con dobles: ningún test lanza proceso ni consulta red):
1. PR mergeada «MOTOR-X: …» con merge commit en `origin/main` cierra sin trailer ni recibo.
2. «(parte 1/2)» no cierra; «(parte 2/2)» sí.
3. Sin forja o con la forja caída, rige la regla de hoy: con trailer cierra, sin él no.
4. 20 filas en una pasada consultan la forja una sola vez.
5. «MOTOR-XY: …» no cierra MOTOR-X (ID exacto).
6. Con `## Partes` de n ≥ 2 solo cierra «(parte n/n)»; el título sin marca no cierra.
7. `partes` se lee una vez por ticket y pasada; el trailer sigue cerrando con partes.
Extra: el merge commit debe estar en `origin/main`; el puerto real consulta `gh`.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
import board.pr_close as cierre_pr  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import core.projects as proyectos  # noqa: E402
import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: el trailer sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: el trailer sale del binario

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class R:
    def __init__(self, returncode, stdout=""):
        self.returncode, self.stdout = returncode, stdout


@lento('el trailer (ganadora, motivo_cierre) sale del binario relay de verdad')
@integracion
class CierrePorPrMergeadaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gr = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.gr, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gr, ".sesiones"))
        os.makedirs(os.path.join(self.gr, "epic-x", "tickets"))
        self.proj = os.path.join(tmp.name, "proj")
        os.makedirs(os.path.join(self.proj, ".git"))  # marcador para el doble de git
        self.ancestros, self.trailers = [], ""
        for parche in (
                mock.patch.dict(os.environ, {"SCRUM_GESTION": self.gr}),
                mock.patch.object(proyectos, "lista", return_value=[
                    {"repo": self.proj, "gestion": self.gr}]),
                mock.patch.object(status.subprocess, "run", side_effect=self._git),
                mock.patch.object(cierre_pr, "_PUERTO", None)):
            parche.start()
            self.addCleanup(parche.stop)

    def _git(self, args, **kw):
        argv = [str(a) for a in args]
        if "rev-list" in argv:
            return R(0, "".join(a + "\n" for a in self.ancestros))
        if "log" in argv:
            # CIERRA-SQUASH: `git log --format=%x00%B`, one NUL-led body per commit.
            return R(0, "".join(f"\x00subject\n\nCierra: {t}\n" for t in self.trailers.split()))
        if "merge-base" in argv:
            sha = argv[-2]
            return R(0 if sum(a.startswith(sha.lower()) for a in self.ancestros) == 1 else 1)
        return R(0, "")

    def tablero(self, tickets):
        with open(os.path.join(self.gr, "epic-x", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write(CABECERA + "".join(
                f"| {t} título | PM-x | — | pending | - | - | 2026-11-27 |\n" for t in tickets))

    def doble(self, prs, llamadas=None):
        def consultar(repo, limite):
            if llamadas is not None:
                llamadas.append((repo, limite))
            return list(prs)
        return consultar

    def pr(self, numero, titulo, sha):
        return {"number": numero, "title": titulo, "mergeCommit": {"oid": sha}}

    def ticket_partes(self, ticket, n=2):
        """Escribe `epic-x/tickets/<TICKET>.md` con `## Partes` de n viñetas."""
        ruta = os.path.join(self.gr, "epic-x", "tickets", ticket + ".md")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Partes\n\n" + "".join(
                f"- {ticket}-{i}\n" for i in range(1, n + 1)))
        return ruta

    def ticket_sin_partes(self, ticket):
        ruta = os.path.join(self.gr, "epic-x", "tickets", ticket + ".md")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\nSin partes declaradas.\n")
        return ruta

    def test_pr_mergeada_cierra_sin_trailer_ni_recibo(self):
        sha = "1" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        with status.con_forja(self.doble([self.pr(42, "MOTOR-X: avanza", sha)])), \
             status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "closed")
            self.assertEqual(status.migrar(self.gr, self.root),
                             ["epic-x/MOTOR-X: pending → closed: PR mergeada #42"])

    def test_entrega_fuera_de_main_cierra_por_pr_squash(self):
        # RUST-82 (2026-12-07): #1215 merged by squash; the delivered sha never
        # reaches main, so the merged PR title must still close the row.
        self.ancestros = ["4" * 40]
        self.tablero(["MOTOR-X"])
        pid = "MOTOR-X--PM-x--20261207000000-55555555"
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": pid, "ticket": "MOTOR-X", "project": self.proj,
                       "commit": "5" * 40, "status": "delivered", "gestion": self.gr}, f)
        with status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "in progress")
        with status.con_forja(self.doble([self.pr(45, "MOTOR-X", "4" * 40)])), \
             status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "closed")

    def test_solo_ultima_parte_cierra(self):
        sha = "2" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        primera = self.pr(43, "MOTOR-X: avanza (parte 1/2)", sha)
        ultima = self.pr(44, "MOTOR-X: avanza (parte 2/2)", sha)
        with status.con_forja(self.doble([primera])), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")
        with status.con_forja(self.doble([ultima])), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "closed")

    def test_sin_forja_rige_la_regla_de_hoy(self):
        sha = "3" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                celda="pending"), "pending")
        self.trailers = "MOTOR-X"
        self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                celda="pending"), "closed")

    def test_forja_caida_no_rompe_ni_cierra(self):
        self.tablero(["MOTOR-X"])

        def caida(repo, limite):
            raise OSError("forja sin red")

        with status.con_forja(caida), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")

    def test_20_filas_consultan_la_forja_una_sola_vez(self):
        tickets = [f"MOTOR-{i:02d}" for i in range(20)]
        self.tablero(tickets)
        llamadas = []
        prs = [self.pr(100 + i, f"{t}: avanza", "4" * 40) for i, t in enumerate(tickets)]
        self.ancestros = ["4" * 40]
        with status.con_forja(self.doble(prs, llamadas)), status.con_ascendientes():
            estados = [status.estado_derivado(t, self.gr, self.root, celda="pending")
                       for t in tickets]
        self.assertEqual(estados, ["closed"] * 20)
        self.assertEqual(len(llamadas), 1)
        self.assertEqual(llamadas[0][1], cierre_pr.LIMITE)

    def test_id_exacto_no_cierra_ticket_prefijo(self):
        sha = "5" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        with status.con_forja(self.doble([self.pr(45, "MOTOR-XY: otro ticket", sha)])), \
             status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")

    def test_merge_commit_fuera_de_main_no_cierra(self):
        self.ancestros = ["6" * 40]
        self.tablero(["MOTOR-X"])
        with status.con_forja(self.doble([self.pr(46, "MOTOR-X: otra base", "f" * 40)])), \
             status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")

    def test_puerto_real_pide_las_mergeadas_a_github(self):
        consultados = []

        def falso_gh(repo, *args):
            consultados.append([*args])
            return json.dumps([{
                "number": 47,
                "title": "MOTOR-X: avanza",
                "mergeCommit": {"oid": "7" * 40},
            }])

        with mock.patch.object(pr_watch, "_gh", side_effect=falso_gh):
            prs = pr_watch.merged_prs(self.proj, limite=25)
        self.assertEqual(prs[0]["number"], 47)
        self.assertEqual(consultados, [[
            'pr', 'list', '--state', 'merged', '--base', 'main',
            '--json', 'number,title,mergeCommit', '--limit', '25']])

    # CIERRE-POR-PARTES: con n ≥ 2 declaradas, el título confirma solo `(parte n/n)`.

    def test_partes_declaradas_titulo_sin_marca_no_cierra(self):
        sha = "8" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        self.ticket_partes("MOTOR-X")
        with status.con_forja(self.doble([
                self.pr(60, "MOTOR-X (paso previo): puente", sha)])), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")

    def test_partes_declaradas_titulo_plano_no_cierra(self):
        sha = "9" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        self.ticket_partes("MOTOR-X")
        with status.con_forja(self.doble([
                self.pr(61, "MOTOR-X: avanza", sha)])), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")

    def test_partes_declaradas_cierra_con_marca_final(self):
        sha = "a" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        self.ticket_partes("MOTOR-X")
        with status.con_forja(self.doble([
                self.pr(62, "MOTOR-X: termina (parte 2/2)", sha)])), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "closed")
            self.assertEqual(status.migrar(self.gr, self.root),
                             ["epic-x/MOTOR-X: pending → closed: PR mergeada #62"])

    def test_marca_con_total_distinto_del_declarado_no_cierra(self):
        sha = "b" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X"])
        self.ticket_partes("MOTOR-X", 3)
        with status.con_forja(self.doble([
                self.pr(63, "MOTOR-X: avanza (parte 2/2)", sha)])), status.con_ascendientes():
            self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                    celda="pending"), "pending")

    def test_sin_partes_declaradas_rige_la_regla_de_hoy(self):
        sha = "c" * 40
        self.ancestros = [sha]
        self.tablero(["MOTOR-X", "MOTOR-Y"])
        self.ticket_sin_partes("MOTOR-Y")  # MOTOR-X no tiene archivo de ticket
        prs = [self.pr(64, "MOTOR-X: avanza", sha), self.pr(65, "MOTOR-Y: avanza", sha)]
        with status.con_forja(self.doble(prs)), status.con_ascendientes():
            estados = [status.estado_derivado(t, self.gr, self.root, celda="pending")
                       for t in ("MOTOR-X", "MOTOR-Y")]
        self.assertEqual(estados, ["closed", "closed"])

    def test_partes_se_leen_una_vez_por_pasada(self):
        sha = "d" * 40
        self.ancestros = [sha]
        filas = ["MOTOR-X"] * 20
        self.tablero(filas)
        self.ticket_partes("MOTOR-X")
        lecturas, real = [], status.partes

        def contar(gr, ticket):
            lecturas.append(ticket)
            return real(gr, ticket)

        prs = [self.pr(66, "MOTOR-X: termina (parte 2/2)", sha)]
        with mock.patch.object(status, "partes", side_effect=contar), \
                status.con_forja(self.doble(prs)), status.con_ascendientes():
            estados = [status.estado_derivado("MOTOR-X", self.gr, self.root, celda="pending")
                       for _ in filas]
        self.assertEqual(lecturas, ["MOTOR-X"])
        self.assertEqual(estados, ["closed"] * 20)

    def test_trailer_sigue_cerrando_con_partes(self):
        self.tablero(["MOTOR-X"])
        self.ticket_partes("MOTOR-X")
        self.trailers = "MOTOR-X"
        self.assertEqual(status.estado_derivado("MOTOR-X", self.gr, self.root,
                                                celda="pending"), "closed")


if __name__ == "__main__":
    unittest.main()
