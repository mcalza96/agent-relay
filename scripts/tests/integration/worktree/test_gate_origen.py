"""Candados GATE-ORIGEN: solo el gate que corre desde el repo del proyecto
registrado escribe en el registro oficial (`gates.jsonl`).

- un gate desde un clon ajeno no agrega filas (el gate igual corre como
  diagnóstico y el mensaje nombra el motivo: `--git-common-dir` ajeno);
- un gate desde el repo o un worktree del proyecto sí las agrega;
- sin evidencia positiva de origen ajeno (sin buzón, `project` no-git, o
  buzón sin proyectos conocidos) se escribe como siempre: el protocolo de
  tests con gestiones temporales exige esa compatibilidad.

La comparación vive en `dw.origen._origen_registrado` y el único escritor,
`dw.origen._registrar_gate` (re-exportado en `dw.gate` para cierre y
registro), la exige. El `git` que usa es el de los flujos (`dw.gate.git`,
donde parchan todos los dobles). Los unitarios usan dobles (protocolo de
tests); la clase git usa git real porque el candado vive del comportamiento
de git (el clon trae otro common-dir, el worktree comparte el del repo).
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


from gate import runner as dw_gate; from worktree import origin as dw_origen  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
import worktree_fixture  # noqa: E402
import core.config as gestion  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _fila() -> dict:
    return {"inicio": "2026-11-24T00:00:00-03:00", "proyecto": "app",
            "ticket": "T-1", "pr": 1, "sha": "abc123", "resultado": "ok",
            "fallos": [], "modo": "completa"}


def _rutas(gestion_dir: str) -> str:
    return os.path.join(gestion_dir, ".sesiones", "gates.jsonl")


def _filas(gestion_dir: str) -> list:
    ruta = _rutas(gestion_dir)
    if not os.path.isfile(ruta):
        return []
    with open(ruta, encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


class GateOrigenTest(unittest.TestCase):
    """Comparación de origen con dobles: ningún proceso real."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion_dir = os.path.join(self.tmp.name, "gestion")
        self.project = os.path.join(self.tmp.name, "app")
        self.comun = os.path.join(self.tmp.name, "app", ".git")

    def _dobles(self, project: str, comun_propio: str, conocidos: list):
        """git y registros falsos: `conocidos` son (ruta, common-dir)."""
        tabla = {c: d for c, d in conocidos}
        tabla[project] = comun_propio

        def git_falso(repo, *args):
            if args[:2] == ("rev-parse", "--path-format=absolute") and repo in tabla:
                return tabla[repo]
            raise ValueError(f"git {' '.join(args)}: repo desconocido")

        return (patch.object(dw_gate, "git", side_effect=git_falso),
                patch.object(dw_origen, "_proyectos_del_buzon",
                             return_value=[c for c, _ in conocidos]),
                patch.object(gestion, "raiz_gestion", return_value=self.gestion_dir))

    def _registra(self, project: str, comun_propio: str, conocidos: list,
                  con_buzon: bool = True):
        if con_buzon:
            os.makedirs(os.path.join(self.gestion_dir, "inbox"), exist_ok=True)
        fala, err = _fila(), io.StringIO()
        parches = self._dobles(project, comun_propio, conocidos)
        for p in parches:
            p.start()
            self.addCleanup(p.stop)
        with contextlib.redirect_stderr(err):
            dw_gate._registrar_gate(project, fala)
        return _filas(self.gestion_dir), err.getvalue()

    def test_repo_registrado_escribe(self):
        filas, _ = self._registra(self.project, self.comun, [(self.project, self.comun)])
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["sha"], "abc123")

    def test_worktree_del_proyecto_escribe(self):
        wt = os.path.join(self.tmp.name, "wt-1")
        filas, _ = self._registra(wt, self.comun, [(self.project, self.comun)])
        self.assertEqual(len(filas), 1)

    def test_clon_ajeno_no_escribe_y_avisa_motivo(self):
        clon = os.path.join(self.tmp.name, "clon")
        filas, err = self._registra(clon, os.path.join(self.tmp.name, "clon", ".git"),
                                    [(self.project, self.comun)])
        self.assertEqual(filas, [])
        self.assertFalse(os.path.isfile(_rutas(self.gestion_dir)))
        self.assertIn("no se registra", err)
        self.assertIn("clon ajeno", err)
        self.assertIn("--git-common-dir", err)

    def test_gestion_con_buzon_vacio_escribe_compat(self):
        # Buzón sin proyectos conocidos: no hay con qué contrastar,
        # best-effort conserva el comportamiento de hoy (los candados con
        # gestiones temporales exigen la escritura).
        filas, _ = self._registra(self.project, self.comun, [])
        self.assertEqual(len(filas), 1)

    def test_gestion_sin_buzon_escribe_compat(self):
        # Sin `<gestion>/inbox` no hay registro contra el que comparar:
        # best-effort conserva el comportamiento de hoy.
        filas, err = self._registra(self.project, self.comun, [], con_buzon=False)
        self.assertEqual(len(filas), 1)
        self.assertEqual(err, "")

    def test_project_sin_git_escribe_compat(self):
        # `project` que ni siquiera es un repo git (temporales de la suite):
        # sin --git-common-dir no hay con qué contrastar, se escribe.
        with patch.object(dw_gate, "git", side_effect=ValueError("no es repo")), \
             patch.object(dw_origen, "_proyectos_del_buzon", return_value=[self.project]), \
             patch.object(gestion, "raiz_gestion", return_value=self.gestion_dir), \
             contextlib.redirect_stderr(io.StringIO()):
            dw_gate._registrar_gate(self.project, _fila())
        self.assertEqual(len(_filas(self.gestion_dir)), 1)

    def test_git_bloqueado_escribe_compat(self):
        # La sonda es total: si el `git` real está bloqueado (el protocolo-tests
        # no deja lanzar procesos en unitarios: AssertionError, no ValueError),
        # no hay con qué contrastar y se escribe best-effort. Candado de la
        # regresión que tumbó fusión/merge_rapido en suite completa.
        os.makedirs(os.path.join(self.gestion_dir, "inbox"), exist_ok=True)
        with patch.object(dw_gate, "git", side_effect=AssertionError(
                "[protocolo-tests] es unitario y lanzó un proceso real")), \
             patch.object(dw_origen, "_proyectos_del_buzon", return_value=[self.project]), \
             patch.object(gestion, "raiz_gestion", return_value=self.gestion_dir), \
             contextlib.redirect_stderr(io.StringIO()):
            dw_gate._registrar_gate(self.project, _fila())
        self.assertEqual(len(_filas(self.gestion_dir)), 1)


@salta_en_rapido
@worktree_fixture.lento('git real: clon ajeno y worktree con common-dir distinto')
class GateOrigenGitTest(unittest.TestCase):
    """Origen con git real: clon ajeno bloquea, repo y worktree escriben."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = str(base / "repo")
        self.gestion_dir = str(base / "gestion")
        os.makedirs(self.project)
        worktree_fixture.repo_base.clonar(self.project)
        config_local(base / "repo").write_text(f'gestion = "{self.gestion_dir}"\n')
        self._ejecutar(self.project, "add", ".agent-relay/local.toml")
        self._ejecutar(self.project, "commit", "-qm", "base")
        raiz = base / "gestion" / "inbox" / ".lanzar"
        raiz.mkdir(parents=True)
        (raiz / "log").write_text(json.dumps({"id": "T-1", "project": self.project}) + "\n")

    def _ejecutar(self, repo: str, *args: str) -> str:
        """Git del fixture, nunca `subprocess` ni un helper llamado `git` (T1)."""
        return worktree_fixture.repo_base.ejecutar(repo, *args)

    def _registra(self, project: str):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            dw_gate._registrar_gate(project, _fila())
        return _filas(self.gestion_dir), err.getvalue()

    def test_repo_y_worktree_escriben(self):
        filas, _ = self._registra(self.project)
        self.assertEqual(len(filas), 1)
        wt = os.path.join(self.tmp.name, "wt")
        self._ejecutar(self.project, "worktree", "add", "-q", "--detach", wt)
        self.addCleanup(subprocess.run, ["git", "-C", self.project, "worktree",
                                         "remove", "--force", wt],
                        capture_output=True)
        filas, _ = self._registra(wt)
        self.assertEqual(len(filas), 2)

    def test_clon_ajeno_no_agrega_y_avisa_motivo(self):
        filas, _ = self._registra(self.project)
        self.assertEqual(len(filas), 1)
        clon = os.path.join(self.tmp.name, "clon")
        self._ejecutar(self.project, "clone", "-q", self.project, clon)
        filas, err = self._registra(clon)
        self.assertEqual(len(filas), 1)
        self.assertIn("no se registra", err)
        self.assertIn("clon ajeno", err)
        self.assertIn("--git-common-dir", err)


if __name__ == "__main__":
    unittest.main()
