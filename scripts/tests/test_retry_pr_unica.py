"""RETRY-PR-UNICA: el retry reusa la PR aunque el recibo no traiga `ticket`.

C1-C8 y C10 con dobles: `gh`, `launch_records`, `pull_identity`, `git`,
`register_pr`, `motor.despertar` y el reloj (`reloj_simulado`) son falsos. Reales son
`rama_de_pr`, `reusar_rama`, `asegurar`, `aplica`, `avanzar` y `transicionar`.
Sin red, sin reloj y sin fondo. La #790 (punto 4 / C9) no se toca aquí.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import engine_register as motor_registrar; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from worktree_fixture import reloj_simulado  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TICKET = "AVISO-SE-REPITE"
OTRO = "PATRONES-DISPERSOS"
PM = "PM-urgencias"
R1 = f"{TICKET}--{PM}--20261129211316-19259"
R2 = f"{TICKET}--{PM}--20261129213539-27612"
R3 = f"{OTRO}--{PM}--20261129214036-76797"
BASE = "0" * 40
HEAD1 = "a" * 40
HEAD2 = "b" * 40
PR_VIEJA = 10
PR_NUEVA = 11
PR_OTRA = 12


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="retry-pr-unica-")
        self.addCleanup(tmp.cleanup)
        raiz = Path(tmp.name)
        self.root = str(raiz / "gestion" / "inbox")
        Path(self.root, ".lanzar").mkdir(parents=True)
        self.gestion = raiz / "gestion"
        self.project = raiz / "app"
        self.project.mkdir()
        config_local(self.project).write_text(f'gestion = "{self.gestion}"\n')
        self.entries = {}
        for pid, ticket, retry in ((R1, TICKET, False), (R2, TICKET, True),
                                   (R3, OTRO, True)):
            self.entries[pid] = {
                "id": pid, "ticket": ticket, "pm": PM, "retry": retry,
                "project": str(self.project), "branch": "dev/" + pid,
                "base": BASE, "directory": str(self.project / ("wt-" + pid)),
                "gestion": str(self.gestion), "session": "ses_" + pid,
            }
        self.pulls = []
        self.creadas, self.cerradas, self.registros = [], [], []
        self.falla_registro = False
        self.falla_close = False
        self.proxima_pr = PR_VIEJA
        self.rama_creada = self.entries[R1]["branch"]
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "launch_records", side_effect=self._launch_records).start()
        patch.object(nucleo, "_entry", side_effect=self._entry).start()
        patch.object(abrir_pr, "git", side_effect=self._git).start()
        patch.object(pr_watch, "_gh", side_effect=self._gh).start()
        patch.object(pr_watch, "pull_identity", side_effect=self._pull_identity).start()
        patch.object(registro, "register_pr", side_effect=self._registrar).start()
        patch.object(motor, "despertar", return_value=None).start()

    def _launch_records(self, root):
        return [dict(e) for e in self.entries.values()]

    def _entry(self, root, pid):
        return dict(self.entries[pid])

    def _git(self, repo, *args):
        if args[:1] == ("rev-parse",) and args[-1] == "HEAD":
            return HEAD1
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"
        if args[:2] == ("push", "origin"):
            return ""
        raise AssertionError(f"git inesperado en el doble: {args}")

    def _pull(self, numero, rama, *, estado="open", sha=HEAD1):
        return {"number": numero, "state": estado, "draft": False, "title": TICKET,
                "html_url": f"https://github.com/owner/app/pull/{numero}",
                "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
                "head": {"ref": rama, "sha": sha, "repo": {"full_name": "owner/app"}}}

    def _gh(self, repo, *args):
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:1] == ("api",) and any("pulls?" in a for a in args):
            return json.dumps([self.pulls])  # una página, sin red
        if args[:2] == ("pr", "create"):
            self.creadas.append(args)
            numero = self.proxima_pr
            self.pulls.append(self._pull(numero, self.rama_creada))
            return f"https://github.com/owner/app/pull/{numero}\n"
        if args[:2] == ("pr", "close"):
            self.cerradas.append(args)
            if self.falla_close:
                raise ValueError("gh: red caída")
            return ""
        raise AssertionError(f"gh inesperado en el doble: {args}")

    def _pull_identity(self, repo, number, *, require_open=False):
        pr = next((p for p in self.pulls if p["number"] == number), None)
        if pr is None:
            raise ValueError("PR no encontrada")
        if require_open and (pr.get("state") != "open" or pr.get("merged") is True):
            raise ValueError("el PR ya no está abierto para revisión")
        head = pr["head"]
        return {"pr": number, "pr_repo": "owner/app", "pr_branch": head["ref"],
                "pr_head": head["sha"], "pr_title": pr["title"]}

    def _registrar(self, root, pid, numero, sha, *, via_linea=False):
        if self.falla_registro:
            raise ValueError("candado rojo-sin-fix")
        self.registros.append((pid, numero, sha, via_linea))
        ruta = nucleo.receipt(root, pid)
        datos = json.loads(ruta.read_text())
        datos.update(pr=numero, pr_head=sha,
                     pr_branch=datos.get("pr_abierta_rama") or datos.get("branch"),
                     pr_repo="owner/app")
        inbox.write_request(str(ruta), datos)
        return datos

    def _recibo(self, pid, *, ticket=None, **campos):
        e = self.entries[pid]
        datos = {"id": pid, "project": e["project"], "branch": e["branch"],
                 "base": BASE, "gestion": e["gestion"], "directory": e["directory"],
                 "session": e["session"], "status": "delivered", "commit": HEAD1}
        if ticket is not None:
            datos["ticket"] = ticket
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)
        return datos

    def _leer(self, pid):
        return json.loads(nucleo.receipt(self.root, pid).read_text())


@integracion
class ResuelveTicketTest(Base):
    def test_criterio1_recibo_sin_ticket_se_resuelve_por_el_log(self):
        self._recibo(R1, pr=PR_VIEJA, pr_branch=self.entries[R1]["branch"])
        self.assertEqual(abrir_pr.rama_de_pr(self.root, TICKET),
                         (self.entries[R1]["branch"], PR_VIEJA))

    def test_criterio2_pr_abierta_cuenta_para_rama_de_pr(self):
        self._recibo(R1, pr_abierta=PR_VIEJA, pr_abierta_rama=self.entries[R1]["branch"])
        self.assertEqual(abrir_pr.rama_de_pr(self.root, TICKET),
                         (self.entries[R1]["branch"], PR_VIEJA))

    def test_criterio3_reusar_rama_solo_con_retry_y_sin_linea(self):
        self._recibo(R1, pr=PR_VIEJA, pr_branch=self.entries[R1]["branch"])
        rama = self.entries[R1]["branch"]
        entrada = dict(self.entries[R2])
        self.assertIs(abrir_pr.reusar_rama(self.root, entrada), entrada)
        self.assertEqual((entrada["branch"], entrada.get("rama_pr"), entrada.get("pr_retry")),
                         (rama, rama, PR_VIEJA))
        sin_retry = dict(self.entries[R2], retry=False)
        self.assertIs(abrir_pr.reusar_rama(self.root, sin_retry), sin_retry)
        self.assertNotIn("rama_pr", sin_retry)
        con_linea = dict(self.entries[R2], linea="n")
        self.assertIs(abrir_pr.reusar_rama(self.root, con_linea), con_linea)
        self.assertNotIn("rama_pr", con_linea)


@integracion
class PersistePrTest(Base):
    def test_criterio4_asegurar_anota_antes_de_registrar_y_aplica_sigue_true(self):
        self._recibo(R1)
        self.pulls.append(self._pull(PR_VIEJA, self.entries[R1]["branch"]))
        self.falla_registro = True
        with self.assertRaises(ValueError):
            motor_registrar.avanzar(self.root, dict(self.entries[R1]), self._leer(R1))
        recibo = self._leer(R1)
        self.assertEqual(recibo["pr_abierta"], PR_VIEJA)
        self.assertEqual(recibo["pr_abierta_rama"], self.entries[R1]["branch"])
        self.assertNotIn("pr", recibo)
        self.assertEqual(self.creadas, [])
        self.assertTrue(motor_registrar.aplica(self.root, dict(self.entries[R1]), recibo))

    def test_criterio5_aviso_se_repite_reencuentra_la_pr_sin_crear_otra(self):
        # R1: entregó, creó la #10 y `register_pr` falló: el recibo no tiene `pr`.
        self._recibo(R1)  # lanzador viejo: sin `ticket` en el recibo
        self.falla_registro = True
        with self.assertRaises(ValueError):
            motor_registrar.avanzar(self.root, dict(self.entries[R1]), self._leer(R1))
        self.assertEqual(len(self.creadas), 1)
        self.assertEqual(self._leer(R1)["pr_abierta"], PR_VIEJA)

        # R2: retry (sin `ticket` en el recibo). El log resuelve el ticket y
        # `reusar_rama` apunta a la rama de R1; `asegurar` reencuentra la PR.
        self._recibo(R2)
        entrada = dict(self.entries[R2])
        abrir_pr.reusar_rama(self.root, entrada)
        self.assertEqual((entrada["branch"], entrada["pr_retry"]),
                         (self.entries[R1]["branch"], PR_VIEJA))
        self.assertEqual(abrir_pr.asegurar(self.root, R2), (PR_VIEJA, HEAD1))
        self.assertEqual(len(self.creadas), 1)  # ningún `gh pr create` para R2
        self.assertEqual(self._leer(R2)["pr_abierta"], PR_VIEJA)


@integracion
class CierraSupersededTest(Base):
    def _preparar(self, *, pr_vieja=PR_VIEJA, pr_nueva=PR_NUEVA,
                  estado_vieja="open", ticket_r1=None):
        self._recibo(R1, status="superseded", superseded_by=R2, ticket=ticket_r1,
                     pr=pr_vieja, pr_branch=self.entries[R1]["branch"])
        self.pulls.append(self._pull(pr_vieja, self.entries[R1]["branch"],
                                     estado=estado_vieja))
        self._recibo(R2)
        parche = patch.object(abrir_pr, "asegurar", return_value=(pr_nueva, HEAD2))
        parche.start()
        return parche

    def test_criterio6_cierra_una_vez_la_pr_superseded(self):
        self._preparar()
        motor_registrar.avanzar(self.root, dict(self.entries[R2]), self._leer(R2))
        self.assertEqual(len(self.cerradas), 1)
        self.assertEqual(self.cerradas[0],
                         ("pr", "close", str(PR_VIEJA), "--comment",
                          f"Reemplazada por #{PR_NUEVA} ({R2})"))
        self.assertEqual(self._leer(R2)["pr"], PR_NUEVA)

    def test_criterio6_misma_pr_no_se_cierra(self):
        self._preparar(pr_nueva=PR_VIEJA)
        motor_registrar.avanzar(self.root, dict(self.entries[R2]), self._leer(R2))
        self.assertEqual(self.cerradas, [])
        self.assertEqual(self._leer(R2)["pr"], PR_VIEJA)

    def test_criterio6_pr_ya_cerrada_no_se_cierra(self):
        self._preparar(estado_vieja="closed")
        motor_registrar.avanzar(self.root, dict(self.entries[R2]), self._leer(R2))
        self.assertEqual(self.cerradas, [])
        self.assertEqual(self._leer(R2)["pr"], PR_NUEVA)

    def test_criterio7_fallo_del_gh_no_impide_el_registro(self):
        self._preparar()
        self.falla_close = True
        motor_registrar.avanzar(self.root, dict(self.entries[R2]), self._leer(R2))
        self.assertEqual(self._leer(R2)["pr"], PR_NUEVA)
        self.assertEqual(len(self.cerradas), 1)
        self.assertIn("red caída", self._leer(R2)["cierre_pr_fallido"][0])

    def test_criterio8_agrupa_por_ticket_del_log_y_no_cierra_otro_ticket(self):
        self._preparar()  # R1 `superseded` sin `ticket`: se resuelve por el log
        self._recibo(R3, status="superseded", superseded_by=R2, ticket=OTRO,
                     pr=PR_OTRA, pr_branch=self.entries[R3]["branch"])
        self.pulls.append(self._pull(PR_OTRA, self.entries[R3]["branch"]))
        motor_registrar.avanzar(self.root, dict(self.entries[R2]), self._leer(R2))
        self.assertEqual([c[2] for c in self.cerradas], [str(PR_VIEJA)])


@integracion
class AislamientoTest(Base):
    def test_criterio10_dobles_activos_sin_sueno_ni_red(self):
        self.assertTrue(hasattr(nucleo.launch_records, "mock"))
        self.assertTrue(hasattr(pr_watch._gh, "mock"))
        self.assertTrue(hasattr(pr_watch.pull_identity, "mock"))
        reloj = reloj_simulado()  # reloj doble: ninguna prueba duerme el proceso
        self.assertTrue(reloj.esperar(lambda: True, 5))
        self.assertEqual(reloj.ahora(), 0.0)


if __name__ == "__main__":
    unittest.main()
