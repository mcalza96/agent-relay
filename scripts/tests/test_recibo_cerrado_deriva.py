#!/usr/bin/env python3
"""RECIBO-CERRADO-DERIVA: un recibo puesto en main deriva closed aunque su commit se reescribiera.

2026-11-26 (M-4167, M-4168, M-4182): en costos, 6 filas con PR mergeada y recibo
`closed` seguían `reported` porque el commit entregado se reescribió al
reubicarse; dos `returned` caducados nunca se escribían; AUD-ITR-06 (entrega
vacía sobre un cambio ya en main) quedaba `in progress`. Un solo predicado,
`status.en_main`, decide si un recibo está puesto.

Candados (git real, origin bare temporal):
1. Recibo con PR y status `closed`, commit fuera de main: closed.
2. Recibo con `integrado` en main y commit reescrito: closed.
3. Recibo con PR, sin cierre ni `integrado`, que aporta un cambio: reported.
3b. `returned` con entrega en main: `sincronizar` lo escribe closed; uno vigente no cambia.
3c. Entrega cuya fusión con main deja el tree de main: closed.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import cierre_auto  # noqa: E402
import status  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def fila(ticket, estado):
    return f"| {ticket} título | LANE | — | {estado} | PM-a | - | 2026-11-24 |"


@integracion
@lento("git real: repo temporal con origin/main y commits reescritos")
class ReciboCerradoDerivaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.ges = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.ges, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.ges, "epic-x", "tickets"))
        for parche in (mock.patch.dict(os.environ, {"SCRUM_GESTION": self.ges}),
                       mock.patch.object(status.gmod, "commitear", return_value=None)):
            parche.start()
            self.addCleanup(parche.stop)
        self.proj = os.path.join(tmp.name, "proj")
        self.correr(tmp.name, "init", "--bare", "-q", "origin.git")
        self.correr(tmp.name, "init", "-q", "-b", "main", "proj")
        self.correr(self.proj, "remote", "add", "origin", os.path.join(tmp.name, "origin.git"))
        self.base = self.commit("base.txt", "base")
        self.publicar()
        self.n = 0

    def correr(self, cwd, *args):
        return subprocess.run(["git", "-C", cwd, "-c", "user.name=t", "-c", "user.email=t@t", *args],
                              check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, nombre, texto, mensaje=None, desde=None):
        if desde:
            self.correr(self.proj, "checkout", "-q", "--detach", desde)
        with open(os.path.join(self.proj, nombre), "w", encoding="utf-8") as f:
            f.write(texto + "\n")
        self.correr(self.proj, "add", nombre)
        self.correr(self.proj, "commit", "-qm", mensaje or nombre)
        sha = self.correr(self.proj, "rev-parse", "HEAD")
        self.correr(self.proj, "checkout", "-q", "main")
        return sha

    def publicar(self):
        self.correr(self.proj, "push", "-q", "origin", "main")
        self.correr(self.proj, "fetch", "-q", "origin")

    def recibo(self, ticket, commit, **extra):
        self.n += 1
        pid = f"{ticket}--PM-a--20261125120000-{self.n}"
        datos = {"id": pid, "ticket": ticket, "project": self.proj, "commit": commit,
                 "status": "delivered", "gestion": self.ges, **extra}
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def tablero(self, *filas):
        with open(os.path.join(self.ges, "epic-x", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")

    def estado_escrito(self, ticket):
        with open(os.path.join(self.ges, "epic-x", "STATUS.md"), encoding="utf-8") as f:
            for linea in f:
                c = cierre_auto._celdas(linea)
                if c and len(c) >= 4 and c[0].startswith(ticket + " "):
                    return status.estado_de(c[3])
        raise AssertionError(f"sin fila de {ticket}")

    def test_recibo_cerrado_con_commit_fuera_de_main_deriva_closed(self):
        dev = self.commit("t1.txt", "cambio propio", desde=self.base)
        self.tablero(fila("T-1", "reported"))
        self.recibo("T-1", dev, pr=1, status="closed")
        self.assertEqual(status.estado_derivado("T-1", self.ges), "closed")

    def test_integrado_en_main_con_commit_reescrito_deriva_closed(self):
        dev = self.commit("t2.txt", "cambio", desde=self.base)
        self.commit("t2.txt", "cambio reubicado", mensaje="reubicado")
        self.publicar()
        integrado = self.correr(self.proj, "rev-parse", "origin/main")
        self.tablero(fila("T-2", "reported"))
        self.recibo("T-2", dev, pr=2, integrado=integrado)
        self.assertEqual(status.estado_derivado("T-2", self.ges), "closed")

    def test_pr_abierta_que_aporta_un_cambio_sigue_reported(self):
        dev = self.commit("t3.txt", "cambio sin integrar", desde=self.base)
        self.tablero(fila("T-3", "reported"))
        self.recibo("T-3", dev, pr=3)
        self.assertEqual(status.estado_derivado("T-3", self.ges), "reported")

    def test_entrega_que_no_aporta_a_main_deriva_closed(self):
        dev = self.commit("t4.txt", "mismo cambio", mensaje="del dev", desde=self.base)
        self.commit("t4.txt", "mismo cambio", mensaje="ya integrado por otro camino")
        self.publicar()
        self.tablero(fila("T-4", "in progress"))
        self.recibo("T-4", dev)
        self.assertEqual(status.estado_derivado("T-4", self.ges), "closed")

    def test_returned_caducado_se_escribe_y_el_vigente_no(self):
        en_main = self.commit("r1.txt", "entregado")
        self.publicar()
        vigente = self.commit("r2.txt", "sin integrar", desde=self.base)
        self.tablero(fila("R-1", "returned"), fila("R-2", "returned"))
        self.recibo("R-1", en_main)
        self.recibo("R-2", vigente, pr=5)
        status.sincronizar(self.ges, hoy="2026-11-26")
        self.assertEqual(self.estado_escrito("R-1"), "closed")
        self.assertEqual(self.estado_escrito("R-2"), "returned")


if __name__ == "__main__":
    unittest.main()
