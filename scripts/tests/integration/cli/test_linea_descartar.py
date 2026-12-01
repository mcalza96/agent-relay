"""Candados de aceptación para descartar y reabrir líneas.

Borrar, no archivar (LINEA-CIERRE-LIMPIO punto 5): el retiro guarda el tip en
`sha_final` (y el remoto en `sha_remoto` si difería); ningún ref `archive/*`
se crea, ni local ni remoto. El respaldo es el SHA registrado, no una rama.
"""
import json
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch
import unittest

from integracion import integracion
from dw_fixture import DevWorktreeFixture
from worktree import lines as dw_lineas; from worktree import state as dw_nucleo
import cli.dev_worktree as dev_worktree
import worktree.pr_watch as pr_watch
from worktree_fixture import lento  # noqa: E402


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


@integracion
@lento('git real: refs, push/fetch a remoto bare y worktrees temporales')
class LineaDescartarTest(unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit
    prefijo, prefijo_linea = DevWorktreeFixture.prefijo, DevWorktreeFixture.prefijo_linea

    def abrir(self):
        return dw_lineas.open_line(str(self.root), "repost", "PM-test", str(self.project))

    def entrega_integrada(self):
        _, entry, _ = self.prefijo_linea('repost', 'entrega uno', 'T-1--PM-test--001', integrar=True)
        return entry

    def gh_descartar(self, calls, state="open", refs=None, falla_cierre=None):
        refs = {"pm/repost": self.git("rev-parse", "pm/repost")} if refs is None else refs
        remote = self.base / "remote.git"
        subprocess.run(["git", "init", "--bare", str(remote)], check=True, capture_output=True)
        self.git("config", "remote.origin.pushurl", str(remote))
        subprocess.run(["git", "-C", str(self.project), "push", str(remote), "main:refs/heads/main"],
                       check=True, capture_output=True)
        for ref, sha in refs.items():
            subprocess.run(["git", "-C", str(self.project), "push", str(remote),
                            f"{sha}:refs/heads/{ref}"], check=True, capture_output=True)
        def gh(repo, *args):
            calls.append(args)
            if args[:2] == ("pr", "close") and falla_cierre is not None:
                raise ValueError(falla_cierre)
            if args == ("api", "repos/owner/app/pulls/7"):
                return json.dumps({"state": state, "merged": False})
            return "{}"
        return patch.object(pr_watch, "_gh", side_effect=gh)

    def test_descarta_con_remoto_divergente_guarda_ambos_sha_sin_archivar(self):
        line = self.abrir()
        # El remoto obtiene un commit hermano desde main; el tip local no se publica.
        main_sha = self.git_fixture("rev-parse", "main")
        self.git_fixture("checkout", "-qb", "caso-remoto", "main")
        self.git_fixture("commit", "--allow-empty", "-qm", "historia remota", repo=self.project)
        remote_sha = self.git_fixture("rev-parse", "HEAD")
        self.git_fixture("checkout", "-q", "main")
        self.git_fixture("commit", "--allow-empty", "-qm", "commit local", repo=line["directory"])
        local_sha = self.git_fixture("rev-parse", "HEAD", repo=line["directory"])
        self.assertNotEqual(local_sha, remote_sha)
        self.assertNotEqual(self.git_fixture("merge-base", local_sha, remote_sha), local_sha)
        self.assertNotEqual(self.git_fixture("merge-base", local_sha, remote_sha), remote_sha)
        calls = []
        with self.gh_descartar(calls, refs={"pm/repost": remote_sha}):
            bare = self.base / "remote.git"
            # El push por PATH no crea tracking refs: se registra el remoto
            # divergente como lo vería un fetch (solo lectura, sin red).
            self.git_fixture("update-ref", "refs/remotes/origin/pm/repost", remote_sha)
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "preservar"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "preservar")
        self.assertEqual(saved["sha_final"], local_sha)
        self.assertEqual(saved["sha_remoto"], remote_sha)
        self.assertIn("no se borra", saved["rama-remota"])
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        refs = _proceso(["git", "ls-remote", str(self.base / "remote.git"), "refs/heads/archive/*"],
                              check=True, capture_output=True, text=True).stdout
        self.assertEqual(refs, "")
        publicado = _proceso(["git", "ls-remote", str(self.base / "remote.git"), "refs/heads/pm/repost"],
                                   check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(publicado, [remote_sha, "refs/heads/pm/repost"])
        self.assertIn(main_sha, self.git_fixture("rev-list", "--all", repo=str(self.base / "remote.git")))
        # Sin pérdida: cada tip existe en su repo (el local ya no se publica,
        # el remoto divergente se conserva) y ambos quedan en el registro.
        for sha in (local_sha, remote_sha):
            _proceso(["git", "-C", str(self.project), "cat-file", "-e", sha], check=True)
        _proceso(["git", "--git-dir", str(self.base / "remote.git"), "cat-file", "-e", remote_sha],
                       check=True)

    def test_sin_remoto_guarda_sha_final_sin_archivar(self):
        line = self.abrir()
        self.git_fixture("commit", "--allow-empty", "-qm", "solo local", repo=line["directory"])
        sha = self.git_fixture("rev-parse", "HEAD", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls, refs={}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "local"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "local")
        self.assertEqual(saved["sha_final"], sha)
        self.assertNotIn("sha_remoto", saved)
        self.assertNotIn("archivada", saved)
        self.assertNotIn("archivo_sha", saved)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertEqual(calls, [])

    def test_sin_remoto_linea_nueva_registra_tip_real_sin_archivar(self):
        line = self.abrir()
        tip = self.git_fixture("rev-parse", "pm/repost")
        calls = []
        with self.gh_descartar(calls, refs={}):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "vacía"])
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "vacía")
        self.assertEqual(saved["sha_final"], tip)
        self.assertEqual(saved["sha_final"], self.git_fixture("rev-parse", "main"))
        self.assertNotIn("sha_remoto", saved)
        self.assertNotIn("archivada", saved)
        self.assertNotIn("archivo_sha", saved)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertEqual(calls, [])

    def test_reintento_completa_retiro_a_medias_sin_archivar(self):
        line = self.abrir()
        sha = self.git_fixture("rev-parse", "HEAD", repo=line["directory"])
        calls = []
        # El fix movió el unlock a `unlock_tolerante`, que resuelve `git` en
        # `dw.nucleo` (alias de `worktree/state.py`), no en `dw.lineas`.
        original_git = dw_nucleo.git
        with self.gh_descartar(calls):
            def fail_remove(repo, *args):
                if args[:2] == ("worktree", "unlock"):
                    raise ValueError("fallo local simulado")
                return original_git(repo, *args)
            with patch.object(dw_nucleo, "git", side_effect=fail_remove):
                with self.assertRaisesRegex(ValueError, "fallo local simulado"):
                    dw_lineas.discard_line(str(self.root), "repost", "reintento")
            self.assertTrue(Path(line["directory"]).exists())
            self.assertEqual(self.git_fixture("rev-parse", "pm/repost"), sha)
            self.assertNotIn("sha_final", json.loads((self.root / ".lineas/repost.json").read_text()))
            dw_lineas.discard_line(str(self.root), "repost", "reintento")
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "reintento")
        self.assertEqual(saved["sha_final"], sha)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertEqual(calls, [])

    def test_archivo_remoto_con_sha_distinto_aborta_y_conserva_linea(self):
        line = self.abrir()
        self.git_fixture("commit", "--allow-empty", "-qm", "commit para archivo", repo=line["directory"])
        sha = self.git_fixture("rev-parse", "HEAD", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls, refs={}):
            original_run = subprocess.run
            vistos = []
            def avanza_tras_verificacion(args, *a, **kw):
                if (isinstance(args, list) and args[:1] == ["git"]
                        and args[-3:] == ["rev-parse", "--verify", "refs/heads/pm/repost"]):
                    out = original_run(args, *a, **kw)
                    vistos.append(out.stdout.strip() if hasattr(out, "stdout") else "")
                    if len(vistos) == 2:
                        original_run(["git", "-C", line["directory"], "commit", "--allow-empty",
                                      "-qm", "avance tras la verificación"],
                                     capture_output=True)
                    return out
                return original_run(args, *a, **kw)
            with patch.object(dw_lineas.subprocess, "run", side_effect=avanza_tras_verificacion):
                with self.assertRaisesRegex(ValueError, "la rama avanzó durante el retiro"):
                    dw_lineas.discard_line(str(self.root), "repost", "colisión")
            self.assertEqual(len(vistos), 3)
            self.assertEqual(vistos[0], sha)
            self.assertEqual(vistos[1], sha)
            concurrente = self.git_fixture("rev-parse", "pm/repost")
            self.assertEqual(vistos[2], concurrente)
            self.assertNotEqual(concurrente, sha)
            self.assertEqual(self.git_fixture("rev-parse", "pm/repost"), concurrente)
            saved = json.loads((self.root / ".lineas/repost.json").read_text())
            self.assertIsNone(saved.get("motivo"))
            self.assertNotIn("sha_final", saved)
            self.assertEqual(calls, [])
            # El intento abortado no corrompe: el reintento completa el retiro.
            final = dw_lineas.discard_line(str(self.root), "repost", "colisión")
        self.assertEqual(final["sha_final"], concurrente)
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "colisión")
        self.assertEqual(saved["sha_final"], concurrente)
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")

    def test_falla_transporte_no_cierra_pr_ni_retira_linea_local(self):
        line = self.abrir()
        entry = self.entrega_integrada()
        data_path = dw_nucleo.receipt(str(self.root), entry["id"])
        data = json.loads(data_path.read_text())
        data["pr"] = 7
        data_path.write_text(json.dumps(data))
        local_sha = self.git_fixture("rev-parse", "pm/repost")
        calls = []
        with self.gh_descartar(calls, falla_cierre="transporte interrumpido"):
            with self.assertRaisesRegex(ValueError, "transporte interrumpido"):
                dw_lineas.discard_line(str(self.root), "repost", "transporte")
        self.assertTrue(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("rev-parse", "pm/repost"), local_sha)
        self.assertNotIn("sha_final", json.loads((self.root / ".lineas/repost.json").read_text()))
        vigente = json.loads(data_path.read_text())
        self.assertIn("linea_integrada", vigente)
        self.assertIn(("pr", "close", "7"), calls)

    def test_lease_rechaza_avance_concurrente_y_conserva_estado(self):
        line = self.abrir()
        observed_sha = self.git_fixture("rev-parse", "pm/repost")
        calls = []
        with self.gh_descartar(calls):
            original_run = subprocess.run
            injected = False
            concurrente = None

            def advance_before_lock(args, *a, **kw):
                nonlocal injected, concurrente
                if (isinstance(args, list) and args[:1] == ["git"]
                        and args[-3:] == ["rev-parse", "--verify", "refs/heads/pm/repost"]
                        and not injected):
                    injected = True
                    out = original_run(args, *a, **kw)
                    original_run(["git", "-C", line["directory"], "commit", "--allow-empty",
                                  "-qm", "avance concurrente"],
                                 capture_output=True)
                    concurrente = original_run(["git", "-C", str(self.project), "rev-parse", "pm/repost"],
                                               capture_output=True, text=True).stdout.strip()
                    return out
                return original_run(args, *a, **kw)

            with patch.object(dw_lineas.subprocess, "run", side_effect=advance_before_lock):
                with self.assertRaisesRegex(ValueError, "la línea cambió durante el descarte"):
                    dw_lineas.discard_line(str(self.root), "repost", "carrera")

        self.assertTrue(injected)
        self.assertIsNotNone(concurrente)
        self.assertNotEqual(concurrente, observed_sha)
        self.assertTrue(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("rev-parse", "pm/repost"), concurrente)
        self.assertNotIn("sha_final", json.loads((self.root / ".lineas/repost.json").read_text()))
        self.assertNotIn("sha_final", json.loads((self.root / ".lineas/repost.json").read_text()))
        self.assertNotIn(("pr", "close", "7"), calls)
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertEqual(original_run(["git", "-C", str(self.project), "merge-base", "--is-ancestor",
                                       observed_sha, concurrente]).returncode, 0)

    def test_descartar_reabrir_publicar_mismo_nombre_desde_main_sin_archivo(self):
        line = self.abrir()
        self.git_fixture("commit", "--allow-empty", "-qm", "historia propia", repo=line["directory"])
        calls = []
        with self.gh_descartar(calls, refs={}):
            result = dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "línea inválida"])
        self.assertEqual(result, 0)
        saved = json.loads((self.root / ".lineas/repost.json").read_text())
        self.assertEqual(saved["motivo"], "línea inválida")
        self.assertFalse(Path(line["directory"]).exists())
        self.assertEqual(self.git_fixture("branch", "--list", "pm/repost"), "")
        self.assertEqual(self.git_fixture("branch", "--list", "archive/*"), "")
        self.assertNotIn("sha_remoto", saved)
        propio = saved["sha_final"]
        reopened = self.abrir()
        self.assertEqual(reopened["linea"], "repost")
        reopened_sha = self.git_fixture("rev-parse", "pm/repost")
        main_sha = self.git_fixture("rev-parse", "main")
        self.assertEqual(reopened_sha, main_sha)
        self.assertNotEqual(_proceso(["git", "-C", str(self.project), "merge-base", "--is-ancestor",
                                            propio, reopened_sha]).returncode, 0)
        self.git_fixture("push", str(self.base / "remote.git"), "pm/repost:refs/heads/pm/repost")
        published = _proceso(["git", "ls-remote", str(self.base / "remote.git"),
                                    "refs/heads/pm/repost"], check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(published, [main_sha, "refs/heads/pm/repost"])

    def test_entregas_integradas_se_liberan_para_reintegrar_y_pr_se_cierra(self):
        self.abrir()
        entry = self.entrega_integrada()
        epic = Path(entry["gestion"]) / "epic-x"
        epic.mkdir(parents=True, exist_ok=True)
        (epic / "STATUS.md").write_text(
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n"
            "| T-1 test | ejecutable | — | in progress | dev | — | 2026-11-21 |\n")
        data_path = dw_nucleo.receipt(str(self.root), entry["id"])
        data = json.loads(data_path.read_text())
        data["pr"] = 7
        data_path.write_text(json.dumps(data))
        calls = []
        with self.gh_descartar(calls):
            dev_worktree.main(["linea", "descartar", str(self.root), "--linea", "repost", "--motivo", "reiniciar"])
        released = json.loads(data_path.read_text())
        self.assertEqual(released["status"], "delivered")
        self.assertNotIn("linea_integrada", released)
        self.assertIn("| T-1 test | ejecutable | — | in progress | dev | — | 2026-11-21 |",
                      (epic / "STATUS.md").read_text())  # nadie escribe la celda derivada
        self.assertIn(("pr", "close", "7"), calls)
        reopened = self.abrir()
        self.assertEqual(dw_lineas.integrate(str(self.root), entry["id"], str(self.database))["linea_integrada"],
                         self.git_fixture("rev-parse", "pm/repost"))
        self.assertEqual(reopened["linea"], "repost")

    def test_rechazo_de_commit_directo_recomienda_descartar_sin_revertir(self):
        line = self.abrir()
        (Path(line["directory"]) / "directo.txt").write_text("commit directo\n")
        self.git_fixture("add", "directo.txt", repo=line["directory"])
        self.git_fixture("commit", "-qm", "commit manual", repo=line["directory"])
        with self.assertRaises(ValueError) as caught:
            from worktree import register as registro
            registro._exigir_linea_solo_codigo(str(self.root), "repost")
        self.assertIn("linea descartar", str(caught.exception))
        self.assertNotIn("revierte el commit directo", str(caught.exception))
