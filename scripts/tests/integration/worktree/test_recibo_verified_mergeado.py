"""RECIBO-VERIFIED-MERGEADO: un recibo `verified` con el PR mergeado termina su cierre.

Git real en repositorios temporales: bare como origin, worktree canónico entregado,
merge --no-ff en main y recibo dejado en `verified` simulando un `git worktree remove`
que falló después de escribir `verified` (sin `.git`, archivo ignorado, rama viva).

Rojo sobre la base: `close` relanza las validaciones de entrega y cae en «metadata no
coincide»; la línea sigue congelada por el PR y `descartar` no orienta.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from contextlib import ExitStack, nullcontext
from pathlib import Path
from unittest import mock

from worktree import close as dw_cierre; from worktree import lines as dw_lineas; from worktree import state as dw_nucleo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import init_desde_plantilla, lento, _origin_de  # noqa: E402

LINEA = "cotizaciones-app"
PID = "COT-SUB-F0--PM-cotizaciones-app--20261113094607-26115"
PID2 = "COT-SUB-F1--PM-cotizaciones-app--20261113094608-26116"


@integracion
class ReciboVerifiedMergeadoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="recibo-verified-")
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.proj = self.base / "app"
        self.origin = _origin_de(self.proj)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir(parents=True)
        self.base_sha = init_desde_plantilla(self.proj)
        self.git(self.proj, "config", "user.name", "Fixture")
        self.git(self.proj, "config", "user.email", "fixture@example.invalid")
        self.git(self.proj, "fetch", "-q", "origin")

    def git(self, repo, *args, check=True):
        return subprocess.run(["git", "-C", str(repo), *args], check=check,
                              capture_output=True, text=True).stdout.strip()

    def _marcar(self, directory, dato):
        gd = Path((Path(directory) / ".git").read_text().strip().removeprefix("gitdir: "))
        if not gd.is_absolute():
            gd = (Path(directory) / gd).resolve()
        (gd / dw_nucleo.MARKER).write_text(json.dumps(dato, ensure_ascii=False) + "\n")

    def _mergear_en_remoto(self, rama):
        clon = self.base / f"merge-{rama.replace('/', '-')}"
        self.git(self.base, "clone", "-q", str(self.origin), str(clon))
        self.git(clon, "config", "user.name", "Fixture")
        self.git(clon, "config", "user.email", "fixture@example.invalid")
        self.git(clon, "fetch", "-q", "origin", rama)
        self.git(clon, "merge", "--no-ff", "-q", "-m", "Merge entrega", f"origin/{rama}")
        merge = self.git(clon, "rev-parse", "HEAD")
        self.git(clon, "push", "-q", "origin", "main")
        self.git(self.proj, "fetch", "-q", "origin", "main")
        return merge

    def _entrega_verified(self, pid=PID, fuera_de_main=False):
        directory = Path(dw_nucleo._location(str(self.proj), pid)[0])
        directory.parent.mkdir(parents=True, exist_ok=True)
        branch = f"dev/{pid}"
        self.git(self.proj, "worktree", "add", "-qb", branch, str(directory), self.base_sha)
        self.git(self.proj, "worktree", "lock", "--reason", "entrega pendiente", str(directory))
        (directory / "entrega.txt").write_text("contenido de la entrega\n")
        self.git(directory, "add", ".")
        self.git(directory, "commit", "-qm", "entrega")
        tip = self.git(directory, "rev-parse", "HEAD")
        self.git(directory, "push", "-q", "origin", branch)
        merge = self._mergear_en_remoto(branch)
        if fuera_de_main:
            (directory / "extra.txt").write_text("commit fuera de main\n")
            self.git(directory, "add", ".")
            self.git(directory, "commit", "-qm", "extra")
            branch_tip = self.git(directory, "rev-parse", "HEAD")
            self.git(directory, "push", "-q", "origin", branch)
        else:
            branch_tip = tip
        entry = {"id": pid, "project": str(self.proj), "ticket": pid.split("--")[0],
                 "pm": "PM-cotizaciones-app", "session": "ses-1", "branch": branch,
                 "base": self.base_sha, "gestion": str(self.gestion),
                 "directory": str(directory), "linea": LINEA}
        self._marcar(directory, {k: entry[k] for k in
                                 ("id", "project", "branch", "base", "gestion", "directory")})
        data = {k: entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(linea=LINEA, commit=tip, pr=84, pr_head=tip,
                    status="verified", verified=merge)
        (self.root / ".lanzar" / f"{pid}.delivery").write_text(json.dumps(data, ensure_ascii=False))
        # Retiro a medias: sin .git, queda un ignorado y la rama sigue viva.
        (directory / "node_modules").mkdir()
        (directory / "node_modules" / "basura.txt").write_text("proceso vivo\n")
        (directory / ".git").unlink()
        return entry, data, merge, directory, branch_tip

    def _linea(self):
        directorio = self.base / f"linea-{LINEA}"
        branch = f"pm/{LINEA}"
        self.git(self.proj, "worktree", "add", "-qb", branch, str(directorio), self.base_sha)
        self.git(directorio, "commit", "-q", "--allow-empty", "-m", "Integra entrega")
        reg = {"linea": LINEA, "project": str(self.proj), "branch": branch,
               "directory": str(directorio), "base": self.base_sha,
               "gestion": str(self.gestion), "status": "open"}
        (self.root / ".lineas" / f"{LINEA}.json").write_text(json.dumps(reg, ensure_ascii=False))
        return reg

    def _recibo_delivered(self, pid):
        entry = {"id": pid, "project": str(self.proj), "ticket": pid.split("--")[0],
                 "pm": "PM-cotizaciones-app", "session": f"ses-{pid}",
                 "branch": f"dev/{pid}", "base": self.base_sha,
                 "gestion": str(self.gestion), "directory": str(self.base / f"wt-{pid}"),
                 "linea": LINEA}
        data = {k: entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(linea=LINEA, commit="c" * 40, status="delivered")
        (self.root / ".lanzar" / f"{pid}.delivery").write_text(json.dumps(data, ensure_ascii=False))
        return entry, data

    def _sin_worktree(self, entry, directory):
        self.assertEqual(self.git(self.proj, "rev-parse", "--verify",
                                  f"refs/heads/{entry['branch']}", check=False), "")
        self.assertNotIn(str(directory), self.git(self.proj, "worktree", "list", "--porcelain"))

    def _rama_apunta(self, entry, tip):
        self.assertEqual(self.git(self.proj, "rev-parse", "--verify",
                                  f"refs/heads/{entry['branch']}", check=False), tip)

    def _parches(self, entry):
        pila = ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(mock.patch.object(dw_cierre, "_entry", return_value=entry))
        pila.enter_context(mock.patch.object(dw_cierre, "_idle", return_value=None))
        pila.enter_context(mock.patch.object(dw_cierre, "_borrar_rama_remota", return_value=None))
        pila.enter_context(mock.patch.object(dw_lineas, "_borrar_rama_remota", return_value=None))
        pila.enter_context(mock.patch("worktree.close._estado_despliegue", return_value={"estado": "sin_estado"}))
        pila.enter_context(mock.patch("worktree.close._aviso_despliegue", return_value=""))

    @lento("git real: bare, worktree, merge en main y retiro a medias del worktree")
    def test_1_cierra_desde_verified_con_la_carpeta_sin_git(self):
        entry, _data, merge, directory, _tip = self._entrega_verified()
        self._linea()
        self._parches(entry)

        result = dw_cierre.close(str(self.root), PID, merge, "db-falsa")

        self.assertEqual(result["status"], "closed")
        self.assertEqual(json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())["status"], "closed")
        self.assertFalse(directory.exists())
        self._sin_worktree(entry, directory)

    @lento("git real: cierre desde verified y `integrar` de otro pedido de la línea")
    def test_2_la_linea_se_descongela(self):
        entry, _data, merge, _directory, _tip = self._entrega_verified()
        self._linea()
        self._parches(entry)
        dw_cierre.close(str(self.root), PID, merge, "db-falsa")
        self.assertIsNone(dw_lineas._pr_de_linea(str(self.root), LINEA))

        entry2, data2 = self._recibo_delivered(PID2)
        with mock.patch.object(inbox, "launch_lock", return_value=nullcontext()), \
                mock.patch.object(dw_lineas, "_entry", return_value=entry2), \
                mock.patch.object(dw_lineas, "_idle", return_value=None), \
                mock.patch.object(dw_lineas, "git", return_value="f" * 40), \
                mock.patch.object(dw_nucleo, "git", return_value="f" * 40), \
                mock.patch.object(dw_lineas, "_integrar_en_linea", return_value={"head": "f" * 40}), \
                mock.patch.object(dw_lineas, "_pr_abierta_de_linea", return_value=None):
            integrada = dw_lineas.integrate(str(self.root), PID2, "db-falsa")
        self.assertEqual(integrada["linea_integrada"], "f" * 40)
        self.assertNotIn("congelada por el PR", json.dumps(data2))

    @lento("git real: rama con un commit fuera de origin/main; cierre fail-closed")
    def test_3_fail_closed_si_la_rama_no_esta_en_main(self):
        entry, _data, merge, directory, branch_tip = self._entrega_verified(fuera_de_main=True)
        self._linea()
        self._parches(entry)

        with self.assertRaises(ValueError) as ctx:
            dw_cierre.close(str(self.root), PID, merge, "db-falsa")

        self.assertIn(branch_tip[:12], str(ctx.exception))
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["status"], "verified")
        self._rama_apunta(entry, branch_tip)

    @lento("git real: `descartar` sobre el recibo verified orienta al cierre")
    def test_4_descartar_orienta(self):
        entry, _data, _merge, _directory, _tip = self._entrega_verified()
        self._linea()
        self._parches(entry)

        with self.assertRaises(ValueError) as ctx:
            dw_cierre.descartar(str(self.root), PID, "ya mergeado", "db-falsa")

        self.assertIn(f"cerrar --pedido {PID} --integrado", str(ctx.exception))


if __name__ == "__main__":
    unittest.main()
