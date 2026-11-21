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
from integracion import salta_en_rapido
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import cierre as dw_cierre, nucleo as dw_nucleo
import dev_worktree as dw
import install


PEDIDO = "MAN-7--PM-falso--000001"
OTRO = "OTRO-1--PM-falso--000002"


@salta_en_rapido
class RetiroCierreManualTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name).resolve()
        self.project = self.base / "app"
        self.project.mkdir()
        self.root = self.base / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "fixture@example.test")
        self.git("config", "user.name", "Fixture")
        self.git("config", "core.hooksPath", "/dev/null")
        (self.project / ".scrum.toml").write_text(f'gestion = "{self.root.parent}"\n')
        (self.project / ".gitignore").write_text("node_modules/\n")
        install.install(self.project)
        gate = self.project / "scripts" / "verificar-commit.sh"
        gate.write_text('#!/bin/sh\nprintf "%s\\n" "$1" >> "$SCRUM_TEST_GATE_LOG"\ntest ! -e "$SCRUM_TEST_RED"\n')
        self.git("add", ".")
        self.git("commit", "-qm", "Base del fixture")
        # El buzón conoce el proyecto por otro pedido; el manual no deja rastro en el log.
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps({"id": OTRO, "project": str(self.project)}) + "\n")
        self.env = patch.dict(os.environ, {"SCRUM_TEST_GATE_LOG": str(self.base / "gate.log"),
                                           "SCRUM_TEST_RED": str(self.base / "gate-red")})
        self.env.start()

    def tearDown(self):
        self.env.stop()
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

    def cerrar(self, entry, sha=None):
        return dw_cierre.close(str(self.root), entry["id"],
                        sha or self.git("rev-parse", "main"), str(self.base / "runtime.db"))

    def vivo(self, entry):
        return Path(entry["directory"]).exists() and entry["branch"] in self.git("branch", "--list")

    def test_manual_integrada_retira_worktree_y_rama_sin_suites(self):
        # M-154: cerrar no corre suites; el gate del fixture no deja corridas.
        entry = self.manual()
        self.commit(entry)
        self.git("merge", "--ff-only", entry["branch"])
        sha = self.git("rev-parse", "main")
        self.assertEqual(dw.main(["cerrar", str(self.root), "--pedido", entry["id"],
                                  "--integrado", sha]), 0)
        self.assertFalse(Path(entry["directory"]).exists())
        self.assertNotIn(entry["branch"], self.git("branch", "--list"))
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
        self.git("merge", "--ff-only", entry["branch"])
        (self.base / "gate-red").touch()
        self.cerrar(entry)
        self.assertFalse(Path(entry["directory"]).exists())
        self.assertNotIn(entry["branch"], self.git("branch", "--list"))

    def test_manual_acepta_integrado_ancestro_que_contiene_la_entrega(self):
        # M-154: --integrado acepta un ancestro de main que contiene la
        # entrega, no solo el tip exacto; un SHA previo a la integración se
        # rechaza con validación barata.
        entry = self.manual()
        previo = self.git("rev-parse", "main")
        self.commit(entry)
        with self.assertRaisesRegex(ValueError, "no está integrado"):
            self.cerrar(entry, sha=previo)
        self.assertTrue(self.vivo(entry))
        self.git("merge", "--ff-only", entry["branch"])
        viejo = self.git("rev-parse", "main")
        (self.project / "ajeno.txt").write_text("avance posterior\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "Avance posterior en main")
        self.assertNotEqual(self.git("rev-parse", "main"), viejo)
        with patch.object(dw_cierre, "gate",
                          side_effect=AssertionError("cerrar no corre el gate")) as gate:
            data = self.cerrar(entry, sha=viejo)
        gate.assert_not_called()
        self.assertEqual((data["status"], data["verified"]), ("closed", viejo))
        self.assertFalse(self.vivo(entry))

    def test_pedido_desconocido_sigue_fallando(self):
        with self.assertRaisesRegex(ValueError, "sin lanzamiento"):
            dw_cierre.close(str(self.root), "NADIE-0--PM-falso--000009",
                     self.git("rev-parse", "main"), str(self.base / "runtime.db"))


if __name__ == "__main__":
    unittest.main()
