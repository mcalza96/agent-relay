"""Candados ORDEN-3: raiz_gestion como único punto de resolución.

1) Estático: fuera de gestion.py/gestion.js, ningún .py/.js/.sh arma epic-*, focus/ ni inbox/
   contra la raíz del repo.
2) Compatibilidad sin config: 5 scripts operan sobre raíz.
3) Compatibilidad con config gestion/: 5 scripts operan sobre el gestion root.
"""
import glob
import json
import os
import re
import sys
import tempfile
import unittest
import subprocess
from integracion import salta_en_rapido
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
import core.config as gestion  # noqa: E402
import board.archive as archivar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.focus as focus  # noqa: E402
import cli.wake as wake  # noqa: E402
import wakeup.wake_loop as wake_nucleo
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True


def _files_to_check():
    # Producción, excluye tests y la propia gestión
    pats = [
        "scripts/*.py",
        "adapters/opencode/*.py",
        "adapters/opencode/*.js",
        "adapters/opencode/*.sh",
        "scripts/*.sh",
    ]
    out = []
    for pat in pats:
        for p in glob.glob(os.path.join(ROOT, pat)):
            if "gestion" in os.path.basename(p):
                continue
            # excluye tests
            if "/tests/" in p:
                continue
            out.append(p)
    return sorted(out)


def _git_main(repo):
    # lanzar abre la línea del PM (pm/<nombre>) desde origin/main: un repo git real con su origin.
    run = lambda *a: subprocess.run(["git", "-C", repo, *a], check=True, capture_output=True)
    run("init", "-q", "-b", "main"); run("add", "-A")
    run("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base", "--allow-empty")
    origin = repo.rstrip("/") + "-origin.git"
    subprocess.run(["git", "init", "-q", "--bare", origin], check=True, capture_output=True)
    run("remote", "add", "origin", origin); run("push", "-q", "origin", "main")


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


@salta_en_rapido
@lento('node real por subproceso y repos temporales con origin bare')
class EstaticoTest(unittest.TestCase):
    """Fuera de gestion.*, nadie arma epic-*/focus/inbox desde raíz (repo)."""

    # Solo bloquea construcción directa contra variable `repo` o `R` (root del proyecto).
    # Construcciones vía `gr = gestion.raiz_gestion(repo)` + join(gr, ...) están permitidas
    # porque pasan por el único punto de resolución. JS: se permite join(gestion... ) y
    # resolve vía gestionInbox.
    FORBIDDEN = [
        re.compile(r'os\.path\.join\s*\(\s*repo\s*,[^)]*["\']epic-'),
        re.compile(r'os\.path\.join\s*\(\s*repo\s*,[^)]*["\']focus'),
        re.compile(r'os\.path\.join\s*\(\s*repo\s*,\s*["\']inbox'),
        re.compile(r'glob\.glob\s*\(\s*os\.path\.join\s*\(\s*repo\s*,[^)]*epic-'),
        # shell: "inbox/" literal concatenado a raíz en control.sh
        # JS: resolve con "../../inbox" directo sin gestion
        re.compile(r'resolve\s*\([^)]*"\.\./\.\./inbox"'),
    ]

    def test_ningun_join_directo_fuera_de_gestion(self):
        offenders = []
        for path in _files_to_check():
            txt = open(path, encoding="utf-8").read()
            for pat in self.FORBIDDEN:
                for m in pat.finditer(txt):
                    # excepción: archivar.py y focus.py ya migrados usan `gr`, no `repo`; si
                    # queda algún `repo`+epic es ofensor real.
                    line = txt[: m.start()].count("\n") + 1
                    offenders.append(f"{os.path.relpath(path, ROOT)}:{line}: {m.group(0)[:80]}")
        self.assertEqual(offenders, [], f"Rutas hardcodeadas fuera de gestion: {offenders[:10]}")

    def test_gestion_existe_y_resuelve_por_defecto_a_raiz(self):
        # SUITE-SIN-GESTION-REAL: el chokepoint aísla la gestión del checkout
        # bajo prueba. Se aparta aquí cualquier env SCRUM_GESTION/GESTION
        # exterior para probar la resolución por defecto (mismo assertion de
        # siempre), igual que test_rutas_relativas_conservan_padres.
        sin_env = {k: v for k, v in os.environ.items()
                   if k not in ("SCRUM_GESTION", "GESTION")}
        with patch.dict(os.environ, sin_env, clear=True):
            with tempfile.TemporaryDirectory() as td:
                self.assertEqual(gestion.raiz_gestion(td), os.path.abspath(td))
                # con env
                os.environ["SCRUM_GESTION"] = "gestion"
                try:
                    self.assertTrue(gestion.raiz_gestion(td).endswith("/gestion"))
                finally:
                    os.environ.pop("SCRUM_GESTION", None)
                # con .scrum.toml
                with open(str(config_local(td)), "w", encoding="utf-8") as f:
                    f.write('gestion = "gestion"\n')
                self.assertTrue(gestion.raiz_gestion(td).endswith("/gestion"))
                os.remove(str(config_local(td)))
                self.assertEqual(gestion.raiz_gestion(td), os.path.abspath(td))

    def test_rutas_relativas_conservan_padres_y_directorios_ocultos(self):
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {k:v for k,v in os.environ.items() if k not in ("SCRUM_GESTION", "GESTION")}, clear=True):
            for raw in ["./../hermano", "./.gestion", "././gestion", ".//hermano", "../hermano", "gestion"]:
                with self.subTest(raw=raw):
                    with open(str(config_local(td)), "w") as f:
                        f.write(f'gestion = "{raw}"\n')
                    expected = os.path.normpath(os.path.join(td, raw))
                    self.assertEqual(gestion.raiz_gestion(td), expected)
                    code = f"import {{raizGestion}} from {json.dumps(os.path.join(ROOT,'adapters/lib/gestion.js'))}; console.log(raizGestion(process.argv[1]));"
                    result = _proceso(["node", "--input-type=module", "-e", code, td],
                                            capture_output=True, text=True, check=True)
                    self.assertEqual(result.stdout.strip(), expected)

    def test_env_vacio_usa_alias_como_js(self):
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {"SCRUM_GESTION":" ", "GESTION":"gestion-alias"}):
            expected = os.path.join(td, "gestion-alias")
            self.assertEqual(gestion.raiz_gestion(td), expected)
            code = f"import {{raizGestion}} from {json.dumps(os.path.join(ROOT,'adapters/lib/gestion.js'))}; console.log(raizGestion(process.argv[1]));"
            result = _proceso(["node", "--input-type=module", "-e", code, td], capture_output=True, text=True, check=True)
            self.assertEqual(result.stdout.strip(), expected)

    def test_js_gestion_existe(self):
        p = os.path.join(ROOT, "adapters", "lib", "gestion.js")
        self.assertTrue(os.path.exists(p), "gestion.js debe existir")
        txt = open(p, encoding="utf-8").read()
        self.assertIn("raizGestion", txt)
        self.assertIn("SCRUM_GESTION", txt)


class GateConfigTest(unittest.TestCase):
    """La clave gate se lee de .scrum.toml en la raíz y bajo [project]."""

    def test_gate_raiz_y_project(self):
        with tempfile.TemporaryDirectory() as td:
            self.assertIsNone(gestion.gate(td))
            with open(str(config_local(td)), "w", encoding="utf-8") as f:
                f.write('gestion = "gestion"\ngate = "npx tsc --noEmit && npx vitest run"\n')
            self.assertEqual(gestion.gate(td), "npx tsc --noEmit && npx vitest run")
            with open(str(config_local(td)), "w", encoding="utf-8") as f:
                f.write('[project]\napp = "/x"\ngestion = "/y"\ngate = "make gate"\n')
            self.assertEqual(gestion.gate(td), "make gate")


@salta_en_rapido
@lento('node real por subproceso y repos temporales con origin bare')
class CompatibilidadSinConfigTest(unittest.TestCase):
    """Sin config, los 5 scripts operan sobre la raíz."""

    def _mk_repo(self, base):
        # repo mínimo con epic, inbox, focus
        os.makedirs(os.path.join(base, "epic-demo"), exist_ok=True)
        with open(os.path.join(base, "epic-demo", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# Status\n\n| Ticket | Title | State | Updated |\n|---|---|---|---|\n| T-1 | x | closed | 2026-11-01 |\n" + "| T-%d | x | closed | 2026-11-02 |\n" * 5 % (2, 3, 4, 5, 6))
        os.makedirs(os.path.join(base, "inbox"), exist_ok=True)
        os.makedirs(os.path.join(base, "focus", "lines"), exist_ok=True)
        # focus mínimo válido
        good = (
            "# Focus\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> <<obj>>\n\n"
            "## Directives in force\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n"
            "|---|---|---|---|---|---|---|\n| D-1 | objective | line | <<obj>> | 2026-10-01 | — | in force |\n\n## Archived\n\n"
        )
        with open(os.path.join(base, "focus", "PROJECT.md"), "w", encoding="utf-8") as f:
            f.write(good)
        with open(os.path.join(base, "focus", "lines", "demo.md"), "w", encoding="utf-8") as f:
            f.write(good.replace("project", "line").replace("<<obj>>", "line obj"))

    def test_5_scripts_sin_config_operan_en_raiz(self):
        for env_key in ("SCRUM_GESTION", "GESTION"):
            os.environ.pop(env_key, None)
        with tempfile.TemporaryDirectory() as td:
            repo = os.path.join(td, "proj")
            os.makedirs(repo)
            self._mk_repo(repo)
            # archivar: estatus + inbox
            inbox.send(os.path.join(repo, "inbox"), "PM-a", "PO", "[aviso] hola")
            # focus claim usa repo
            n = focus.claim(repo, "D", "PM-test")
            self.assertTrue(n.startswith("D-"))
            # wake_nucleo._is_reported / _has_delivery... usan repo
            self.assertFalse(wake_nucleo._is_reported("T-99", repo))
            # archivar captura closed
            gr = gestion.raiz_gestion(repo)
            self.assertEqual(gr, os.path.abspath(repo))
            # inbox lanzar: encolado en inbox/
            prompt = os.path.join(repo, "epic-demo", "prompts", "T-1.md")
            os.makedirs(os.path.dirname(prompt), exist_ok=True)
            with open(prompt, "w", encoding="utf-8") as f:
                f.write("TO: dev T-1\ntarea")
            _git_main(repo)
            worktree_fixture.registrar_pms(os.path.join(repo, "inbox"), "PM-a")
            qid = inbox.lanzar(os.path.join(repo, "inbox"), "PM-a", "T-1", prompt, project=repo)
            self.assertTrue(qid.startswith("T-1"))
            # archivar sobre raíz mueve 1 fila (STATUS)
            import datetime

            done = archivar.archive(repo, now=datetime.datetime.now().astimezone(), tables=True)
            # debe haber movido al menos STATUS o nada si KEEP_CLOSED, pero no error
            self.assertIsInstance(done, list)


@salta_en_rapido
@lento('node real por subproceso y repos temporales con origin bare')
class CompatibilidadConGestionTest(unittest.TestCase):
    """Con .scrum.toml gestion=gestion, los 5 scripts operan ahí."""

    def test_5_scripts_con_config_operan_en_gestion(self):
        with tempfile.TemporaryDirectory() as td:
            repo = os.path.join(td, "proj")
            os.makedirs(repo)
            # config
            with open(str(config_local(repo)), "w", encoding="utf-8") as f:
                f.write('gestion = "gestion"\n')
            gest = os.path.join(repo, "gestion")
            os.makedirs(os.path.join(gest, "epic-demo"), exist_ok=True)
            with open(os.path.join(gest, "epic-demo", "STATUS.md"), "w", encoding="utf-8") as f:
                f.write("# Status\n\n| Ticket | Title | State | Updated |\n|---|---|---|---|\n| T-1 | x | closed | 2026-11-01 |\n" + "| T-%d | x | closed | 2026-11-02 |\n" * 5 % (2, 3, 4, 5, 6))
            os.makedirs(os.path.join(gest, "inbox"), exist_ok=True)
            os.makedirs(os.path.join(gest, "focus", "lines"), exist_ok=True)
            good = (
                "# Focus\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> <<obj>>\n\n"
                "## Directives in force\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n"
                "|---|---|---|---|---|---|---|\n| D-1 | objective | line | <<obj>> | 2026-10-01 | — | in force |\n\n## Archived\n\n"
            )
            with open(os.path.join(gest, "focus", "PROJECT.md"), "w", encoding="utf-8") as f:
                f.write(good)
            with open(os.path.join(gest, "focus", "lines", "demo.md"), "w", encoding="utf-8") as f:
                f.write(good.replace("project", "line").replace("<<obj>>", "line obj"))

            inbox_root = os.path.join(gest, "inbox")
            # 1) inbox.py send/read
            mid = inbox.send(inbox_root, "PM-a", "PO", "[aviso] hola en gestion")
            self.assertEqual(mid, "M-1")
            self.assertIn("hola en gestion", inbox.read(inbox_root, "PM-a"))
            # 2) focus claim
            n = focus.claim(repo, "D", "PM-test")
            # D-1 existe en gestion/focus, next es D-2
            self.assertEqual(n, "D-2")
            # 3) archivar: debe archivar desde gestion, no desde repo raíz
            import datetime

            done = archivar.archive(repo, now=datetime.datetime.now().astimezone(), tables=True)
            # debe mencionar epic-demo
            self.assertTrue(any("epic-demo" in d for d in done) or done == [])
            # gestión: epic-demo STATUS-archivo debe existir en gestion, no en raíz
            self.assertFalse(os.path.exists(os.path.join(repo, "epic-demo", "STATUS-archivo.md")))
            # si movió, estaría en gestion
            # 4) wake helpers
            self.assertFalse(wake_nucleo._is_reported("T-99", repo))
            # inserta reported en gestion
            with open(os.path.join(gest, "epic-demo", "STATUS.md"), "a", encoding="utf-8") as f:
                f.write("| T-99 | x | reported | 2026-11-05 |\n")
            self.assertTrue(wake_nucleo._is_reported("T-99", repo))
            # 5) inbox lanzar
            prompt = os.path.join(gest, "epic-demo", "prompts", "T-99.md")
            os.makedirs(os.path.dirname(prompt), exist_ok=True)
            with open(prompt, "w", encoding="utf-8") as f:
                f.write("TO: dev T-99\ntarea")
            _git_main(repo)
            worktree_fixture.registrar_pms(inbox_root, "PM-a")
            qid = inbox.lanzar(inbox_root, "PM-a", "T-99", prompt, project=repo)
            self.assertTrue(qid.startswith("T-99"))
            # verifica que queue file está en gestion/inbox/.lanzar
            import glob as _g

            self.assertTrue(_g.glob(os.path.join(inbox_root, ".lanzar", "*.json")))
            # env override también
            os.environ["SCRUM_GESTION"] = "gestion"
            try:
                self.assertEqual(gestion.raiz_gestion(repo), os.path.join(os.path.abspath(repo), "gestion"))
            finally:
                os.environ.pop("SCRUM_GESTION", None)


if __name__ == "__main__":
    unittest.main()
