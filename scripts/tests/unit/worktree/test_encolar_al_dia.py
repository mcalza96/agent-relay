"""Regresiones unitarias para sincronizar la línea al preparar un lanzamiento.

Todos los casos son deterministas con dobles: ningún proceso real. El aborto del
merge automático se verificó en `sync_line`, bajo el mismo `launch_lock` que
inicia el merge; `entrega` solo delega y propaga.
"""
from contextlib import ExitStack, contextmanager
import sys
import unittest
from pathlib import Path
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
from worktree import delivery as entrega; from worktree import lines as lineas  # noqa: E402


ROOT = "/gestion/inbox"
PROJECT = "/app"
MAIN = "m" * 40
TIP = "t" * 40
HEAD_AJENO = "a" * 40
LINE = {"branch": "pm/linea-x", "directory": "/wt/linea-x"}
LN = {"id": "linea-linea-x", "linea": "linea-x", "pm": "PM-test", "project": PROJECT,
      "branch": LINE["branch"], "base": "b" * 40, "gestion": "/gestion",
      "directory": LINE["directory"]}
CLAVES_METADATA = ("id", "linea", "pm", "project", "branch", "base", "gestion", "directory")
ENTRY = {"linea": "linea-x"}


@contextmanager
def _lock_falso(root):
    yield


class EncolarAlDiaTest(unittest.TestCase):
    @staticmethod
    def _parches(git_falso, run_falso, lock_falso=_lock_falso):
        """Dobles de `sync_line`: git, subprocess, candado y validaciones de línea."""
        pila = ExitStack()
        pila.enter_context(mock.patch.object(lineas, "line", return_value=LN))
        pila.enter_context(mock.patch.object(lineas, "metadata",
                                            return_value={k: LN[k] for k in CLAVES_METADATA}))
        pila.enter_context(mock.patch.object(lineas, "_clean", return_value=None))
        pila.enter_context(mock.patch.object(lineas, "_ancestor", return_value=False))
        pila.enter_context(mock.patch.object(lineas, "git", side_effect=git_falso))
        pila.enter_context(mock.patch.object(lineas, "subprocess",
                                            new=mock.Mock(run=mock.Mock(side_effect=run_falso))))
        pila.enter_context(mock.patch.object(inbox, "launch_lock", side_effect=lock_falso))
        return pila

    def test_linea_al_dia_no_requiere_directory_ni_crea_merge(self):
        with mock.patch.object(entrega, "line", return_value={"branch": LINE["branch"]}), \
             mock.patch.object(entrega, "git", return_value=TIP), \
             mock.patch.object(entrega, "_ancestor", return_value=True), \
             mock.patch.object(lineas, "sync_line") as sync:
            self.assertIsNone(entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN))
        sync.assert_not_called()

    def test_linea_atrasada_sin_conflicto_sincroniza_y_continua(self):
        with mock.patch.object(entrega, "line", return_value=LINE), \
             mock.patch.object(entrega, "git", return_value=TIP), \
             mock.patch.object(entrega, "_ancestor", return_value=False), \
             mock.patch.object(lineas, "sync_line", return_value={"head": "n" * 40}) as sync:
            self.assertIsNone(entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN))
        sync.assert_called_once_with(ROOT, "linea-x", abort_on_conflict=True)

    def test_conflicto_aborta_deja_sha_intacto_y_nombra_archivos(self):
        """El merge conflictivo propio se aborta DENTRO del launch_lock que lo inició."""
        eventos = []
        estado = {"head": TIP}

        def git_falso(repo, *args):
            eventos.append(("git", args))
            if args == ("symbolic-ref", "HEAD"):
                return f"refs/heads/{LINE['branch']}"
            if args == ("rev-parse", "HEAD"):
                return estado["head"]
            if args == ("rev-parse", "refs/remotes/origin/main"):
                return MAIN
            if args == ("merge", "--abort"):
                estado["head"] = TIP  # aborto: vuelve al SHA original
                return ""
            if args[:1] == ("diff",):
                return "src/a.py\nsrc/b.py\n"
            return ""

        def run_falso(cmd, **kw):
            eventos.append(("run", tuple(cmd)))
            if "MERGE_HEAD" in cmd:
                return mock.Mock(returncode=1)  # no hay merge ajeno
            if cmd[3:5] == ["merge", "--no-ff"]:
                estado["head"] = "c" * 40  # merge conflictivo: línea ensuciada
                return mock.Mock(returncode=1)
            return mock.Mock(returncode=0)

        @contextmanager
        def lock_falso(root):
            eventos.append(("lock", "enter"))
            try:
                yield
            finally:
                eventos.append(("lock", "exit"))

        with self._parches(git_falso, run_falso, lock_falso):
            with self.assertRaisesRegex(ValueError, r"línea intacta.*src/a\.py, src/b\.py"):
                lineas.sync_line(ROOT, "linea-x", abort_on_conflict=True)

        dentro = eventos[eventos.index(("lock", "enter")):eventos.index(("lock", "exit"))]
        self.assertIn(("git", ("merge", "--abort")), dentro)
        self.assertIn(("git", ("diff", "--name-only", "--diff-filter=U")), dentro)
        self.assertIn(("git", ("rev-parse", "HEAD")), dentro)
        self.assertEqual(estado["head"], TIP)

    def test_merge_preexistente_se_propaga_sin_abortar(self):
        """R4: MERGE_HEAD presente desde la primera lectura; `_on_line` lo rechaza sin abortar."""
        eventos = []

        def git_falso(repo, *args):
            eventos.append(("git", args))
            if args == ("symbolic-ref", "HEAD"):
                return f"refs/heads/{LINE['branch']}"
            if args == ("rev-parse", "HEAD"):
                return TIP
            return ""

        def run_falso(cmd, **kw):
            eventos.append(("run", tuple(cmd)))
            if "MERGE_HEAD" in cmd:
                return mock.Mock(returncode=0)
            return mock.Mock(returncode=0)

        with self._parches(git_falso, run_falso):
            with self.assertRaisesRegex(ValueError, "merge en curso en"):
                lineas.sync_line(ROOT, "linea-x", abort_on_conflict=True)
        self.assertNotIn(("git", ("merge", "--abort")), eventos)
        self.assertNotIn(("run", ("git", "-C", LINE["directory"], "merge", "--abort")), eventos)

    def test_merge_ajeno_entre_lectura_y_candado_no_se_aborta(self):
        """Carrera: otro sync inicia su merge al tomar launch_lock; este pedido no lo aborta."""
        eventos = []
        estado = {"head": TIP, "merge_ajeno": False}

        @contextmanager
        def lock_con_merge_ajeno(root):
            # Otro sync toma launch_lock primero e inicia su merge en la línea.
            estado["merge_ajeno"] = True
            estado["head"] = HEAD_AJENO
            eventos.append(("otro-sync", "merge", "--no-ff"))
            yield

        def git_falso(repo, *args):
            eventos.append(("git", repo, args))
            if args == ("rev-parse", "MERGE_HEAD"):  # prelectura del R4, hoy retirada
                if estado["merge_ajeno"]:
                    return "merge-ajeno"
                raise ValueError("sin MERGE_HEAD")
            if args == ("rev-parse", f"refs/heads/{LINE['branch']}^{{commit}}"):
                return estado["head"]
            if args == ("rev-parse", "HEAD"):
                return estado["head"]
            if args == ("rev-parse", "refs/remotes/origin/main"):
                return MAIN
            if args == ("symbolic-ref", "HEAD"):
                return f"refs/heads/{LINE['branch']}"
            return ""

        def run_falso(cmd, **kw):
            eventos.append(("run", tuple(cmd)))
            if "MERGE_HEAD" in cmd:
                return mock.Mock(returncode=0 if estado["merge_ajeno"] else 1)
            return mock.Mock(returncode=0)

        with self._parches(git_falso, run_falso, lock_con_merge_ajeno), \
             mock.patch.object(entrega, "line", return_value=LINE), \
             mock.patch.object(entrega, "git", side_effect=git_falso), \
             mock.patch.object(entrega, "_ancestor", return_value=False):
            with self.assertRaisesRegex(ValueError, "merge en curso en"):
                entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN)

        self.assertNotIn(("git", LINE["directory"], ("merge", "--abort")), eventos)
        self.assertNotIn(("run", ("git", "-C", LINE["directory"], "merge", "--abort")), eventos)
        self.assertEqual(estado["head"], HEAD_AJENO)  # el merge ajeno sigue en curso

    def test_linea_sincronizar_manual_no_aborta_conflicto(self):
        """El flujo manual (`linea sincronizar`) conserva su comportamiento actual."""
        eventos = []

        def git_falso(repo, *args):
            eventos.append(("git", args))
            if args == ("symbolic-ref", "HEAD"):
                return f"refs/heads/{LINE['branch']}"
            if args == ("rev-parse", "HEAD"):
                return TIP
            return ""

        def run_falso(cmd, **kw):
            eventos.append(("run", tuple(cmd)))
            if "MERGE_HEAD" in cmd:
                return mock.Mock(returncode=1)  # no hay merge ajeno
            if cmd[3:5] == ["merge", "--no-ff"]:
                return mock.Mock(returncode=1)
            return mock.Mock(returncode=0)

        with self._parches(git_falso, run_falso):
            with self.assertRaisesRegex(ValueError, "repite linea sincronizar"):
                lineas.sync_line(ROOT, "linea-x")
        self.assertNotIn(("git", ("merge", "--abort")), eventos)
        self.assertNotIn(("run", ("git", "-C", LINE["directory"], "merge", "--abort")), eventos)


if __name__ == "__main__":
    unittest.main()
