"""Candado de guard.js: git que pisa trabajo ajeno se bloquea en el checkout principal y se
permite en un worktree propio. Corre la función pura isGitBlocked con node (sin opencode)."""
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import unittest
from integracion import integracion, salta_en_rapido
import tempfile

GUARD = os.path.join(os.path.dirname(__file__), "../../adapters/opencode/guard.js")

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import firmas  # noqa: E402

CANDADO_GLOBAL = True

CASES = [
    # (comando, cwd, bloquea, regla)
    ("git stash -u", "/main", True, "git-stash"),
    ("git stash list", "/main", False, None),
    ("git checkout -- inbox/PO.md", "/main", True, "git-checkout"),
    ("git restore --staged a.py", "/main", True, "git-checkout"),
    ("git switch -c x", "/main", True, "git-checkout"),
    ("git reset --hard HEAD", "/main", True, "git-reset-hard"),
    ("git reset --soft HEAD~1", "/main", False, None),
    ("git clean -fd", "/main", True, "git-clean"),
    ("git add -A", "/main", True, "git-add-todo"),
    ("git add .", "/main", True, "git-add-todo"),
    ("git add .opencode/plugin/guard.js", "/main", False, None),
    ("git commit -am x", "/main", True, "git-commit-todo"),
    ("git commit --amend --no-edit", "/main", True, "git-commit-todo"),
    ("git commit --only a.py -m 'no uses git stash -a'", "/main", False, None),
    ("git commit --only a.py --allow-empty -m x", "/main", False, None),
    ("npm test && git -C /main stash", "/wt", True, "git-stash"),
    ("cd /main && git checkout .", "/wt", True, "git-checkout"),
    ('git -C "/main" stash', "/wt", True, "git-stash"),
    ("git -C '/main' stash", "/wt", True, "git-stash"),
    ('cd "/main" && git stash', "/wt", True, "git-stash"),
    ('git --no-pager stash', "/main", True, "git-stash"),
    ('git --no-pager -C "/main" stash', "/wt", True, "git-stash"),
    ('git clean --force', "/main", True, "git-clean"),
    ('git -C "/main" stash list', "/wt", False, None),
    ('echo "git -C /main stash"', "/main", False, None),
    ("git commit --only a.py -m '--amend'", "/main", False, None),
    ('git commit --only a.py -m "-a"', "/main", False, None),
    ('git commit --only a.py --message "--amend"', "/main", False, None),
    ('git commit --only a.py -m "--amend" --amend', "/main", True, "git-commit-todo"),
    # En un worktree propio el árbol es local, pero los stashes siguen siendo globales.
    ("git stash && git checkout -b y && git reset --hard", "/wt", True, "git-stash"),
    ("git checkout -b y && git reset --hard", "/wt", False, None),
    ("cd /main && cd ../wt && git stash", "/x", True, "git-stash"),
    ("git stash list", "/wt", False, None),
    ("git stash show", "/wt", False, None),
    # A main de la app solo por mergear (dueño 2026-11-16); el repo de gestión empuja su main.
    ("gh pr merge 156 --squash", "/wt", True, "integrar-a-main"),
    ("cd /tmp/x && GH_TOKEN=1 gh pr merge 3", "/x", True, "integrar-a-main"),
    ("git push origin main", "/wt", True, "integrar-a-main"),
    ("git -C /main push -u origin HEAD:main", "/x", True, "integrar-a-main"),
    ("git push origin +fix:refs/heads/main", "/wt", True, "integrar-a-main"),
    ("git push origin main", "/gestion", False, None),
    ("git push -u origin fix-scroll", "/wt", False, None),
    ("git push origin --delete no-3pt-col", "/main", False, None),
    ("gh pr view 156 --json additions", "/wt", False, None),
    # mencionarlo no es correrlo
    ("echo 'git stash'", "/main", False, None),
    ("cat <<EOF\ngit reset --hard\nEOF", "/main", False, None),
]


@integracion
class MergearSoloPoTest(unittest.TestCase):
    def test_mergear_se_bloquea_para_dev_y_pm_y_pasa_para_po(self):
        lib = os.path.abspath(os.path.join(os.path.dirname(GUARD), "../lib/shell_guard.js"))
        script = (f"const g = await import({json.dumps(lib)});"
                  "const out=[]; for (const [env, dir] of JSON.parse(process.argv[1])) {"
                  "process.env.AGENT_RELAY_BUZON=env;"
                  "try { g.enforceMergearSoloPo('/tmp/no-write', {tool:'shell',sessionID:'s',"
                  "input:{command:'python3 scripts/dev_worktree.py mergear /g --pr 1'}}, dir); out.push('pasa'); }"
                  "catch(e) { out.push(e.message.split('.')[0]); }} console.log(JSON.stringify(out));")
        with tempfile.TemporaryDirectory() as tmp:
            dev = os.path.join(tmp, "dev")
            gitdir = os.path.join(tmp, "gitdir")
            os.mkdir(dev)
            os.mkdir(gitdir)
            Path(dev, ".git").write_text(f"gitdir: {gitdir}\n")
            Path(gitdir, "scrum-dev.json").write_text("{}")
            casos = [("PM-tests", "/main"), ("", dev), ("PO", "/main")]
            resultado = subprocess.check_output(["node", "--input-type=module", "-e", script,
                                                 json.dumps(casos)], text=True)
        self.assertEqual(json.loads(resultado), ["bloqueado: mergear-solo-po (pm, AGENT_RELAY_BUZON)",
                                                  "bloqueado: mergear-solo-po (dev, worktree-dev)",
                                                  "pasa"])


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class GuardGitTest(unittest.TestCase):
    def test_reglas_de_git(self):
        script = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "const cases = JSON.parse(process.argv[1]);"
            "const isShared = (d) => d === '/main';"
            "const isApp = (d) => ['/main', '/wt'].includes(d);"
            "console.log(JSON.stringify(cases.map(([c, cwd]) => g.isGitBlocked(c, cwd, isShared, isApp))));"
        )
        out = subprocess.run(["node", "--input-type=module", "-e", script, json.dumps(CASES)],
                             capture_output=True, text=True, timeout=30)
        self.assertEqual(out.returncode, 0, out.stderr)
        for (cmd, cwd, blocked, regla), res in zip(CASES, json.loads(out.stdout)):
            with self.subTest(cmd=cmd, cwd=cwd):
                self.assertEqual(res["blocked"], blocked, res)
                if blocked:
                    self.assertEqual(res["regla"], regla)


    def test_alta_directa_de_pm_por_shell(self):
        cases = [
            ('opencode run --title "PM-nucleo" "lee tu buzón"', True),
            ('cd /tmp && /opt/bin/opencode run --title=PM-ranking x', True),
            ('opencode run --title PM-PO265 x', True),
            ("opencode api session.create --data '{\"title\":\"PM-ranking\"}'", True),
            ('opencode run --title "dev SIM-270" x', False),
            ("echo 'opencode run --title PM-ranking x'", False),
            ('python3 wake.py --pm inbox PM-ranking --repo .', False),
        ]
        script = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "console.log(JSON.stringify(JSON.parse(process.argv[1]).map(g.isDirectPmLaunch)));"
        )
        actual = subprocess.check_output(
            ["node", "--input-type=module", "-e", script, json.dumps([cmd for cmd, _ in cases])],
            text=True,
        )
        self.assertEqual(json.loads(actual), [blocked for _, blocked in cases])

    def test_skill_instalada_solo_avanza(self):
        # 2026-11-13: el PO de costos «actualizó» la skill con reset --hard y mv a un respaldo.
        S = "/Users/u/.claude/skills/scrum-kanban-agents"
        cases = [
            (f"git -C {S} reset --hard origin/main", "", True),
            (f"cd {S} && git checkout -- .", "", True),
            (f"git -C {S} clean -fd", "", True),
            (f"git -C {S} stash", "", True),
            (f"mv {S}/scripts/pm_sessions.py /tmp/x/", "", True),
            (f"rm -rf {S}/scripts/tmp", "", True),
            # R2 (M-2994): el primer word va entre comillas y sigue siendo el comando.
            (f'"rm" -rf {S}/scripts/tmp', "", True),
            (f'"mv" {S}/scripts/pm_sessions.py /tmp/x/', "", True),
            (f'rm -rf "{S}/scripts/tmp"', "", True),
            (f'git -C "{S}" reset --hard origin/main', "", True),
            # R3 (M-3014): el argumento entre comillas de sh/bash/zsh -c o eval es un comando.
            (f'sh -c "git -C {S} reset --hard origin/main"', "", True),
            (f'bash -c "rm -rf {S}/scripts/tmp"', "", True),
            (f'eval "rm -rf {S}/scripts/tmp"', "", True),
            (f"python3 {S}/scripts/inbox.py send inbox --msg \"el comando rm no aplica\"", "", False),
            (f"python3 {S}/scripts/inbox.py send inbox --msg \"menciona mv en el texto\"", "", False),
            ("git reset --hard origin/main", S, True),
            ("rm adapters/lib/shell_guard.js", S, True),
            (f"git -C {S} pull --ff-only", "", False),
            (f"git -C {S} fetch origin && git -C {S} status --short", "", False),
            (f"cd {S} && python3 -m unittest discover -s scripts/tests", "", False),
            (f"python3 {S}/scripts/inbox.py read inbox PO", "", False),
            ("git reset --hard origin/main", "/Users/u/.scrum-worktrees/agent-relay/x", False),
        ]
        script = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "console.log(JSON.stringify(JSON.parse(process.argv[1]).map(([c, w]) =>"
            " g.isSkillInstaladaDestructiva(c, w))));"
        )
        actual = subprocess.check_output(
            ["node", "--input-type=module", "-e", script, json.dumps([[c, w] for c, w, _ in cases])],
            text=True,
        )
        self.assertEqual(json.loads(actual), [b for _, _, b in cases])

    def test_mensaje_buzon_con_dolar_expandido(self):
        # 2026-11-18: M-58 llegó como «US/bin/zsh,40»: el shell expandió $0 dentro de comillas dobles.
        I = "python3 /s/scripts/inbox.py"
        cases = [
            (f'{I} send inbox/ --to PO --from PM-a "[aviso] costo US$0,40"', True),
            (f'{I} reply inbox/ PM-a M-3 "[reporte] US$500 en total"', True),
            (f"cd /g && {I} send inbox/ --to PO --from PM-a costo $1", True),
            (f'{I} send inbox/ --to PO --from PM-a "a\'b $2"', True),
            (f"{I} send inbox/ --to PO --from PM-a '[aviso] costo US$0,40'", False),
            (f'{I} send inbox/ --to PO --from PM-a "[aviso] costo US\\$0,40"', False),
            (f'{I} send inbox/ --to PO --from PM-a "[aviso] commit $SHA en ${{RAMA}}"', False),
            (f'{I} read inbox/ PO && echo "$0"', False),
            (f"awk '{{print $1}}' x.txt && {I} send inbox/ --to PO --from PM-a 'ok'", False),
            (f"{I} send inbox/ --to PO --from PM-a \"$(cat <<'EOF'\nUS$0,40\nEOF\n)\"", False),
            ('echo "US$0,40"', False),
        ]
        script = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "console.log(JSON.stringify(JSON.parse(process.argv[1]).map(c => g.isMensajeConDolarExpandido(c))));"
        )
        actual = subprocess.check_output(
            ["node", "--input-type=module", "-e", script, json.dumps([c for c, _ in cases])], text=True)
        self.assertEqual(json.loads(actual), [b for _, b in cases])

    def test_sesion_solo_po(self):
        # 2026-11-13: el dev de SIM-289 firmó la cookie del dueño con el secreto de auth vía un
        # script; el comando (`npx tsx scripts/captura.ts`) no nombraba la cookie.
        with tempfile.TemporaryDirectory() as temp:
            app, wt = os.path.join(temp, "app"), os.path.join(temp, "wt")
            gitdir = os.path.join(app, ".git", "worktrees", "wt")
            os.makedirs(gitdir)
            os.makedirs(os.path.join(wt, "scripts"))
            with open(os.path.join(app, ".scrum.toml"), "w") as f:
                f.write('gestion = "."\nsesion = ["better-auth.session_token"]  # cookie de login\n')
            with open(os.path.join(wt, ".git"), "w") as f:
                f.write(f"gitdir: {gitdir}\n")
            with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
                json.dump({"id": "x", "project": app, "gestion": app}, f)
            with open(os.path.join(wt, "scripts", "captura.ts"), "w") as f:
                f.write('await page.context().addCookies([{ name: "better-auth.session_token" }]);\n')
            with open(os.path.join(wt, "scripts", "limpio.ts"), "w") as f:
                f.write('process.env.BETTER_AUTH_SECRET ??= "secreto-de-prueba";\n')
            cases = [
                ("npx tsx scripts/captura.ts", wt, True),
                (f"cd /tmp && node {wt}/scripts/captura.ts", wt, True),
                ("node -e 'document.cookie=\"better-auth.session_token=x\"'", wt, True),
                ("node <<EOF\nconst c = 'better-auth.session_token'\nEOF", wt, True),
                ("npx tsx --test scripts/limpio.ts", wt, False),
                ("npx tsc --noEmit && git status", wt, False),
                ("npx tsx scripts/captura.ts", app, False),  # el PO, en el checkout principal
            ]
            script = (
                f"const g = await import({json.dumps(os.path.abspath(os.path.join(os.path.dirname(GUARD), '../lib/shell_guard.js')))});"
                "const r = []; for (const [c, dir] of JSON.parse(process.argv[1])) {"
                " try { g.enforceSesionSoloPo(process.argv[2], {tool: 'bash', input: {command: c}}, dir); r.push(false); }"
                " catch (e) { r.push(e.message.startsWith('bloqueado: sesion-solo-po')); } }"
                "console.log(JSON.stringify(r));"
            )
            actual = subprocess.check_output(
                ["node", "--input-type=module", "-e", script, json.dumps([[c, d] for c, d, _ in cases]), temp],
                text=True,
            )
            self.assertEqual(json.loads(actual), [b for _, _, b in cases])

    def test_ruta_git_es_dato_no_codigo_shell(self):
        with tempfile.TemporaryDirectory() as temp:
            project = os.path.join(temp, "$(touch marcador_inyeccion)")
            os.mkdir(project)
            subprocess.run(["git", "init", "-q", project], check=True)
            script = (f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
                      "console.log(g.sharedCheckout(process.argv[1])(process.argv[1]));")
            result = subprocess.run(["node", "--input-type=module", "-e", script, project],
                                    cwd=temp, capture_output=True, text=True, check=True)
            self.assertFalse(os.path.exists(os.path.join(temp, "marcador_inyeccion")))
            self.assertEqual(result.stdout.strip(), "true")

    def test_cierre_manual_solo_para_worktrees_administrados(self):
        with tempfile.TemporaryDirectory() as temp:
            project = os.path.realpath(os.path.join(temp, "principal"))
            managed = os.path.realpath(os.path.join(temp, "dev administrado"))
            ordinary = os.path.realpath(os.path.join(temp, "otro"))
            def git(*args):
                return subprocess.check_output(["git", "-C", project, *args], text=True).strip()
            subprocess.run(["git", "init", "-qb", "main", project], check=True)
            git("-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "--allow-empty", "-qm", "base")
            git("worktree", "add", "-qb", "dev/T-1", managed)
            git("worktree", "add", "-qb", "ordinary", ordinary)
            from pathlib import Path
            gd = Path(Path(managed, ".git").read_text().strip()[8:])
            data = {"id": "T-1", "directory": managed, "project": project,
                    "branch": "dev/T-1", "gestion": os.path.join(temp, "gestion")}
            (gd / "scrum-dev.json").write_text(json.dumps(data))
            cases = [
                (f"git worktree unlock '{managed}'", project, True),
                (f"git worktree remove --force --force '{managed}'", project, True),
                (f"git -C '{project}' worktree remove '{managed}' --force", ordinary, True),
                (f"cd '{project}' && git worktree unlock 'dev administrado'", ordinary, True),
                ("git branch -D dev/T-1", ordinary, True),
                (f"cd '{project}' && git branch --delete --force dev/T-1", ordinary, True),
                ("git update-ref -d refs/heads/dev/T-1", project, True),
                ("git update-ref --delete refs/heads/dev/T-1", project, True),
                ("git branch -df dev/T-1", project, True),
                (f"git worktree unlock '{ordinary}'", project, False),
                (f"git worktree remove --force '{ordinary}'", project, False),
                ("git branch -D ordinary", project, False),
                ("git branch -rd origin/dev/T-1", project, False),
                ("git update-ref -d refs/heads/ordinary", project, False),
                ("git worktree list --porcelain", managed, False),
                ("echo 'git branch -D dev/T-1'", project, False),
                ("python3 scripts/dev_worktree.py cerrar inbox --pedido T-1 --integrado HEAD", project, False),
                ("python3 scripts/dev_worktree.py descartar inbox --pedido T-1 --motivo x", project, False),
                ("relay dev_worktree cerrar inbox --pedido T-1 --integrado HEAD", project, False),
                ("relay dev_worktree descartar inbox --pedido T-1 --motivo x", project, False),
            ]
            script = (f"const g=await import({json.dumps(os.path.abspath(GUARD))});"
                      "console.log(JSON.stringify(JSON.parse(process.argv[1]).map(([cmd,cwd])=>g.isGitBlocked(cmd,cwd,()=>false))));")
            out = subprocess.check_output(["node", "--input-type=module", "-e", script, json.dumps(cases)], text=True)
            for case, result in zip(cases, json.loads(out)):
                with self.subTest(command=case[0]):
                    self.assertEqual(result["blocked"], case[2], result)
                    if case[2]:
                        self.assertEqual(result["regla"], "git-cierre-administrado")
                        self.assertIn("cerrar '" + os.path.join(temp, "gestion", "inbox") + "'", result["command"])
                        self.assertIn("--pedido 'T-1' --integrado " + git("rev-parse", "main"), result["command"])
            # El hook propaga el rechazo y entrega la instrucción correcta, sin ejecutar Git.
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "try{await before({tool:'shell',input:{command:'git branch -D dev/T-1'}});"
                    "console.log('permitido');}catch(e){console.log(e.message);}")
            out = subprocess.check_output(["node", "--input-type=module", "-e", hook, project], text=True)
            self.assertIn("bloqueado: git-cierre-administrado", out)
            self.assertIn("El PO debe cerrar", out)
            self.assertIn("--pedido 'T-1'", out)
            # No se perdió trabajo ni se modificaron refs al inspeccionar los comandos.
            self.assertTrue(Path(managed).is_dir())
            self.assertEqual(git("rev-parse", "dev/T-1"), git("rev-parse", "main"))
            # Incluso un directorio borrado por fuera de Git conserva la protección de su rama.
            shutil.rmtree(managed)
            out = subprocess.check_output(["node", "--input-type=module", "-e", script,
                                           json.dumps([("git branch -D dev/T-1", project)])], text=True)
            self.assertTrue(json.loads(out)[0]["blocked"])

    def test_cierre_no_integrado_nombra_descartar(self):
        with tempfile.TemporaryDirectory() as temp:
            project = os.path.realpath(os.path.join(temp, "principal"))
            managed = os.path.realpath(os.path.join(temp, "dev propio"))
            def git(*args):
                return subprocess.check_output(["git", "-C", project, *args], text=True).strip()
            subprocess.run(["git", "init", "-qb", "main", project], check=True)
            git("-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "--allow-empty", "-qm", "base")
            git("worktree", "add", "-qb", "dev/T-9", managed)
            subprocess.run(["git", "-C", managed, "-c", "user.name=Test", "-c", "user.email=test@example.test",
                            "commit", "--allow-empty", "-qm", "entrega"], check=True)
            from pathlib import Path
            gd = Path(Path(managed, ".git").read_text().strip()[8:])
            data = {"id": "T-9", "directory": managed, "project": project,
                    "branch": "dev/T-9", "gestion": os.path.join(temp, "gestion")}
            (gd / "scrum-dev.json").write_text(json.dumps(data))
            script = (f"const g=await import({json.dumps(os.path.abspath(GUARD))});"
                      "console.log(JSON.stringify(JSON.parse(process.argv[1]).map(([cmd,cwd])=>g.isGitBlocked(cmd,cwd,()=>false))));")
            out = subprocess.check_output(["node", "--input-type=module", "-e", script, json.dumps(
                [("git branch -D dev/T-9", project),
                 ("relay dev_worktree descartar inbox --pedido T-9 --motivo x", project)])], text=True)
            bloqueado, descartar = json.loads(out)
            self.assertTrue(bloqueado["blocked"])
            self.assertIn("descartar", bloqueado.get("alternativa") or "")
            self.assertIn("--motivo", bloqueado["alternativa"])
            self.assertFalse(descartar["blocked"])

    def test_integrar_a_main_sugiere_relay_mergear(self):
        # RELAY-CLI (M-1): la instrucción usa `relay dev_worktree mergear`; el .py directo
        # no queda como vía sugerida (sin puerta lateral).
        with tempfile.TemporaryDirectory() as project:
            subprocess.run(["git", "init", "-qb", "main", project], check=True)
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "try{await before({tool:'shell',input:{command:'git push origin main'}});"
                    "console.log('permitido');}catch(e){console.log(e.message);}")
            out = subprocess.check_output(["node", "--input-type=module", "-e", hook, project], text=True)
            self.assertIn("bloqueado: integrar-a-main", out)
            self.assertIn("relay", out)
            self.assertIn("dev_worktree mergear", out)
            self.assertNotIn("dev_worktree.py", out)

    def test_subagente_no_hace_de_pm_ni_de_dev(self):
        # 2026-11-10: un PO de costos creó 78 subagentes «PM-*» y 37 «Dev COT-*» que saltaron buzón y worktree.
        with tempfile.TemporaryDirectory() as temp:
            project = os.path.realpath(temp)
            subprocess.run(["git", "init", "-q", project], check=True)
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out=[];for(const [tool,d] of JSON.parse(process.argv[2])){try{await before({tool,"
                    "input:{agent:'general',description:d,prompt:'x'}});out.push('permitido');}"
                    "catch(e){out.push(e.message.split(' ')[1]);}}console.log(JSON.stringify(out));")
            cases = [("subagent", "PM-app escribe COT-A3", "subagente-rol."),
                     ("subagent", "Dev COT-D1 tablas + seed", "subagente-rol."),
                     ("task", "dev one-shot LEGAL-8", "subagente-rol."),
                     ("subagent", "pm verifica", "subagente-rol."),
                     ("subagent", "Atacante cifras y gates", "permitido"),
                     ("subagent", "relaunch PM-ui", "permitido"),
                     ("subagent", "devolver por D-190", "permitido"),
                     ("read", "PM-app", "permitido")]
            out = subprocess.run(["node", "--input-type=module", "-e", hook, project,
                                  json.dumps([[t, d] for t, d, _ in cases])],
                                 capture_output=True, text=True, timeout=30)
            self.assertEqual(out.returncode, 0, out.stderr)
            for (tool, d, esperado), res in zip(cases, json.loads(out.stdout)):
                with self.subTest(tool=tool, description=d):
                    self.assertEqual(res, esperado)

    def test_add_todo_bloqueado_tambien_en_el_repo_de_gestion(self):
        # 2026-11-10: costos-gestion es otro repo; un `git add -A` de un PM se llevó una épica ajena.
        with tempfile.TemporaryDirectory() as temp:
            temp = os.path.realpath(temp)
            project, gestion = os.path.join(temp, "app"), os.path.join(temp, "app-gestion")
            for repo in (project, gestion):
                subprocess.run(["git", "init", "-q", repo], check=True)
            with open(os.path.join(project, ".scrum.toml"), "w") as f:
                f.write(f'[project]\ngestion = "{gestion}"\n')
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out=[];for(const c of JSON.parse(process.argv[2])){try{await before({tool:'shell',"
                    "input:{command:c}});out.push('permitido');}catch(e){out.push(e.message.split(' ')[1]);}}"
                    "console.log(JSON.stringify(out));")
            cases = [(f"cd '{gestion}' && git add -A && git commit -m x", "git-add-todo"),
                     (f"git -C '{gestion}' commit -am x", "git-commit-todo"),
                     (f"git -C '{gestion}' add epic/EPIC.md", "permitido"),
                     (f"git -C '{gestion}' commit --only epic/EPIC.md -m x", "permitido"),
                     ("git add -A", "git-add-todo")]
            env = {k: v for k, v in os.environ.items() if k not in ("SCRUM_GESTION", "GESTION")}
            out = subprocess.run(["node", "--input-type=module", "-e", hook, project,
                                  json.dumps([c for c, _ in cases])],
                                 capture_output=True, text=True, timeout=30, env=env)
            self.assertEqual(out.returncode, 0, out.stderr)
            for (cmd, esperado), res in zip(cases, json.loads(out.stdout)):
                with self.subTest(cmd=cmd):
                    self.assertEqual(res, esperado)
            # Escribir en la gestión (reportes de los devs) no se vuelve "escritura-principal".
            script = (f"const g=await import({json.dumps(os.path.abspath(GUARD))});"
                      "console.log(g.sharedCheckout(process.argv[1])(process.argv[2]));")
            res = subprocess.run(["node", "--input-type=module", "-e", script, project, gestion],
                                 capture_output=True, text=True, env=env, check=True)
            self.assertEqual(res.stdout.strip(), "false")

    def test_el_barrido_no_se_apaga(self):
        # 2026-11-05: el plan de pausa de ORDEN-5 hizo bootout del barrido y nadie vio al dueño parado.
        cases = [("launchctl bootout gui/501/cl.jitdata.portafolio.sweep", True),
                 ("cd x && launchctl unload ~/Library/LaunchAgents/a.plist", True),
                 ("sudo launchctl disable gui/501/x", True),
                 ("echo 'launchctl bootout x'", False),
                 ("launchctl list | grep jitdata", False),
                 ("launchctl bootstrap gui/501 a.plist", False)]
        script = (f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
                  "console.log(JSON.stringify(JSON.parse(process.argv[1]).map(c => g.isLaunchctlBlocked(c))));")
        out = subprocess.run(["node", "--input-type=module", "-e", script, json.dumps([c for c, _ in cases])],
                             capture_output=True, text=True, timeout=30)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(json.loads(out.stdout), [b for _, b in cases])


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class SegundoPlanoTest(unittest.TestCase):
    """Los comandos largos corren en segundo plano: el agente no espera bloqueado (medido 2026-11-12)."""

    def test_hook_manda_a_segundo_plano_solo_los_comandos_largos(self):
        with tempfile.TemporaryDirectory() as project:
            skill = os.path.realpath(os.path.join(os.path.dirname(GUARD), "../.."))
            # SEGUNDO-PLANO-FP: otra copia byte-idéntica de los ayudantes + una a
            # medio modificar + una relativa bajo el workdir.
            copia = os.path.join(project, "otra-copia")
            os.makedirs(os.path.join(copia))
            for _f in ("inbox.py", "dev_worktree.py"):
                shutil.copy(os.path.join(skill, "scripts", _f), os.path.join(copia, _f))
            os.makedirs(os.path.join(copia, "scripts"))
            shutil.copy(os.path.join(skill, "scripts", "inbox.py"),
                        os.path.join(copia, "scripts", "inbox.py"))
            with open(os.path.join(copia, "scripts", "inbox.py"), "a") as _fh:
                _fh.write("\n# copia a medio modificar: ya no es el ayudante\n")
            relscripts = os.path.join(project, "scripts")
            os.makedirs(relscripts)
            shutil.copy(os.path.join(skill, "scripts", "inbox.py"),
                        os.path.join(relscripts, "inbox.py"))
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out={};for(const command of JSON.parse(process.argv[2])){"
                    "const e={tool:'shell',input:{command}};try{await before(e);}catch(_){}"
                    "out[command]=e.input.background===true;}"
                    "console.log(JSON.stringify(out));")
            casos = {"npx vitest run lib/a.test.ts": True, "bash scripts/verificar-commit.sh abc": True,
                     "cd x && npx tsc --noEmit 2>&1 | tail": True, "git status": False,
                     "grep vitest package.json": False, "npx tsc --version": False,
                     # Fugas medidas tras activarlo (2026-11-12): 15-59 s cada una sin segundo plano.
                     "cd w\n/usr/bin/time -p bash -c 'X=1 npx tsx --test lib/a.test.ts 2>&1 | tail' 2>&1 | cat": True,
                     "git -C /tmp/m push origin HEAD:main 2>&1 | tail -n 2": True,
                     "find /Users/yo -name a.md 2>/dev/null | head": True,
                     "find ~ -name a.md": True, "find lib -name '*.test.ts'": False,
                     "git -C /tmp/m status": False,
                     "./node_modules/.bin/tsx --test lib/a.test.ts 2>&1 | tail -n 30": True,
                     "find /var/folders -name x.log 2>&1 | head": True, "find / -name x": True,
                     "find /Users/yo/proyecto/lib -name x": False, "find . -name x": False,
                     # Fugas medidas desde el gate 2026-11-12 (nombres inventados, misma forma).
                     "/Users/u/.nvm/versions/node/v24/bin/npx tsc --noEmit 2>&1 | head": True,
                     "npx --prefix /tmp/w tsc --noEmit 2>&1 | tail -n 5": True,
                     "bash /tmp/w/scripts/salud.sh 2>&1 | head -n 20": True,
                     "bash /tmp/w/scripts/limpiar-builds.sh 2>&1 | head": True,
                     "curl -s http://localhost:3000/x 2>&1 | head": True,
                     "curl -s https://api.github.com/x 2>&1 | head": False,
                     "node -e \"x=setTimeout(()=>{},1000)\" 2>&1": True,
                     "node -e \"console.log(1)\"": False,
                     "\"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\" --headless --screenshot=/tmp/t.png http://localhost:3000/x 2>&1 | head": True,
                     "python3 -c \"print(1)\" 2>&1 | head": True,
                     "python3 scripts/medir.py 2>&1 | tail": True,
                     "TMPWT=x; python3 << 'PY'": True,
                     # ESPERA-SIN-TURNOS: el echo literal ya no corre (espera-vacia),
                     # así que tampoco va a segundo plano (sigue False).
                     "echo 'python3 << PY'": False,
                     # `opencode run --session` espera la respuesta (2026-11-13); --format es instantáneo.
                     "cd /tmp/w && /Users/u/.opencode/bin/opencode run --session ses_abc123 \"Tienes un encargo\" 2>&1 | tail": True,
                     "opencode run --session ses_x \"msg\"": True,
                     "opencode run --format json --title \"dev-x\" 2>&1 | head": False,
                     "opencode run --help 2>&1 | head": False,
                     # `npx tsx scripts/<x>.ts` (compila+ejecuta) bloquea igual que --test.
                     "npx tsx scripts/tarea-larga.ts 2>&1 | tail -n 20": True,
                     "cd /tmp/w && npx tsx scripts/tarea-larga.ts 2>&1; echo \"EXIT:$?\"": True}
            # 2026-11-18: los ayudantes de esta skill son de segundos; los lentos siguen afuera.
            # RELAY-CLI: cada forma directa tiene su par por relay (sin puerta lateral).
            # SEGUNDO-PLANO-FP: registrar-pr corre el gate (156 s) y mergear la cola+gate
            # (162 s): rojos en toda copia (ticket §1: "suite, gate, mergear" son correctos).
            # La misma ayuda byte-idéntica en otra copia o relativa vale (verde); a medio
            # modificar o inexistente bloquea (rojo).
            casos.update({f"python3 {skill}/scripts/inbox.py read /g/inbox --to pm": False,
                          f"python3 {skill}/adapters/opencode/wake.py --dry-run": False,
                          f"cd /tmp/w && python3 {skill}/scripts/dev_worktree.py entregar /g/inbox --pedido x 2>&1 | tail": False,
                          f"python3 {skill}/scripts/dev_worktree.py cerrar /g/inbox --pedido x": True,
                          f"python3 {skill}/scripts/tests/test_guard.py": True,
                          f"python3 {skill}/scripts/relay.py inbox read /g/inbox --to pm": False,
                          "relay inbox read /g/inbox --to pm": False,
                          f"cd /tmp/w && python3 {skill}/scripts/relay.py dev_worktree entregar /g/inbox --pedido x 2>&1 | tail": False,
                          "relay dev_worktree entregar /g/inbox --pedido x": False,
                          f"python3 {skill}/scripts/relay.py dev_worktree cerrar /g/inbox --pedido x": True,
                          "relay dev_worktree cerrar /g/inbox --pedido x": True,
                          "relay dev_worktree descartar /g/inbox --pedido x --motivo y": True,
                          f"python3 {skill}/scripts/relay.py dev_worktree registrar-pr /g/inbox --pr 3": True,
                          "relay dev_worktree registrar-pr /g/inbox --pr 3": True,
                          f"python3 {skill}/scripts/dev_worktree.py registrar-pr /g/inbox --pr 3": True,
                          f"python3 {skill}/scripts/dev_worktree.py mergear /g/inbox --pr 3": True,
                          "relay dev_worktree mergear /g/inbox --pr 3": True,
                          f"python3 {copia}/inbox.py read /g/inbox --to pm": False,
                          f"python3 {copia}/dev_worktree.py entregar /g/inbox --pedido x": False,
                          f"python3 {copia}/dev_worktree.py registrar-preview /g/inbox --pr 3 --pid 1 --puerto 2": False,
                          f"python3 {copia}/dev_worktree.py linea sincronizar --linea ejecutable /g/inbox": False,
                          f"python3 {copia}/dev_worktree.py cerrar /g/inbox --pedido x": True,
                          f"python3 {copia}/dev_worktree.py registrar-pr /g/inbox --pr 3": True,
                          f"python3 {copia}/dev_worktree.py mergear /g/inbox --pr 3": True,
                          f"python3 {copia}/scripts/inbox.py read /g/inbox --to pm": True,
                          "python3 scripts/inbox.py read /g/inbox --to pm": False,
                          "python3 /tmp/otra/scripts/inbox.py read /g/inbox": True})
            out = subprocess.check_output(["node", "--input-type=module", "-e", hook, project,
                                           json.dumps(list(casos))], text=True)
            self.assertEqual(json.loads(out), casos)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class EsperaSinTurnosTest(unittest.TestCase):
    """ESPERA-SIN-TURNOS: en sesión dev (one-shot) el comando largo corre en
    primer plano con tope suficiente para el gate; PO/PM conservan el segundo
    plano. El rol se reusa del que ya distingue `question` (worktree dev o
    AGENT_RELAY_BUZON): sin segundo criterio. sleep-loop/sleep-umbral no
    cambian."""

    HOOK = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
            "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out={};for(const command of JSON.parse(process.argv[2])){"
            "try{const e={tool:'shell',input:{command}};await before(e);"
            "out[command]=[e.input.background===true,('timeout' in e.input?e.input.timeout:null)];}"
            "catch(err){const m=(err.message||'').match(/bloqueado: ([a-z-]+)/);out[command]=['bloqueado:'+(m?m[1]:'?')];}}"
            "console.log(JSON.stringify(out));")

    def _env(self, **extra):
        env = {k: v for k, v in os.environ.items()
               if k not in ("SCRUM_GESTION", "GESTION", "AGENT_RELAY_BUZON")}
        env.update(extra)
        return env

    def _dev(self, temp, umbrales=None):
        wt = os.path.join(temp, "wt")
        os.makedirs(wt)
        gitdir = os.path.join(temp, "gitdir-wt")
        os.makedirs(gitdir)
        gestion = os.path.join(temp, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(os.path.join(wt, ".git"), "w") as f:
            f.write(f"gitdir: {gitdir}\n")
        with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
            json.dump({"id": "ESPERA-SIN-TURNOS", "directory": wt, "project": temp,
                       "branch": "dev/ESPERA-SIN-TURNOS", "gestion": gestion}, f)
        if umbrales is not None:
            with open(os.path.join(gestion, "umbrales.json"), "w") as f:
                json.dump(umbrales, f)
        return wt, inbox

    def _pm(self, temp, umbrales=None):
        project = os.path.join(temp, "principal")
        os.makedirs(project)
        gestion = os.path.join(temp, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(os.path.join(project, ".scrum.toml"), "w") as f:
            f.write(f'[project]\ngestion = "{gestion}"\n')
        if umbrales is not None:
            with open(os.path.join(gestion, "umbrales.json"), "w") as f:
                json.dump(umbrales, f)
        return project, inbox

    def _corre(self, project, casos, env):
        out = subprocess.run(["node", "--input-type=module", "-e", self.HOOK, project,
                              json.dumps(casos)],
                             capture_output=True, text=True, timeout=30, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def test_dev_largo_en_primer_plano_con_tope_del_gate(self):
        largos = ["python3 -m unittest discover -s scripts/tests",
                  "python3 scripts/dev_worktree.py registrar-pr /g/inbox --pr 3"]
        with tempfile.TemporaryDirectory() as temp:
            wt, inbox = self._dev(temp, {"gate_tope_s": 60})
            res = self._corre(wt, largos, self._env())
            for cmd in largos:
                with self.subTest(cmd=cmd):
                    # Rojo sin el fix: background True. Con el fix: primer
                    # plano (sin background) y tope pedido (60+120 s en ms).
                    self.assertEqual(res[cmd], [False, 180000], res)
            # No se bloqueó nada: sin línea en .bloqueos.log.
            log = os.path.join(inbox, ".bloqueos.log")
            self.assertFalse(os.path.exists(log) and os.path.getsize(log) > 0)

    def test_dev_sin_umbrales_usa_el_defecto_mas_margen(self):
        with tempfile.TemporaryDirectory() as temp:
            wt, _ = self._dev(temp)
            res = self._corre(wt, ["npx tsc --noEmit"], self._env())
            self.assertEqual(res["npx tsc --noEmit"], [False, 1020000], res)

    def test_principal_mismo_comando_sigue_en_segundo_plano(self):
        largo = "python3 -m unittest discover -s scripts/tests"
        with tempfile.TemporaryDirectory() as temp:
            project, inbox = self._pm(temp, {"gate_tope_s": 60})
            # PM por buzón y PO/sesión fuera de relay: segundo plano, sin tope.
            res = self._corre(project, [largo], self._env(AGENT_RELAY_BUZON="PM-eje"))
            self.assertEqual(res[largo], [True, None], res)
            res = self._corre(project, [largo], self._env(AGENT_RELAY_BUZON="PO"))
            self.assertEqual(res[largo], [True, None], res)
            res = self._corre(project, [largo], self._env())
            self.assertEqual(res[largo], [True, None], res)

    def test_sleep_no_cambia_en_dev(self):
        with tempfile.TemporaryDirectory() as temp:
            wt, _ = self._dev(temp, {"gate_tope_s": 60})
            res = self._corre(wt, ["sleep 30", "while true; do sleep 1; done"],
                             self._env())
            self.assertEqual(res["sleep 30"], ["bloqueado:sleep-umbral"], res)
            self.assertEqual(res["while true; do sleep 1; done"], ["bloqueado:sleep-loop"], res)


class LogBloqueoEscapeTest(unittest.TestCase):
    """DREAM-F7: logBloqueo no deja `"` literales en el campo cmd (el lector
    `"([^"]*)"` no entiende `\\"`); la regla sale bien leída. firmas intacto."""

    REAL_VIEJA = ('2026-11-18T15:36:36.665Z ses_e10b44900ffe0ksUSybTH9Z5OZ "python3 -c " '
                  "import sys, unittest from unittest.mock import patch sys.path.insert(0, 'scripts') "
                  'sys.path.insert(0, \'scri" segundo-plano')
    CMD_REAL = ('python3 -c " import sys, unittest from unittest.mock import patch '
                'sys.path.insert(0, \'scripts\'); sys.path.insert(0, \'scripts/tests\')"')

    def test_linea_real_vieja_regla_mal_leida(self):
        # Rojo del ticket: writer sin escape -> la regla real (segundo-plano) se pierde.
        sid, cmd, regla = firmas._linea_bloqueo(self.REAL_VIEJA)
        self.assertEqual(sid, "ses_e10b44900ffe0ksUSybTH9Z5OZ")
        self.assertEqual(cmd, "python3 -c ")
        self.assertEqual(regla, "import")
        self.assertNotEqual(regla, "segundo-plano")

    @unittest.skipUnless(shutil.which("node"), "node no está instalado")
    @salta_en_rapido
    def test_logBloqueo_escapa_comillas_regla_bien_leida(self):
        lib = os.path.abspath(os.path.join(os.path.dirname(GUARD), "../lib/shell_guard.js"))
        script = (f"const g = await import({json.dumps(lib)});"
                  "g.logBloqueo(process.argv[1], 'ses_nueva', "
                  "JSON.parse(process.argv[2]), 'segundo-plano');")
        with tempfile.TemporaryDirectory() as root:
            out = subprocess.run(["node", "--input-type=module", "-e", script,
                                  root, json.dumps(self.CMD_REAL)],
                                 capture_output=True, text=True, timeout=30)
            self.assertEqual(out.returncode, 0, out.stderr)
            with open(os.path.join(root, ".bloqueos.log"), encoding="utf-8") as f:
                linea = f.read().strip()
        self.assertNotIn('"python3 -c "', linea)
        sid, cmd, regla = firmas._linea_bloqueo(linea)
        self.assertEqual(sid, "ses_nueva")
        self.assertEqual(regla, "segundo-plano")
        self.assertNotIn('"', cmd)
        # M-187: la `\` se conserva tal cual (sin duplicar): la clave de la
        # firma leída del log coincide con la del comando original.
        cmd_barra = "echo a\\b"
        with tempfile.TemporaryDirectory() as root:
            out = subprocess.run(["node", "--input-type=module", "-e", script,
                                  root, json.dumps(cmd_barra)],
                                 capture_output=True, text=True, timeout=30)
            self.assertEqual(out.returncode, 0, out.stderr)
            with open(os.path.join(root, ".bloqueos.log"), encoding="utf-8") as f:
                linea_barra = f.read().strip()
        _, cmd_leido, _ = firmas._linea_bloqueo(linea_barra)
        self.assertEqual(firmas.normalizar_comando(cmd_leido),
                         firmas.normalizar_comando(cmd_barra))


@salta_en_rapido
class SondeoSleepTest(unittest.TestCase):
    """2>&1 no es segundo plano: `sleep 30; cat <salida> 2>&1` sondeaba el comando que el candado ya
    había mandado a segundo plano y bloqueaba al agente igual (visto 2026-11-12)."""

    def test_redireccion_no_cuenta_como_segundo_plano(self):
        with tempfile.TemporaryDirectory() as project:
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out={};for(const command of JSON.parse(process.argv[2])){"
                    "try{await before({tool:'shell',input:{command}});out[command]=false;}"
                    "catch(e){out[command]=/sleep/.test(e.message);}}"
                    "console.log(JSON.stringify(out));")
            casos = {"sleep 30; cat ~/.local/share/opencode/shell/x/sh_1.out 2>&1 | tail": True,
                     "sleep 10 &>/dev/null; cat x": True, "sleep 10 && cat x": True,
                     "sleep 30 & echo ok": False, "sleep 3; cat x 2>&1": False}
            out = subprocess.check_output(["node", "--input-type=module", "-e", hook, project,
                                           json.dumps(list(casos))], text=True)
            self.assertEqual(json.loads(out), casos)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class EsperaVaciaTest(unittest.TestCase):
    """ESPERA-SIN-TURNOS: el turno vacío se rechaza (el aviso del runtime llega
    solo en un turno nuevo: diagnóstico en serve con `sleep 45` en segundo plano
    → synthetic completed + turno nuevo a los ~48 s)."""

    FRASE = ("termina tu turno: opencode te entrega la salida del comando "
             "en segundo plano cuando termine")

    BLOQUEA = ["true", ":", "echo esperando", "echo ok", 'echo ""', "date",
               "true; echo esperando", "date && true", "echo a; echo b; date",
               "/bin/true"]
    PASA = ['echo "$X"', "echo hola > f", "date +%s >> log",
            "make test && echo done", "echo $(date)", "ls",
            "sleep 30 & echo ok", "cat f", "echo *", "date -u",
            "while true; do echo x; done"]

    def correr(self, comandos):
        with tempfile.TemporaryDirectory() as project:
            os.makedirs(os.path.join(project, "inbox"))
            hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out={};for(const command of JSON.parse(process.argv[2])){"
                    "try{await before({tool:'shell',sessionID:'s',input:{command}});out[command]=false;}"
                    "catch(e){out[command]=e.message;}}"
                    "console.log(JSON.stringify(out));")
            out = subprocess.check_output(["node", "--input-type=module", "-e", hook, project,
                                           json.dumps(comandos)], text=True)
            log = os.path.join(project, "inbox", ".bloqueos.log")
            lineas = []
            if os.path.exists(log):
                with open(log, encoding="utf-8") as f:
                    lineas = f.read().splitlines()
            return json.loads(out), lineas

    def test_vacios_se_rechazan_con_mensaje_y_regla(self):
        out, lineas = self.correr(self.BLOQUEA)
        for cmd in self.BLOQUEA:
            self.assertIn("bloqueado: espera-vacia", out[cmd], cmd)
            self.assertIn(self.FRASE, out[cmd], cmd)
        self.assertEqual(len(lineas), len(self.BLOQUEA))
        for linea in lineas:
            _, _, regla = firmas._linea_bloqueo(linea)
            self.assertEqual(regla, "espera-vacia")

    def test_reales_expansiones_y_redirecciones_pasan(self):
        out, lineas = self.correr(self.PASA)
        for cmd in self.PASA:
            self.assertFalse(out[cmd], "%s bloqueado: %s" % (cmd, out[cmd]))
        self.assertEqual(lineas, [])

    def test_sleep_loop_y_umbral_no_cambian(self):
        out, _ = self.correr(["while true; do sleep 10; done", "sleep 30; true"])
        self.assertIn("bloqueado: sleep-loop", out["while true; do sleep 10; done"])
        self.assertIn("bloqueado: sleep-umbral", out["sleep 30; true"])


@salta_en_rapido
class ServidorPorWorktreeTest(unittest.TestCase):
    """Un worktree, un localhost: un dev dejó 4 next dev vivos en el mismo worktree (2026-11-12)."""

    def test_bloquea_segundo_servidor_en_el_mismo_worktree(self):
        with tempfile.TemporaryDirectory() as wt, tempfile.TemporaryDirectory() as otro:
            srv = subprocess.Popen(["node", "-e", "/* next dev */ require('http').createServer().listen(0,'127.0.0.1',()=>console.log('ok'))"],
                                   cwd=wt, stdout=subprocess.PIPE, text=True)
            try:
                srv.stdout.readline()
                hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                        "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                        "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                        "const out={};for(const [command,workdir] of JSON.parse(process.argv[2])){"
                        "try{await before({tool:'shell',input:{command,workdir}});out[command+'@'+workdir]=false;}"
                        "catch(e){out[command+'@'+workdir]=/servidor-duplicado/.test(e.message);}}"
                        "console.log(JSON.stringify(out));")
                casos = [(f"cd {wt} && npx next dev -p 3999", otro, True),
                         ("npm run dev", wt, True),
                         ("PORT=3999 pnpm dev &", wt, True),
                         ("npx next dev -p 3999", otro, False),
                         ("npm test", wt, False),
                         ("grep 'next dev' package.json", wt, False)]
                out = subprocess.check_output(["node", "--input-type=module", "-e", hook, otro,
                                               json.dumps([[c, w] for c, w, _ in casos])], text=True)
                self.assertEqual(json.loads(out), {f"{c}@{w}": e for c, w, e in casos})
            finally:
                srv.kill(); srv.wait()

    def test_tope_de_servidores_en_la_maquina(self):
        """18 next dev en 35 min, cada uno en otro directorio, obligaron a reiniciar (2026-11-12)."""
        g = json.dumps(os.path.abspath(GUARD))
        cuenta = lambda: int(subprocess.check_output(["node", "--input-type=module", "-e",
            f"const m=await import({g});console.log(m.nextServers().length+' '+m.TOPE_SERVIDORES)"], text=True).split()[0])
        tope = int(subprocess.check_output(["node", "--input-type=module", "-e",
            f"console.log((await import({g})).TOPE_SERVIDORES)"], text=True))
        self.assertEqual(tope, 5)
        dirs, procs = [], []
        try:
            for _ in range(max(0, tope - cuenta())):
                d = tempfile.TemporaryDirectory(); dirs.append(d)
                p = subprocess.Popen(["node", "-e", "/* next dev */ require('http').createServer().listen(0,'127.0.0.1',()=>console.log('ok'))"],
                                     cwd=d.name, stdout=subprocess.PIPE, text=True)
                procs.append(p); p.stdout.readline()
            with tempfile.TemporaryDirectory() as nuevo:
                hook = (f"const {{createGuard}}=await import({g});"
                        "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                        "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                        "const out=[];for(const command of ['npx next dev -p 3998','npm test']){"
                        "try{await before({tool:'shell',input:{command,workdir:process.argv[1]}});out.push('pasa');}"
                        "catch(e){out.push(e.message.match(/tope-servidores|detener-preview|--motivo/g).join(','));}}"
                        "console.log(JSON.stringify(out));")
                out = json.loads(subprocess.check_output(["node", "--input-type=module", "-e", hook, nuevo], text=True))
            self.assertEqual(out, ["tope-servidores,detener-preview,--motivo", "pasa"])
        finally:
            for p in procs: p.kill(); p.wait()
            for d in dirs: d.cleanup()


class SinQuestionTest(unittest.TestCase):
    """SIN-QUESTION (2026-11-20): devs y PMs no usan `question`; preguntan por buzón.

    El rol sale de la identidad que no depende del registro de PM
    (candado `test_no_hay_interruptor`): worktree dev o AGENT_RELAY_BUZON,
    nunca del título. PO y sesiones fuera de relay pasan."""

    HOOK = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
            "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out=[];for(const [tool,sid] of JSON.parse(process.argv[2])){"
            "try{await before({tool,input:{},sessionID:sid});out.push('permitido');}"
            "catch(e){out.push(e.message);}}console.log(JSON.stringify(out));")

    def _env(self, **extra):
        env = {k: v for k, v in os.environ.items()
               if k not in ("SCRUM_GESTION", "GESTION", "AGENT_RELAY_BUZON")}
        env.update(extra)
        return env

    def _dev_project(self, temp):
        wt = os.path.join(temp, "wt")
        os.makedirs(os.path.join(wt, "scripts"))
        gitdir = os.path.join(temp, "gitdir-wt")
        os.makedirs(gitdir)
        with open(os.path.join(wt, ".git"), "w") as f:
            f.write(f"gitdir: {gitdir}\n")
        gestion = os.path.join(temp, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
            json.dump({"id": "SIN-QUESTION", "directory": wt, "project": temp,
                       "branch": "dev/SIN-QUESTION", "gestion": gestion}, f)
        return wt, inbox

    def _pm_project(self, temp):
        project = os.path.join(temp, "principal")
        os.makedirs(project)
        gestion = os.path.join(temp, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(os.path.join(project, ".scrum.toml"), "w") as f:
            f.write(f'[project]\ngestion = "{gestion}"\n')
        return project, inbox

    def _corre(self, project, casos, env):
        out = subprocess.run(["node", "--input-type=module", "-e", self.HOOK, project,
                              json.dumps(casos)],
                             capture_output=True, text=True, timeout=30, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def test_dev_question_bloqueado_con_buzon_y_linea_en_log(self):
        with tempfile.TemporaryDirectory() as temp:
            wt, inbox = self._dev_project(temp)
            res = self._corre(wt, [["question", "ses_dev"]], self._env())
            self.assertTrue(res[0].startswith("bloqueado: question (dev, worktree-dev)"), res)
            self.assertIn("inbox send", res[0])
            self.assertIn("--from dev-<tu ticket>", res[0])
            self.assertIn("background", res[0])
            with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
                linea = f.read().strip()
            sid, cmd, regla = firmas._linea_bloqueo(linea)
            self.assertEqual(sid, "ses_dev")
            self.assertEqual(cmd, "question")
            self.assertEqual(regla, "question")
            # el resto de las herramientas sigue pasando en el worktree
            res = self._corre(wt, [["shell", "ses_dev"]], self._env())
            self.assertEqual(res, ["permitido"])

    def test_pm_por_buzon_bloqueado_po_y_fuera_de_relay_permitidos(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox = self._pm_project(temp)
            # PM: AGENT_RELAY_BUZON propio, sin leer ningún registro
            res = self._corre(project, [["question", "ses_pm"]],
                              self._env(AGENT_RELAY_BUZON="PM-eje"))
            self.assertTrue(res[0].startswith("bloqueado: question (pm, AGENT_RELAY_BUZON)"), res)
            self.assertIn("--to PO --from", res[0])
            # PO (AGENT_RELAY_BUZON=PO) y sesión fuera de relay (sin buzón): pasan
            res = self._corre(project, [["question", "ses_po"]],
                              self._env(AGENT_RELAY_BUZON="PO"))
            self.assertEqual(res, ["permitido"], res)
            res = self._corre(project, [["question", "ses_x"]], self._env())
            self.assertEqual(res, ["permitido"], res)
            with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
                linea = f.read().strip()
            sid, cmd, regla = firmas._linea_bloqueo(linea)
            self.assertEqual((sid, cmd, regla), ("ses_pm", "question", "question"))

    def test_buzon_en_entorno_identifica_pm_sin_registro(self):
        with tempfile.TemporaryDirectory() as temp:
            project, _ = self._pm_project(temp)
            res = self._corre(project, [["question", "ses_nueva"]],
                              self._env(AGENT_RELAY_BUZON="PM-eje"))
            self.assertTrue(res[0].startswith("bloqueado: question (pm, AGENT_RELAY_BUZON)"), res)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class SesionRelevadaTest(unittest.TestCase):
    """SESION-RELEVADA (2026-11-20): una sesión de PM reemplazada no muta estado.

    La vieja se bloquea nombrando la vigente; la lectura, la registrada, los
    devs y las sesiones fuera de relay pasan sin cambios."""

    HOOK = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
            "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out=[];for(const [tool,sid,cmd] of JSON.parse(process.argv[2])){"
            "try{const input=tool==='write'?{path:cmd}:{command:cmd,workdir:process.argv[1]};"
            "await before({tool,input,sessionID:sid});out.push('permitido');}"
            "catch(e){out.push(e.message);}}console.log(JSON.stringify(out));")

    def _env(self, db):
        env = {k: v for k, v in os.environ.items() if k != "AGENT_RELAY_BUZON"}
        env["OPENCODE_DB"] = db
        return env

    def _pm_project(self, temp):
        project = os.path.join(temp, "principal")
        os.makedirs(project)
        gestion = os.path.join(temp, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(os.path.join(project, ".scrum.toml"), "w") as f:
            f.write(f'[project]\ngestion = "{gestion}"\n')
        registros = {"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"},
                     "PO": {"harness": "opencode", "id": "ses_PO_NEW"}}
        with open(os.path.join(inbox, ".pm-sessions.json"), "w") as f:
            json.dump(registros, f)
        for box in ("PM-ejecutable", "PO"):
            with open(os.path.join(inbox, box + ".md"), "w") as f:
                f.write("# " + box + "\n\n")
        db = os.path.join(temp, "opencode.db")
        con = sqlite3.connect(db)
        con.executescript(
            "create table session_v2 (id text primary key, parent_id text, directory text,"
            " time_archived int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        con.execute("insert into session_v2 values ('ses_NEW',null,?,null,'PM-ejecutable')",
                    (project,))
        con.execute("insert into session_v2 values ('ses_OLD',null,?,null,'PM-ejecutable (relevo)')",
                    (project,))
        con.execute("insert into session_v2 values ('ses_PO_OLD',null,?,null,'PO')", (project,))
        tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {inbox} PM-ejecutable"}},
                "content": [{"type": "text", "text": "ok"}]}
        con.execute("insert into session_message values ('ses_OLD','assistant',1,?)",
                    (json.dumps({"content": [tool]}),))
        tool_po = {"type": "tool", "state": {"input": {"command": f"inbox.py read {inbox} PO"}},
                   "content": [{"type": "text", "text": "ok"}]}
        con.execute("insert into session_message values ('ses_PO_OLD','assistant',1,?)",
                    (json.dumps({"content": [tool_po]}),))
        con.commit()
        con.close()
        return project, inbox, db

    def _dev_project(self, temp):
        wt = os.path.join(temp, "wt")
        os.makedirs(os.path.join(wt, "scripts"))
        gitdir = os.path.join(temp, "gitdir-wt")
        os.makedirs(gitdir)
        gestion = os.path.join(temp, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(os.path.join(wt, ".git"), "w") as f:
            f.write(f"gitdir: {gitdir}\n")
        with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
            json.dump({"id": "SESION-RELEVADA", "directory": wt, "project": temp,
                       "branch": "dev/SESION-RELEVADA", "gestion": gestion}, f)
        db = os.path.join(temp, "opencode.db")
        con = sqlite3.connect(db)
        con.executescript(
            "create table session_v2 (id text primary key, parent_id text, directory text,"
            " time_archived int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        # trampa: si el guard consultara, este dev pasaría por relevado
        con.execute("insert into session_v2 values ('ses_DEV',null,?,null,'PM-ejecutable')", (wt,))
        con.commit()
        con.close()
        return wt, inbox, db

    def _corre(self, project, casos, env):
        out = subprocess.run(["node", "--input-type=module", "-e", self.HOOK, project,
                              json.dumps(casos)],
                             capture_output=True, text=True, timeout=120, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def _linea_relevada(self, inbox):
        with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
            lineas = [l for l in f.read().strip().split("\n") if " sesion-relevada " in l]
        self.assertEqual(len(lineas), 1, lineas)
        return firmas._linea_bloqueo(lineas[0])

    def _sin_relevada(self, inbox):
        log = os.path.join(inbox, ".bloqueos.log")
        if not os.path.exists(log):
            return
        with open(log, encoding="utf-8") as f:
            self.assertNotIn("sesion-relevada", f.read())

    def test_vieja_cerrar_bloqueado_vigente_en_mensaje_y_log(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox, db = self._pm_project(temp)
            cmd = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                   "--pedido SESION-RELEVADA --integrado abc123")
            res = self._corre(project, [["shell", "ses_OLD", cmd]], self._env(db))
            self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
            self.assertIn("ses_NEW", res[0])
            self.assertIn("Cierra esta sesión", res[0])
            self.assertIn("inbox.py read", res[0])
            sid, logged, regla = self._linea_relevada(inbox)
            self.assertEqual(sid, "ses_OLD")
            self.assertTrue(logged.startswith("python3 scripts/dev_worktree.py cerrar"), logged)
            self.assertEqual(regla, "sesion-relevada")

    def test_vieja_lectura_permitida_y_registrada_tambien(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox, db = self._pm_project(temp)
            read = f"python3 scripts/inbox.py read {inbox} PM-ejecutable"
            cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                      "--pedido SESION-RELEVADA --integrado abc123")
            res = self._corre(project, [["shell", "ses_OLD", read],
                                        ["shell", "ses_NEW", cerrar]], self._env(db))
            self.assertEqual(res, ["permitido", "permitido"], res)

    def test_vieja_muta_por_varias_vias_bloqueado_ayuda_pasa(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox, db = self._pm_project(temp)
            send = f"python3 scripts/inbox.py send {inbox} --to PO --from x \"hola\""
            rele = f"python3 scripts/relay.py inbox send {inbox} --to PO --from x \"hola\""
            push = "git push origin otra-rama"
            cerrar_help = f"python3 scripts/dev_worktree.py cerrar {inbox} --help"
            res = self._corre(project, [["shell", "ses_OLD", send],
                                        ["shell", "ses_OLD", rele],
                                        ["shell", "ses_OLD", push],
                                        ["shell", "ses_OLD", cerrar_help]], self._env(db))
            self.assertTrue(res[0].startswith("bloqueado: sesion-relevada"), res)
            self.assertTrue(res[1].startswith("bloqueado: sesion-relevada"), res)
            self.assertTrue(res[2].startswith("bloqueado: sesion-relevada"), res)
            self.assertEqual(res[3], "permitido", res)

    def test_po_viejo_bloqueado_y_escritura_en_gestion_tambien(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox, db = self._pm_project(temp)
            send = f"python3 scripts/inbox.py send {inbox} --to PM-ejecutable --from PO \"x\""
            ruta = os.path.join(os.path.dirname(inbox), "epic-ejecutable", "STATUS.md")
            res = self._corre(project, [["shell", "ses_PO_OLD", send],
                                        ["write", "ses_OLD", ruta]], self._env(db))
            self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PO)"), res)
            self.assertIn("ses_PO_NEW", res[0])
            self.assertTrue(res[1].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)

    def test_dev_y_fuera_de_relay_sin_cambios(self):
        with tempfile.TemporaryDirectory() as temp:
            wt, inbox, db = self._dev_project(temp)
            cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                      "--pedido SESION-RELEVADA --integrado abc123")
            ruta = os.path.join(os.path.dirname(inbox), "epic-ejecutable", "STATUS.md")
            # la trampa del fixture (título PM-ejecutable, otro vigente) no bloquea al dev:
            # su worktree lo exime antes de consultar
            res = self._corre(wt, [["shell", "ses_DEV", cerrar],
                                   ["write", "ses_DEV", ruta]], self._env(db))
            self.assertEqual(res, ["permitido", "permitido"], res)
            # `cerrar` es lento y deja su línea `segundo-plano`, pero nada de esta regla
            self._sin_relevada(inbox)
        with tempfile.TemporaryDirectory() as temp:
            project, inbox, db = self._pm_project(temp)
            send = f"python3 scripts/inbox.py send {inbox} --to PO --from x \"hola\""
            res = self._corre(project, [["shell", "ses_X", send],
                                        ["shell", "ses_X", "git push origin x"]], self._env(db))
            self.assertEqual(res, ["permitido", "permitido"], res)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class PublicarSoloDuenoTest(unittest.TestCase):
    """DIST-PUBLICAR-R2/R3: solo el dueño publica. `relay publicar` /
    `publicar.py` / `gh release create` se bloquean en sesiones dev, PM y
    PO con buzón; la sesión fuera de relay (dueño) pasa. Antes solo estaba en
    el docstring de publicar.py."""

    HOOK = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
            "let before;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out=[];for(const c of JSON.parse(process.argv[2])){try{await before({tool:'shell',"
            "input:{command:c}});out.push('permitido');}catch(e){out.push(e.message);}}console.log(JSON.stringify(out));")

    def _env(self, **extra):
        env = {k: v for k, v in os.environ.items()
               if k not in ("SCRUM_GESTION", "GESTION", "AGENT_RELAY_BUZON")}
        env.update(extra)
        return env

    def _dev(self, temp):
        wt = os.path.join(temp, "wt")
        os.makedirs(os.path.join(wt, "scripts"))
        gitdir = os.path.join(temp, "gitdir-wt")
        os.makedirs(gitdir)
        with open(os.path.join(wt, ".git"), "w") as f:
            f.write(f"gitdir: {gitdir}\n")
        gestion = os.path.join(temp, "gestion")
        os.makedirs(os.path.join(gestion, "inbox"))
        with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
            json.dump({"id": "DIST-PUBLICAR-R2", "directory": wt, "project": temp,
                       "branch": "dev/DIST-PUBLICAR-R2", "gestion": gestion}, f)
        return wt, os.path.join(gestion, "inbox")

    def _pm(self, temp):
        project = os.path.join(temp, "principal")
        os.makedirs(project)
        gestion = os.path.join(temp, "gestion")
        os.makedirs(os.path.join(gestion, "inbox"))
        with open(os.path.join(project, ".scrum.toml"), "w") as f:
            f.write(f'[project]\ngestion = "{gestion}"\n')
        return project, os.path.join(gestion, "inbox")

    def _corre(self, project, casos, env):
        out = subprocess.run(["node", "--input-type=module", "-e", self.HOOK, project,
                              json.dumps(casos)],
                             capture_output=True, text=True, timeout=30, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def test_dev_bloquea_publicar_y_permite_lectura(self):
        with tempfile.TemporaryDirectory() as temp:
            wt, inbox = self._dev(temp)
            bloqueados = [
                "relay publicar --releases mcalza96/agent-relay-releases",
                "python3 scripts/relay.py publicar --releases x/y",
                "python scripts/publicar.py --repo /tmp/r",
                "GH_TOKEN=x gh release create v1 --repo x/y",
            ]
            res = self._corre(wt, bloqueados, self._env())
            for cmd, r in zip(bloqueados, res):
                with self.subTest(cmd=cmd):
                    self.assertTrue(r.startswith("bloqueado: publicar-solo-dueno"), r)
                    self.assertIn("dev", r)
            permitidos = [
                "gh release view v1 --repo x/y",
                # ESPERA-SIN-TURNOS: el echo literal ya es espera-vacia; la mención
                # que no publica se prueba con printf (sigue permitido).
                "printf 'relay publicar --releases x/y'",
                "relay dev_worktree entregar /g/inbox --pedido x",
            ]
            res = self._corre(wt, permitidos, self._env())
            self.assertEqual(res, ["permitido"] * len(permitidos), res)
            with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
                reglas = [firmas._linea_bloqueo(linea)[2]
                          for linea in f.read().strip().split("\n")]
            self.assertEqual(reglas, ["publicar-solo-dueno"] * len(bloqueados), reglas)

    def test_pm_y_po_bloquean_dueno_pasa(self):
        with tempfile.TemporaryDirectory() as temp:
            project, inbox = self._pm(temp)
            res = self._corre(project, ["relay publicar --releases x/y"],
                              self._env(AGENT_RELAY_BUZON="PM-eje"))
            self.assertTrue(res[0].startswith("bloqueado: publicar-solo-dueno"), res)
            self.assertIn("pm", res[0])
            # DIST-PUBLICAR-R3: el PO con buzón también queda bloqueado.
            res = self._corre(project, ["relay publicar --releases x/y"],
                              self._env(AGENT_RELAY_BUZON="PO"))
            self.assertTrue(res[0].startswith("bloqueado: publicar-solo-dueno"), res)
            self.assertIn("po", res[0])
            self.assertIn("AGENT_RELAY_BUZON", res[0])
            # Sesión fuera de relay (dueño, sin buzón): pasa.
            res = self._corre(project, ["python3 scripts/publicar.py --repo /tmp/r"],
                              self._env())
            self.assertEqual(res, ["permitido"], res)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
class KillPropioSegundoPlanoTest(unittest.TestCase):
    """SEGUNDO-PLANO-HUECO inverso (2026-11-20), devolución 2 (M-337): un
    `registrar-pr` que el guard mandó a segundo plano ya no desciende de la
    sesión, así que kill-ajeno la bloqueaba aunque fuera propio. El
    after-hook registra el PID de los metadatos del lanzador
    (result.metadata.pid, que pone el runtime) como lanzado por esa sesión:
    el texto de salida nunca es evidencia (puede venir del proceso). Sin
    metadata.pid no se registra nada (fail-closed)."""

    def _corre(self, project, body):
        hook = (f"const {{createGuard}}=await import({json.dumps(os.path.abspath(GUARD))});"
                "let before,after;await createGuard(process.argv[1]).setup({location:{directory:process.argv[1]},"
                "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;if(name==='execute.after')after=fn;}}});"
                "const{spawn}=await import('node:child_process');"
                + body)
        out = subprocess.run(["node", "--input-type=module", "-e", hook, project],
                             capture_output=True, text=True, timeout=30)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def test_propia_detiene_su_registrar_pr_y_ajena_no(self):
        with tempfile.TemporaryDirectory() as project:
            res = self._corre(project,
                    "const p=spawn('sleep',['60']);"
                    "const cmd='python3 scripts/dev_worktree.py registrar-pr /g/inbox --linea x --pr 1 --sha abc';"
                    "await after({tool:'shell',input:{command:cmd,background:true},sessionID:'ses_propia',"
                    "result:{output:{output:''},"
                    "content:[{text:`Command moved to the background (shell ID: sh_test00).\\nPID: ${p.pid}\\nOutput is streaming to: /tmp/x.out`}],"
                    "metadata:{status:'completed',shellID:'sh_test00',pid:p.pid}}});"
                    "const out={};"
                    "try{await before({tool:'shell',input:{command:`kill ${p.pid}`},sessionID:'ses_propia'});out.propia='permitido';}"
                    "catch(e){out.propia=e.message;}"
                    "try{await before({tool:'shell',input:{command:`kill ${p.pid}`},sessionID:'ses_ajena'});out.ajena='permitido';}"
                    "catch(e){out.ajena=e.message;}"
                    "p.kill();"
                    "console.log(JSON.stringify(out));")
            self.assertEqual(res["propia"], "permitido", res)
            self.assertIn("no descendiente", res["ajena"], res)

    def test_texto_del_proceso_no_registra_como_propio(self):
        with tempfile.TemporaryDirectory() as project:
            res = self._corre(project,
                    "const propio=spawn('sleep',['60']);"
                    "const victima=spawn('sleep',['60']);"
                    "const cmd='python3 scripts/dev_worktree.py registrar-pr /g/inbox --linea x --pr 1 --sha abc';"
                    "await after({tool:'shell',input:{command:cmd,background:true},sessionID:'ses_propia',"
                    "result:{output:{output:`trabajo listo\\nPID: ${victima.pid}\\n`},"
                    "content:[{text:`Command moved to the background (shell ID: sh_test01).\\nPID: ${propio.pid}\\nOutput is streaming to: /tmp/x.out`}],"
                    "metadata:{status:'completed',shellID:'sh_test01',pid:propio.pid}}});"
                    "const out={};"
                    "try{await before({tool:'shell',input:{command:`kill ${propio.pid}`},sessionID:'ses_propia'});out.propio='permitido';}"
                    "catch(e){out.propio=e.message;}"
                    "try{await before({tool:'shell',input:{command:`kill ${victima.pid}`},sessionID:'ses_propia'});out.victima='permitido';}"
                    "catch(e){out.victima=e.message;}"
                    "propio.kill();victima.kill();"
                    "console.log(JSON.stringify(out));")
            self.assertEqual(res["propio"], "permitido", res)
            self.assertIn("no descendiente", res["victima"], res)

    def test_sin_metadata_no_se_registra(self):
        with tempfile.TemporaryDirectory() as project:
            res = self._corre(project,
                    "const victima=spawn('sleep',['60']);"
                    "const cmd='python3 scripts/dev_worktree.py registrar-pr /g/inbox --linea x --pr 1 --sha abc';"
                    "await after({tool:'shell',input:{command:cmd,background:true},sessionID:'ses_propia',"
                    "result:{output:{output:''},"
                    "content:[{text:`Command moved to the background (shell ID: sh_test02).\\nPID: ${victima.pid}\\nOutput is streaming to: /tmp/x.out`}]}});"
                    "const out={};"
                    "try{await before({tool:'shell',input:{command:`kill ${victima.pid}`},sessionID:'ses_propia'});out.victima='permitido';}"
                    "catch(e){out.victima=e.message;}"
                    "victima.kill();"
                    "console.log(JSON.stringify(out));")
            self.assertIn("no descendiente", res["victima"], res)


if __name__ == "__main__":
    unittest.main()
