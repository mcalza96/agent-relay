"""Candados CIERRE-SIN-CHECKOUT: el cierre post-merge sigue con el checkout de main sucio.

Git real en repositorios temporales: un bare como origin, el checkout principal de
main con un archivo CON seguimiento modificado, un worktree/línea entregados y su
merge en origin/main. El main local se queda atrás a propósito: ese es el estado
que hoy aborta el cierre entero.

- Rojo sin el fix: `close`, `_cerrar_merge_pedido` y `close_line` lanzan
  `ValueError: main está en uso por un checkout con cambios` y no retiran nada.
- Con el fix: cierran, guardan el aviso «sin sincronizar» y viaja en el mensaje
  al PM (o al PO si el recibo no tiene pm). El archivo del checkout queda byte a
  byte igual, `git status --porcelain` idéntico y `refs/heads/main` no se mueve.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest import mock

from worktree import close as dw_cierre; from worktree import lines as dw_lineas; from worktree import state as nucleo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.roles as roles  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import init_desde_plantilla, lento, _origin_de  # noqa: E402


def _lanzado(root, entry):
    """RUST-66: the native close reads the launch record and the reaped sessions."""
    lanzar = root / ".lanzar"
    with open(lanzar / "log", "a", encoding="utf-8") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")
    with open(lanzar / ".aviso-dev", "a", encoding="utf-8") as f:
        f.write(entry["session"] + "\n")


@integracion
class CierreSinCheckoutTest(unittest.TestCase):
    AVISO = "sin sincronizar: tiene cambios rastreados; sincronízalo allí sin descartarlos"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="cierre-sin-checkout-")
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
        # El dueño edita un archivo rastreado en el checkout de main.
        (self.proj / ".gitignore").write_text("node_modules/\n# edición del dueño\n")
        self.contenido_antes = (self.proj / ".gitignore").read_bytes()
        self.status_antes = self.status()
        self.main_antes = self.ref("refs/heads/main")
        self.assertIn(".gitignore", self.status_antes)

    def git(self, repo, *args, check=True):
        return subprocess.run(["git", "-C", str(repo), *args], check=check,
                              capture_output=True, text=True).stdout.strip()

    def ref(self, name, repo=None):
        return self.git(repo or self.proj, "rev-parse", name)

    def rama(self, name):
        return self.git(self.proj, "rev-parse", "--verify", name, check=False)

    def status(self):
        """Sin strip: los espacios initiales de ` M base.txt` son parte del dato."""
        return subprocess.run(["git", "-C", str(self.proj), "status", "--porcelain",
                               "--untracked-files=no"], check=True,
                              capture_output=True, text=True).stdout

    def _marcar(self, directory, dato):
        gd = Path((Path(directory) / ".git").read_text().strip().removeprefix("gitdir: "))
        if not gd.is_absolute():
            gd = (Path(directory) / gd).resolve()
        (gd / nucleo.MARKER).write_text(json.dumps(dato, ensure_ascii=False) + "\n")

    def _mergear_en_remoto(self, rama, mensaje):
        """Merge --no-ff de `rama` en main dentro de un clon, y push a origin."""
        clon = self.base / f"merge-{rama.replace('/', '-')}"
        self.git(self.base, "clone", "-q", str(self.origin), str(clon))
        self.git(clon, "config", "user.name", "Fixture")
        self.git(clon, "config", "user.email", "fixture@example.invalid")
        self.git(clon, "fetch", "-q", "origin", rama)
        self.git(clon, "merge", "--no-ff", "-q", "-m", mensaje, f"origin/{rama}")
        merge = self.ref("HEAD", clon)
        self.git(clon, "push", "-q", "origin", "main")
        self.git(self.proj, "fetch", "-q", "origin", "main")
        return merge

    def _entrega(self, pid="T-1--PM-x--001", pm="PM-x"):
        directory = self.proj.parent / ".scrum-worktrees" / self.proj.name / pid  # administrado
        branch = f"dev/{pid}"
        self.git(self.proj, "worktree", "add", "-qb", branch, str(directory), self.base_sha)
        self.git(self.proj, "worktree", "lock", "--reason", "entrega pendiente", str(directory))
        (directory / "entrega.txt").write_text("contenido de la entrega\n")
        self.git(directory, "add", ".")
        self.git(directory, "commit", "-qm", "entrega")
        tip = self.ref("HEAD", directory)
        self.git(directory, "push", "-q", "origin", branch)
        merge = self._mergear_en_remoto(branch, "Merge entrega")
        entry = {"id": pid, "project": str(self.proj), "ticket": pid.split("--")[0],
                 "pm": pm, "session": "ses-1", "branch": branch, "base": self.base_sha,
                 "gestion": str(self.gestion), "directory": str(directory)}
        self._marcar(directory, {k: entry[k] for k in
                                 ("id", "project", "branch", "base", "gestion", "directory")})
        data = {k: entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=tip, status="delivered", pm=pm, pr=7, pr_head=tip)
        path = self.root / ".lanzar" / f"{pid}.delivery"
        path.write_text(json.dumps(data, ensure_ascii=False))
        return entry, data, path, directory, merge

    def _parches(self, entry=None, receipt=None):
        """Solo dobles de lo que no es el checkout: sesión, despliegue y buzón."""
        pila = ExitStack()
        self.addCleanup(pila.close)
        if receipt is not None:
            _lanzado(self.root, entry)
            pila.enter_context(mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)}))
        pila.enter_context(mock.patch.object(dw_cierre, "_preview_extra", return_value=None))
        pila.enter_context(mock.patch.object(dw_cierre, "_borrar_rama_remota", return_value=None))
        pila.enter_context(mock.patch.object(dw_lineas, "_borrar_rama_remota", return_value=None))
        self.enviados = []

        def enviar(root, to, sender, text, when=None):
            self.enviados.append((to, sender, text))

        pila.enter_context(mock.patch.object(inbox, "send", side_effect=enviar))
        pila.enter_context(mock.patch.object(roles, "po", return_value="PO-falso"))

    def _sin_tocar_checkout(self):
        self.assertEqual((self.proj / ".gitignore").read_bytes(), self.contenido_antes)
        self.assertEqual(self.status(), self.status_antes)
        self.assertEqual(self.ref("refs/heads/main"), self.main_antes)

    # Candado 1: close(synchronize=True) con el checkout sucio.
    @lento('git real: checkout sucio, worktree entregado y merge en un bare local')
    def test_cierre_pedido_sigue_y_no_toca_el_checkout(self):
        entry, _data, path, directory, merge = self._entrega()
        self._parches(entry, path)

        result = dw_cierre.close(str(self.root), entry["id"], merge, "db-falsa", synchronize=True)

        self.assertEqual(result["status"], "closed")
        self.assertEqual(json.loads(path.read_text())["status"], "closed")
        self.assertIn(self.AVISO, result["sin-sincronizar"])
        self.assertIn(str(self.proj), result["sin-sincronizar"])
        self.assertFalse(directory.exists())
        self.assertEqual(self.rama(f"refs/heads/{entry['branch']}"), "")
        self._sin_tocar_checkout()

    # Candado 1 (mensaje): el aviso viaja en el mensaje que ya existe para el PM.
    @lento('git real: entrega y merge en bare local para verificar el mensaje al PM')
    def test_aviso_pedido_llega_al_pm_en_el_mensaje_de_cierre(self):
        entry, data, path, _directory, merge = self._entrega("T-2--PM-x--002")
        self._parches(entry, path)

        result = dw_cierre.cerrar_merge_pedido(
            str(self.root), entry["id"], entry, data, 7, merge, "db-falsa")

        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(self.enviados), 1)
        to, _sender, texto = self.enviados[0]
        self.assertEqual(to, "PM-x")
        self.assertIn(self.AVISO, texto)
        self._sin_tocar_checkout()

    # Alcance 4: sin pm en el recibo, el aviso va al PO.
    @lento('git real: entrega y merge en bare local para verificar el aviso al PO')
    def test_aviso_pedido_sin_pm_llega_al_po(self):
        entry, data, path, _directory, merge = self._entrega("T-3--sinpm--003", pm="")
        self._parches(entry, path)

        result = dw_cierre.cerrar_merge_pedido(
            str(self.root), entry["id"], entry, data, 7, merge, "db-falsa")

        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(self.enviados), 1)
        to, _sender, texto = self.enviados[0]
        self.assertEqual(to, "PO-falso")
        self.assertIn(self.AVISO, texto)

    def _linea(self, name):
        directory = self.base / f"wt-{name}"
        branch = f"pm/{name}"
        reg = {"linea": name, "project": str(self.proj), "branch": branch,
               "directory": str(directory), "base": self.base_sha, "gestion": str(self.gestion)}
        (self.root / ".lineas" / f"{name}.json").write_text(json.dumps(reg, ensure_ascii=False))
        self.git(self.proj, "worktree", "add", "-qb", branch, str(directory), self.base_sha)
        self.git(self.proj, "worktree", "lock", "--reason", "línea abierta", str(directory))
        self.git(directory, "commit", "-q", "--allow-empty", "-m", "Integra T-1")
        self.git(directory, "push", "-q", "origin", branch)
        merge = self._mergear_en_remoto(branch, "Merge línea")
        self._marcar(directory, {"branch": branch, "directory": str(directory)})
        return directory, branch, merge

    # Candado 2: close_line(synchronize=True) y aviso en el mensaje de la línea.
    @lento('git real: checkout sucio, worktree de línea y merge en un bare local')
    def test_cierre_linea_sigue_aviso_y_no_toca_el_checkout(self):
        name = "LINEA"
        directory, branch, merge = self._linea(name)
        self._parches()

        result = dw_lineas.close_line(str(self.root), name, merge, "db-falsa", synchronize=True)

        self.assertEqual(result["closed"], merge)
        self.assertIn(self.AVISO, result["sin-sincronizar"])
        dw_cierre._cerrar_merge_linea(
            str(self.root), name, [({"pm": "PM-x"}, {"status": "delivered"})],
            result, ["T-4--PM-x--004"], 7, merge)
        self.assertEqual(len(self.enviados), 1)
        to, _sender, texto = self.enviados[0]
        self.assertEqual(to, "PM-x")
        self.assertIn(self.AVISO, texto)
        self.assertFalse(directory.exists())
        self.assertEqual(self.rama(f"refs/heads/{branch}"), "")
        self._sin_tocar_checkout()


if __name__ == "__main__":
    unittest.main()
