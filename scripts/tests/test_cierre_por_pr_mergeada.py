#!/usr/bin/env python3
"""CIERRE-POR-PR-MERGEADA: tercera fuente de `closed`, por PR mergeada a main.

Candados (todos con dobles: ningún test lanza proceso ni consulta red):
1. PR mergeada «MOTOR-X: …» con merge commit en `origin/main` cierra sin trailer ni recibo.
2. «(parte 1/2)» no cierra; «(parte 2/2)» sí.
3. Sin forja o con la forja caída, rige la regla de hoy: con trailer cierra, sin él no.
4. 20 filas en una pasada consultan la forja una sola vez.
5. «MOTOR-XY: …» no cierra MOTOR-X (ID exacto).
Extra: el merge commit debe estar en `origin/main`; el puerto real consulta `gh`.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import cierre_pr  # noqa: E402
import pr_watch  # noqa: E402
import proyectos  # noqa: E402
import status  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class R:
    def __init__(self, returncode, stdout=""):
        self.returncode, self.stdout = returncode, stdout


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
            return R(0, self.trailers + "\n" if self.trailers else "")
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


if __name__ == "__main__":
    unittest.main()
