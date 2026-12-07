"""RETRY-PR-UNICA: el retry reusa la PR aunque el recibo no traiga `ticket`.

C1-C3 y C10 con dobles: `gh`, `launch_records`, `pull_identity`, `git` y el reloj
(`reloj_simulado`) son falsos. Reales son `rama_de_pr` y `reusar_rama`. Sin red,
sin reloj y sin fondo. C4-C8 (registro y cierre del superseded por el motor)
viven en Rust (RUST-65): `relay-engine/tests/motor_reglas.rs` y `motor_pr_unica.rs`.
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
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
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
