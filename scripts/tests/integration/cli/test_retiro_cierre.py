"""DREAM-R1: cerrar retira el worktree y la rama de una entrega manual integrada.

Una entrega manual (sesiones D-12) tiene worktree administrado con metadata pero
sin lanzamiento ni recibo. Tras integrarse y mergearse, `cerrar`/`close` debe
dejar el mismo estado final que el flujo con lanzador: directorio ausente y rama
ausente. Nombres inventados, repo y worktree falsos en un temporal.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import ExitStack
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch
from worktree_fixture import lento

from worktree import close as dw_cierre; from worktree import state as dw_nucleo
import repo_base  # noqa: E402
import cli.dev_worktree as dw
from dist import install  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


PEDIDO = "MAN-7--PM-falso--000001"
OTRO = "OTRO-1--PM-falso--000002"


@salta_en_rapido
@lento('git real: worktrees, refs y cierre con gate sobre repos temporales')
class RetiroCierreManualTest(unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="retiro-cierre-plantilla-")
        project = Path(cls.tmp_plantilla.name) / "app"
        project.mkdir()
        repo_base.ejecutar(project, "init", "-q", "-b", "main")
        repo_base.escribir_config(
            project,
            "[user]\n\temail = fixture@example.test\n\tname = Fixture\n"
            "[core]\n\thooksPath = /dev/null\n")
        config_local(project).write_text('gestion = "/tmp/GESTION-plantilla"\n')
        (project / ".gitignore").write_text("node_modules/\n")
        install.install(project)
        repo_base.ejecutar(project, "add", ".")
        repo_base.ejecutar(project, "commit", "-qm", "Base del fixture")
        cls.tpl_project = project

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name).resolve()
        self.project = self.base / "app"
        repo_base.clonar(self.project, origen=self.tpl_project)
        self.root = self.base / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        # Rutas del test en archivos versionados: se reescriben y commitean.
        config_local(self.project).write_text(f'gestion = "{self.root.parent}"\n')
        gate = self.project / "scripts" / "verificar-commit.sh"
        gate.write_text(f'''#!/bin/sh
printf "%s\\n" "$1" >> "{self.base}/gate.log"
test ! -e "{self.base}/gate-red"
''')
        self.git("add", ".agent-relay/local.toml", "scripts/verificar-commit.sh")
        self.git("commit", "-qm", "rutas del test")
        # El buzón conoce el proyecto por otro pedido; el manual no deja rastro en el log.
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps({"id": OTRO, "project": str(self.project)}) + "\n")

    def tearDown(self):
        self.temp.cleanup()

    def git(self, *args, repo=None):
        result = subprocess.run(["git", "-C", str(repo or self.project), *args],
                                capture_output=True, text=True, check=True)
        return result.stdout.strip()

    def manual(self, request=PEDIDO):
        """Worktree administrado sin lanzamiento ni recibo, como las sesiones D-12."""
        directory, branch = dw_nucleo._location(str(self.project), request)
        base = self.git("rev-parse", "refs/heads/main")
        Path(directory).parent.mkdir(parents=True, exist_ok=True)
        self.git("worktree", "add", "-b", branch, directory, base)
        self.git("worktree", "lock", "--reason", "pedido manual pendiente de cierre", directory)
        gd = dw_nucleo._gitdir(directory)
        assert gd is not None
        (gd / dw_nucleo.MARKER).write_text(json.dumps(
            {"id": request, "project": str(self.project), "branch": branch,
             "base": base, "gestion": str(self.root.parent), "directory": directory},
            ensure_ascii=False, indent=2) + "\n")
        return {"id": request, "project": str(self.project), "branch": branch,
                "base": base, "gestion": str(self.root.parent), "directory": directory}

    def commit(self, entry, text="entrega manual"):
        path = Path(entry["directory"]) / "manual.txt"
        path.write_text(text + "\n")
        self.git("add", "manual.txt", repo=entry["directory"])
        self.git("commit", "-qm", "Entrega manual del fixture", repo=entry["directory"])
        return self.git("rev-parse", "HEAD", repo=entry["directory"])

    def integrar(self, entry):
        """Merge local y publicación en origin/main: el integrado está en la ref que se LEE."""
        self.git("merge", "--ff-only", entry["branch"])
        self.git("update-ref", "refs/remotes/origin/main", self.git("rev-parse", "main"))

    def cerrar(self, entry, sha=None):
        return dw_cierre.close(str(self.root), entry["id"],
                        sha or self.git("rev-parse", "main"), str(self.base / "runtime.db"))

    def vivo(self, entry):
        return Path(entry["directory"]).exists() and entry["branch"] in self.git("branch", "--list")

    def test_manual_integrada_retira_worktree_y_rama_sin_suites(self):
        # M-154: cerrar no corre suites; el gate del fixture no deja corridas.
        entry = self.manual()
        self.commit(entry)
        self.integrar(entry)
        sha = self.git_fixture("rev-parse", "main")
        self.assertEqual(dw.main(["cerrar", str(self.root), "--pedido", entry["id"],
                                  "--integrado", sha]), 0)
        self.assertFalse(Path(entry["directory"]).exists())
        self.assertNotIn(entry["branch"], self.git_fixture("branch", "--list"))
        self.assertFalse((self.base / "gate.log").exists())

    def test_manual_no_integrada_se_rechaza_igual_que_antes(self):
        entry = self.manual()
        self.commit(entry)
        with self.assertRaisesRegex(ValueError, "no está integrado"):
            self.cerrar(entry)
        self.assertTrue(self.vivo(entry))
        self.assertFalse((self.base / "gate.log").exists())

    def test_manual_gate_rojo_ya_no_bloquea_el_cierre(self):
        # M-154: cerrar no corre suites; la marca roja ya no conserva nada.
        entry = self.manual()
        self.commit(entry)
        self.integrar(entry)
        (self.base / "gate-red").touch()
        self.cerrar(entry)
        self.assertFalse(Path(entry["directory"]).exists())
        self.assertNotIn(entry["branch"], self.git_fixture("branch", "--list"))

    def test_manual_acepta_integrado_ancestro_que_contiene_la_entrega(self):
        # M-154: --integrado acepta un ancestro de main que contiene la
        # entrega, no solo el tip exacto; un SHA previo a la integración se
        # rechaza con validación barata.
        entry = self.manual()
        previo = self.git_fixture("rev-parse", "main")
        self.commit(entry)
        with self.assertRaisesRegex(ValueError, "no está integrado"):
            self.cerrar(entry, sha=previo)
        self.assertTrue(self.vivo(entry))
        self.integrar(entry)
        viejo = self.git_fixture("rev-parse", "main")
        (self.project / "ajeno.txt").write_text("avance posterior\n")
        self.git_fixture("add", "ajeno.txt")
        self.git_fixture("commit", "-qm", "Avance posterior en main")
        self.assertNotEqual(self.git_fixture("rev-parse", "main"), viejo)
        with patch.object(dw_cierre, "gate",
                          side_effect=AssertionError("cerrar no corre el gate")) as gate:
            data = self.cerrar(entry, sha=viejo)
        gate.assert_not_called()
        self.assertEqual((data["status"], data["verified"]), ("closed", viejo))
        self.assertFalse(self.vivo(entry))

    def test_pedido_desconocido_sigue_fallando(self):
        with self.assertRaisesRegex(ValueError, "sin lanzamiento"):
            dw_cierre.close(str(self.root), "NADIE-0--PM-falso--000009",
                     self.git_fixture("rev-parse", "main"), str(self.base / "runtime.db"))

    def recibo(self, estado="delivered"):
        """Entrega con lanzamiento y recibo: rama real integrada en origin/main."""
        entry = self.manual()
        commit = self.commit(entry)
        self.integrar(entry)
        sha = self.git("rev-parse", "main")
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps({**entry, "session": "ses-cierre"}, ensure_ascii=False) + "\n")
        data = {**entry, "session": "ses-cierre", "commit": commit, "status": estado}
        if estado in ("verified", "closed"):
            data["verified"] = sha
        if estado == "closed":
            data["cerrado-por"] = f"integracion-en-main {sha}"
        dw_nucleo.receipt(self.root, entry["id"]).write_text(
            json.dumps(data, ensure_ascii=False) + "\n")
        return entry, data, sha

    def parches_cierre(self):
        """Aísla el cierre de deploy y git remoto; la lógica de transiciones es real."""
        return (
            patch.object(dw_cierre, "_idle", return_value=None),
            patch.object(dw_cierre, "_borrar_rama_remota", return_value=None),
            patch("worktree.close._estado_despliegue", return_value={"estado": "sin_estado"}),
            patch("worktree.close._aviso_despliegue", return_value=""),
        )

    @lento("git real: dos cierres con worktree, rama y merge en origin/main")
    def test_dos_cierres_seguidos_el_segundo_es_exito_sin_cambios(self):
        entry, _data, sha = self.recibo("verified")
        with ExitStack() as pila:
            for parche in self.parches_cierre():
                pila.enter_context(parche)
            primero = self.cerrar(entry, sha=sha)
            ruta = dw_nucleo.receipt(self.root, entry["id"])
            antes = json.loads(ruta.read_text())
            segundo = self.cerrar(entry, sha=sha)
        self.assertEqual((primero["status"], segundo["status"]), ("closed", "closed"))
        self.assertEqual(segundo, antes)
        self.assertEqual(json.loads(ruta.read_text()), antes)

    @lento("git real: carrera de dos cierres sobre worktree, rama y recibo")
    def test_carrera_cerrado_antes_de_la_transicion_final_es_exito(self):
        entry, _data, sha = self.recibo("delivered")
        real = dw_cierre._transicionar
        estados = []

        def con_carrera(root, pedido, a=None, **datos):
            estados.append(a)
            resultado = real(root, pedido, a, **datos)
            if a == "verified":
                # Otro cierre gana la carrera tras `verified`, antes del retiro final.
                ruta = dw_nucleo.receipt(root, pedido)
                vigente = json.loads(ruta.read_text())
                vigente["status"] = "closed"
                vigente["cerrado-por"] = f"integracion-en-main {vigente['verified']}"
                dw_cierre.escribir_estado(str(ruta), vigente)
            return resultado

        with ExitStack() as pila:
            for parche in self.parches_cierre():
                pila.enter_context(parche)
            with patch.object(dw_cierre, "_transicionar", side_effect=con_carrera):
                try:
                    salida = self.cerrar(entry, sha=sha)
                except ValueError as exc:
                    self.fail(f"sin el fix: {exc}")
        self.assertEqual(salida["status"], "closed")
        self.assertEqual(estados, ["verified"])
        self.assertEqual(json.loads(dw_nucleo.receipt(self.root, entry["id"]).read_text()), salida)

    @lento("git real: recibo closed con integrado anterior a la entrega")
    def test_cerrado_con_integrado_no_ancestro_sigue_fallando(self):
        entry, data, _sha = self.recibo("closed")
        previo = entry["base"]  # ancestro del integrado, anterior a la entrega
        with self.assertRaisesRegex(ValueError, "no está en origin/main"):
            self.cerrar(entry, sha=previo)
        self.assertEqual(json.loads(dw_nucleo.receipt(self.root, entry["id"]).read_text()), data)


if __name__ == "__main__":
    unittest.main()
