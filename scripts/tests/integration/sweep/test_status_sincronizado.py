#!/usr/bin/env python3
"""STATUS-SINCRONIZADO: el fondo escribe el estado derivado en la misma vuelta.

Candados: rojo sin el fix, manuales intactos, edición concurrente conservada,
segunda vuelta sin commit y motivo de PR abierta. Git temporales con un bare
como origin: sin red y sin tocar la gestión real.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import repo_base  # noqa: E402
import sweep.sweep as barrido  # noqa: E402
import board.auto_close as cierre_auto  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.config as gestion  # noqa: E402
import core.projects as proyectos  # noqa: E402
import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HOY = "2026-11-25"
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def fila(ticket, estado):
    return f"| {ticket} título | LANE | — | {estado} | PM-a | - | 2026-11-24 |"


@integracion
@lento('git real: repos temporales con origin/main para migrar y sincronizar')
class StatusSincronizadoTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="status-sincronizado-plantilla-")
        base = cls.tmp_plantilla.name
        ges = os.path.join(base, "gestion")
        os.makedirs(ges)
        subprocess.run(["git", "-C", ges, "init", "-q", "-b", "main"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", ges, "config", "user.name", "t"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", ges, "config", "user.email", "t@t"],
                       check=True, capture_output=True)
        with open(os.path.join(ges, "README.md"), "w", encoding="utf-8") as f:
            f.write("gestion\n")
        subprocess.run(["git", "-C", ges, "add", "README.md"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", ges, "commit", "-qm", "base gestion"],
                       check=True, capture_output=True)
        origin = os.path.join(base, "origin.git")
        subprocess.run(["git", "init", "--bare", "-q", origin],
                       check=True, capture_output=True)
        proj = os.path.join(base, "proj")
        os.mkdir(proj)
        subprocess.run(["git", "init", "-q", "-b", "main", proj],
                       check=True, capture_output=True)
        cls.tpl_ges = ges
        cls.tpl_origin = origin
        cls.tpl_proj = proj

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.ges = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.ges, "inbox")
        repo_base.clonar(self.ges, origen=self.tpl_ges)
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.ges, "epic-x", "tickets"))
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": self.ges})
        env.start()
        self.addCleanup(env.stop)
        # La gestión también es repo: así `commitear` deja commits contables.
        self.origin = os.path.join(self.tmp.name, "origin.git")
        self.proj = os.path.join(self.tmp.name, "proj")
        repo_base.clonar(self.origin, origen=self.tpl_origin)
        repo_base.clonar(self.proj, origen=self.tpl_proj)
        repo_base.configurar_remote(self.proj, self.origin)

    def git(self, cwd, *args):
        subprocess.run(["git", "-C", cwd, *args], check=True, capture_output=True)

    def commit(self, texto):
        with open(os.path.join(self.proj, "app.txt"), "w", encoding="utf-8") as f:
            f.write(texto + "\n")
        self.git(self.proj, "add", "app.txt")
        self.git(self.proj, "-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", texto)
        return subprocess.run(["git", "-C", self.proj, "rev-parse", "HEAD"],
                              check=True, capture_output=True, text=True).stdout.strip()

    def push(self):
        self.git(self.proj, "push", "-q", "origin", "main")

    def commits_gestion(self):
        return int(subprocess.run(["git", "-C", self.ges, "rev-list", "--count", "HEAD"],
                                  check=True, capture_output=True, text=True).stdout.strip())

    def tablero(self, *filas):
        ruta = os.path.join(self.ges, "epic-x", "STATUS.md")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")
        return ruta

    def celdas(self, ticket):
        ruta = os.path.join(self.ges, "epic-x", "STATUS.md")
        with open(ruta, encoding="utf-8") as f:
            for linea in f:
                c = cierre_auto._celdas(linea)
                if c and len(c) >= 4 and (c[0] == ticket or c[0].startswith(ticket + " ")):
                    return c
        raise AssertionError(f"sin fila de {ticket}")

    def celda(self, ticket):
        return self.celdas(ticket)[3]

    def recibo(self, ticket, commit, pr=False):
        pid = f"{ticket}--PM-a--20261125120000-1"
        datos = {"id": pid, "ticket": ticket, "project": self.proj,
                 "commit": commit, "status": "delivered", "gestion": self.ges}
        if pr:
            datos["pr"] = 42
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def test_una_vuelta_deja_migrar_vacio_y_commitea(self):
        """Rojo sin el fix: la fila sigue pending y `migrar` no se vacía."""
        sha = self.commit("entrega")
        self.push()
        self.tablero(fila("T-1", "pending"))
        self.recibo("T-1", sha)
        antes = self.celdas("T-1")
        n = self.commits_gestion()
        esperado = "epic-x/T-1: pending → closed: entrega en origin/main"
        self.assertEqual(status.migrar(self.ges), [esperado])

        self.assertEqual(status.sincronizar(self.ges, hoy=HOY), [esperado])
        self.assertEqual(self.celda("T-1"), "closed (auto: entrega en origin/main) 2026-11-25")
        self.assertEqual(status.migrar(self.ges), [])
        self.assertEqual(self.commits_gestion(), n + 1)
        despues = self.celdas("T-1")
        self.assertEqual([c for i, c in enumerate(despues) if i not in (3, 6)],
                         [c for i, c in enumerate(antes) if i not in (3, 6)])
        self.assertEqual(despues[6], HOY)

    def test_manuales_no_cambian_ni_commitean(self):
        sha = self.commit("entrega manuales")
        self.push()
        self.tablero(fila("M-1", "deferred (espera dueño)"),
                     fila("M-2", "dropped 2026-11-01 (lo cubre OTRO)"),
                     fila("M-3", "returned"))
        for t in ("M-1", "M-2"):
            self.recibo(t, sha)
        self.recibo("M-3", self.commit("entrega M-3 sin push"))  # returned vigente: su entrega no está en main
        antes = [self.celda(t) for t in ("M-1", "M-2", "M-3")]
        n = self.commits_gestion()

        self.assertEqual(status.sincronizar(self.ges, hoy=HOY), [])
        self.assertEqual([self.celda(t) for t in ("M-1", "M-2", "M-3")], antes)
        self.assertEqual(self.commits_gestion(), n)

    def test_edicion_concurrente_de_otra_fila_se_conserva(self):
        sha = self.commit("entrega concurrente")
        self.push()
        self.tablero(fila("T-3", "pending"), fila("OTRA", "pending"))
        self.recibo("T-3", sha)
        real = status._escribir_atomico
        vecinos = {"veces": 0}

        def intervenir(ruta, antes, lineas):
            if vecinos["veces"] == 0:
                vecinos["veces"] += 1
                with open(ruta, encoding="utf-8") as f:
                    texto = f.read()
                texto = texto.replace("| OTRA título | LANE |", "| OTRA título editada | LANE |")
                with open(ruta, "w", encoding="utf-8") as f:
                    f.write(texto)
            return real(ruta, antes, lineas)

        with mock.patch.object(status, "_escribir_atomico", side_effect=intervenir):
            status.sincronizar(self.ges, hoy=HOY)

        self.assertEqual(vecinos["veces"], 1)  # el candado detectó el cambio
        self.assertEqual(self.celda("T-3"), "closed (auto: entrega en origin/main) 2026-11-25")
        self.assertEqual(self.celdas("OTRA")[0], "OTRA título editada")
        self.assertEqual(self.celda("OTRA"), "pending")
        self.assertEqual(status.migrar(self.ges), [])

    def test_segunda_vuelta_sin_cambios_no_hace_commit(self):
        sha = self.commit("entrega unica")
        self.push()
        self.tablero(fila("T-4", "in progress"))
        self.recibo("T-4", sha)
        n = self.commits_gestion()
        with mock.patch.object(gestion, "commitear", wraps=gestion.commitear) as commitear:
            status.sincronizar(self.ges, hoy=HOY)
            self.assertEqual(commitear.call_count, 1)
            self.assertEqual(status.sincronizar(self.ges, hoy=HOY), [])
            self.assertEqual(commitear.call_count, 1)
        self.assertEqual(self.celda("T-4"), "closed (auto: entrega en origin/main) 2026-11-25")
        self.assertEqual(self.commits_gestion(), n + 1)

    def test_pr_abierta_escribe_reported_con_el_motivo(self):
        sha = self.commit("entrega con PR")
        self.tablero(fila("T-5", "launched"))
        self.recibo("T-5", sha, pr=True)
        self.assertEqual(status.sincronizar(self.ges, hoy=HOY),
                         ["epic-x/T-5: ? → reported: PR registrada abierta en el recibo"])
        self.assertEqual(self.celda("T-5"),
                         "reported (auto: PR registrada abierta en el recibo) 2026-11-25")
        self.assertEqual(status.migrar(self.ges), [])

    def test_error_de_sincronizar_se_registra_y_no_tumba_el_barrido(self):
        casa = os.path.join(self.tmp.name, "casa")
        repo = os.path.realpath(os.path.join(self.tmp.name, "repo"))
        os.makedirs(os.path.join(repo, ".git"))
        os.makedirs(os.path.join(self.ges, "inbox", ".sesiones"), exist_ok=True)
        proyectos.registrar(repo, self.ges, casa=casa)
        claves = ("AGENT_RELAY_DIR",)
        viejos = {k: os.environ.get(k) for k in claves}
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")

        def restaurar():
            for k, v in viejos.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v

        self.addCleanup(restaurar)
        with (mock.patch.object(barrido, "barrer", return_value=[]),
              mock.patch.object(gate_cola, "drenar", return_value=[]),
              mock.patch.object(status, "sincronizar",
                                side_effect=RuntimeError("sync rota"))):
            salidas = barrido.barrer_fondo(casa=casa)

        self.assertTrue(any("sincronizar: error (sync rota)" in s for s in salidas), salidas)
        self.assertTrue(any(s.endswith(": sin novedades") for s in salidas), salidas)
        self.assertTrue(any(s.startswith("gate:") for s in salidas), salidas)


if __name__ == "__main__":
    unittest.main()
