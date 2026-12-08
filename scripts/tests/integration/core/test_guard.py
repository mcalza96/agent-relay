"""Candado de guard.js: git que pisa trabajo ajeno se bloquea en el checkout principal y se
permite en un worktree propio. Corre la función pura isGitBlocked con node (sin opencode).

Ritmo (TESTS-DEUDA-GUARD R2): un proceso node por clase (setUpClass) con un lote de casos;
cada test pasa a ser asserts Python sobre resultados precomputados (microsegundos).
Solo 2 test_e2e_* reales: el cableado del guard (sesión relevada: hook→relay.py→sqlite→log)
y el cableado de segundo plano. El resto (servidores con fixture compartido, git puro
con fixture git compartido) va al lote por clase. Sin sleep real ni git init por test:
fixtures por clase.
"""
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import unittest
import concurrent.futures as _futuros

# r3: el descubrimiento por ruta mete `scripts/tests/integration/core` en
# sys.path y deja los paquetes de tests `core`/`dist` en sys.modules, tapando
# los de produccion que `install` reexporta; ademas `scripts/tests` no esta en
# el path. La cabecera ya no toca sys.path ni sys.modules a nivel de modulo:
# un helper quita SOLO las entradas de paquetes de tests y carga
# `worktree_fixture` por ruta (su cabecera pone `scripts/tests` y `scripts`
# en el path, igual que bajo `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist"):
        _mod = sys.modules.get(_nombre)
        _archivo = getattr(_mod, "__file__", "") or ""
        if "/tests/integration/" in _archivo.replace(os.sep, "/"):
            sys.modules.pop(_nombre, None)
    for _ruta in list(sys.path):
        _norm = _ruta.replace(os.sep, "/")
        if "/tests/integration" in _norm or "/tests/unit" in _norm:
            sys.path.remove(_ruta)
    if "worktree_fixture" in sys.modules:
        return
    _raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    _spec = importlib.util.spec_from_file_location(
        "worktree_fixture", os.path.join(_raiz, "worktree_fixture.py"))
    _modulo = importlib.util.module_from_spec(_spec)
    sys.modules["worktree_fixture"] = _modulo
    _spec.loader.exec_module(_modulo)


_preparar_imports()

from integracion import integracion, salta_en_rapido
from worktree_fixture import lento
import tempfile

GUARD = os.path.join(os.path.dirname(__file__), "../../../../adapters/opencode/guard.js")
REGLAS = os.path.join(os.path.dirname(__file__), "../../../../adapters/lib/reglas_shell.js")

import core.signatures as firmas
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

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
    ("git commit --only a.py -m \"--amend\" --amend", "/main", True, "git-commit-todo"),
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


def _node_lote(script, payload, timeout=120):
    """Un proceso node para un lote de casos: devuelve el JSON que imprime el script."""
    out = subprocess.run(["node", "--input-type=module", "-e", script, json.dumps(payload)],
                         capture_output=True, text=True, timeout=timeout)
    assert out.returncode == 0, out.stderr
    return json.loads(out.stdout)


def _git(cwd, *args):
    return subprocess.check_output(["git", "-C", cwd, *args], text=True).strip()


def _git_init_commit(project, branch="main"):
    subprocess.run(["git", "init", "-qb", branch, project], check=True)
    _git(project, "-c", "user.name=Test", "-c", "user.email=test@example.test",
         "commit", "--allow-empty", "-qm", "base")


# R3 (TESTS-DEUDA-GUARD): los segundos se van en setUpClass, no en los tests.
# Medido: cada `before()` con comando bloquable por relevada invoca
# `relay.py` en python (arranque + 7 git de skill_al_dia por llamada) y cada
# lote node suma su arranque y sus hijos (git/ps/lsof). Los casos, el
# cableado y los esperados no cambian: el mismo trabajo se hace una vez por
# clase, pero en paralelo en setUpModule; cada setUpClass posterior solo
# restaura lo ya calculado (microsegundos).
_DIR_SIN_SKILL = None
_SKILL_PREVIA = None
_FOTOS = {}


def _corre_puesta(cls):
    cls.setUpClass()
    _FOTOS[cls.__name__] = {k: v for k, v in vars(cls).items() if k != "setUpClass"}


def _congela(cls):
    foto = _FOTOS[cls.__name__]

    def _restaura(c):
        for k, v in foto.items():
            setattr(c, k, v)

    cls.setUpClass = classmethod(_restaura)


def setUpModule():
    """Precalcula los lotes de todas las clases en paralelo (el mismo código
    de cada setUpClass, intacto) y deja cada setUpClass como restauración
    instantánea de lo ya calculado."""
    global _DIR_SIN_SKILL, _SKILL_PREVIA
    # relay.py verifica la skill instalada en CADA llamada (7 git locales);
    # para estas pruebas la respuesta es siempre "al día, sin ruido": se
    # apunta a un dir que no es clon y el chequeo best-effort se abstiene,
    # con la misma salida.
    _DIR_SIN_SKILL = tempfile.mkdtemp(prefix="sin-skill-")
    _SKILL_PREVIA = os.environ.get("SCRUM_SKILL")
    os.environ["SCRUM_SKILL"] = _DIR_SIN_SKILL
    clases = (MergearSoloPoTest, GuardGitTest, SegundoPlanoTest, SondeoSleepTest,
              EsperaVaciaTest, ServidorPorWorktreeTest, SinQuestionTest,
              SesionRelevadaTest, PublicarSoloDuenoTest, KillPropioSegundoPlanoTest)
    hechas = []
    try:
        # R3: el ancho limita la tormenta de subprocesos (node/python/git) que
        # bajo carga convierte el paralelismo en contención; 6 rinde mejor que
        # 10 tanto a carga media como alta (medido por worker en R3).
        ex = _futuros.ThreadPoolExecutor(max_workers=6)
        pendientes = {ex.submit(_corre_puesta, c): c for c in clases}
        # Anti-cuelgue: si un lote se cuelga bajo carga, fallar ruidoso
        # antes que el harness mate el proceso (visto: 175 s SIGTERM).
        hechas_fut = set()
        try:
            for f in _futuros.as_completed(pendientes, timeout=120):
                f.result()
                hechas.append(pendientes[f])
                hechas_fut.add(f)
        finally:
            ex.shutdown(wait=False, cancel_futures=True)
        if len(hechas) != len(clases):
            faltan = sorted(c.__name__ for f, c in pendientes.items() if f not in hechas_fut)
            raise TimeoutError("setUpModule: plazo 120 s excedido, faltan: %s" % faltan)
    except BaseException:
        for c in hechas:
            try:
                c.tearDownClass()
            except Exception:
                pass
        if _SKILL_PREVIA is None:
            os.environ.pop("SCRUM_SKILL", None)
        else:
            os.environ["SCRUM_SKILL"] = _SKILL_PREVIA
        shutil.rmtree(_DIR_SIN_SKILL, ignore_errors=True)
        raise
    for c in clases:
        _congela(c)


def tearDownModule():
    global _DIR_SIN_SKILL, _SKILL_PREVIA
    if _SKILL_PREVIA is None:
        os.environ.pop("SCRUM_SKILL", None)
    else:
        os.environ["SCRUM_SKILL"] = _SKILL_PREVIA
    if _DIR_SIN_SKILL is not None:
        shutil.rmtree(_DIR_SIN_SKILL, ignore_errors=True)
    _FOTOS.clear()


@integracion
@lento('node real en setUpClass: lote de mergear-solo-po')
class MergearSoloPoTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="mergear-")
        tmp = cls._tmp.name
        lib = os.path.abspath(os.path.join(os.path.dirname(GUARD), "../lib/shell_guard.js"))
        script = (f"const g = await import({json.dumps(lib)});"
                  "const out=[]; for (const [env, dir] of JSON.parse(process.argv[1])) {"
                  "process.env.AGENT_RELAY_BUZON=env;"
                  "try { g.enforceMergearSoloPo('/tmp/no-write', {tool:'shell',sessionID:'s',"
                  "input:{command:'python3 scripts/dev_worktree.py mergear /g --pr 1'}}, dir); out.push('pasa'); }"
                  "catch(e) { out.push(e.message.split('.')[0]); }}"
                  # HARNESS-DEV-CONFIG: same node process, harness-dev rule.
                  f"const h = await import({json.dumps(lib.replace('shell_guard.js', 'regla_harness_dev.js'))});"
                  "process.env.AGENT_RELAY_BUZON='PM-x'; const dir=process.argv[2]; out.push(h.harnessDev(dir));"
                  "for (const c of JSON.parse(process.argv[3])) { try { h.enforceHarnessDev('/tmp/no-write',"
                  "{tool:'shell',sessionID:'s',input:{command:c}}, dir); out.push('pasa'); }"
                  "catch(e) { out.push(e.message.split(' (')[0]); }} console.log(JSON.stringify(out));")
        dev = os.path.join(tmp, "dev")
        gitdir = os.path.join(tmp, "gitdir")
        os.mkdir(dev)
        os.mkdir(gitdir)
        Path(dev, ".git").write_text(f"gitdir: {gitdir}\n")
        Path(gitdir, "scrum-dev.json").write_text("{}")
        casos = [("PM-tests", "/main"), ("", dev), ("PO", "/main")]
        proyecto = os.path.join(tmp, "proyecto")
        os.makedirs(os.path.join(proyecto, ".agent-relay"))
        Path(proyecto, ".agent-relay", "proyecto.toml").write_text(
            '[roles.pm]\nharness = "codex"\n\n[roles.dev]\nharness = "opencode"\n')
        lanzar = "relay inbox lanzar /g --pm PM-x --ticket T --prompt p"
        harness = [lanzar + " --harness claude", lanzar + " --harness=opencode", lanzar,
                   "echo --harness claude"]
        resultado = subprocess.check_output(["node", "--input-type=module", "-e", script,
                                             json.dumps(casos), proyecto, json.dumps(harness)],
                                            text=True, timeout=60)
        lote = json.loads(resultado)
        cls.lote, cls.harness = lote[:len(casos)], lote[len(casos):]

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_mergear_se_bloquea_para_dev_y_pm_y_pasa_para_po(self):
        self.assertEqual(self.lote, ["bloqueado: mergear-solo-po (pm, AGENT_RELAY_BUZON)",
                                     "bloqueado: mergear-solo-po (dev, worktree-dev)",
                                     "pasa"])

    def test_lanzar_con_otro_harness_se_bloquea_fuera_del_po(self):
        self.assertEqual(self.harness, ["opencode", "bloqueado: harness-dev", "pasa", "pasa", "pasa"])


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real por clase con fixture git compartido (6 repos en paralelo)')
class GuardGitTest(unittest.TestCase):
    """Un proceso node por clase: el lote puro + el lote con fixture git compartido."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="guardgit-")
        tmp = cls._tmp.name
        # Fixture git compartido: seis construcciones independientes (repositorios
        # y dirs distintos) en paralelo; lo que sigue las lee ya construidas.
        repo_a = os.path.realpath(os.path.join(tmp, "principal"))
        managed = os.path.realpath(os.path.join(tmp, "dev administrado"))
        ordinary = os.path.realpath(os.path.join(tmp, "otro"))
        gestion_a = os.path.join(tmp, "gestion")
        repo_a2 = os.path.realpath(os.path.join(tmp, "principal-post"))
        managed2 = os.path.realpath(os.path.join(tmp, "dev administrado 2"))
        repo_b = os.path.realpath(os.path.join(tmp, "principal9"))
        managed9 = os.path.realpath(os.path.join(tmp, "dev propio"))
        gestion_b = os.path.join(tmp, "gestion9")
        repo_d = os.path.join(tmp, "app")
        gestion_d = os.path.join(tmp, "app-gestion")
        repo_c = os.path.join(tmp, "solo-init")
        proyecto_sesion = os.path.join(tmp, "$(touch marcador_inyeccion)")
        app_s, wt_s = os.path.join(tmp, "appS"), os.path.join(tmp, "wtS")

        def _bloque_a():
            # un repo con worktree administrado + uno común ...
            _git_init_commit(repo_a)
            _git(repo_a, "worktree", "add", "-qb", "dev/T-1", managed)
            _git(repo_a, "worktree", "add", "-qb", "ordinary", ordinary)
            gd = Path(Path(managed, ".git").read_text().strip()[8:])
            (gd / "scrum-dev.json").write_text(json.dumps(
                {"id": "T-1", "directory": managed, "project": repo_a,
                 "branch": "dev/T-1", "gestion": gestion_a}))

        def _bloque_a2():
            # Clon del anterior para el estado "directorio borrado por fuera de Git":
            # se muta en el fixture (no en el test) y su resultado va precomputado.
            _git_init_commit(repo_a2)
            _git(repo_a2, "worktree", "add", "-qb", "dev/T-1", managed2)
            gd2 = Path(Path(managed2, ".git").read_text().strip()[8:])
            (gd2 / "scrum-dev.json").write_text(json.dumps(
                {"id": "T-1", "directory": managed2, "project": repo_a2,
                 "branch": "dev/T-1", "gestion": gestion_a}))
            shutil.rmtree(managed2)

        def _bloque_b():
            # ... otro con entrega no integrada (descartar, no cerrar) ...
            _git_init_commit(repo_b)
            _git(repo_b, "worktree", "add", "-qb", "dev/T-9", managed9)
            subprocess.run(["git", "-C", managed9, "-c", "user.name=Test",
                            "-c", "user.email=test@example.test",
                            "commit", "--allow-empty", "-qm", "entrega"], check=True)
            gd9 = Path(Path(managed9, ".git").read_text().strip()[8:])
            (gd9 / "scrum-dev.json").write_text(json.dumps(
                {"id": "T-9", "directory": managed9, "project": repo_b,
                 "branch": "dev/T-9", "gestion": gestion_b}))

        def _bloque_d():
            # ... un par proyecto+gestion sin commits (add-todo) y un init pelado ...
            for repo in (repo_d, gestion_d):
                subprocess.run(["git", "init", "-q", repo], check=True)
            with open(str(config_local(repo_d)), "w") as f:
                f.write(f'[project]\ngestion = "{gestion_d}"\n')
            subprocess.run(["git", "init", "-q", repo_c], check=True)

        def _bloque_sesion():
            # ... y dirs de archivos para sesion-solo-po y la ruta con $(...).
            os.mkdir(proyecto_sesion)
            subprocess.run(["git", "init", "-q", proyecto_sesion], check=True)

        def _bloque_app_s():
            gitdir_s = os.path.join(app_s, ".git", "worktrees", "wtS")
            os.makedirs(gitdir_s)
            os.makedirs(os.path.join(wt_s, "scripts"))
            with open(str(config_local(app_s)), "w") as f:
                f.write('gestion = "."\nsesion = ["better-auth.session_token"]  # cookie de login\n')
            with open(os.path.join(wt_s, ".git"), "w") as f:
                f.write(f"gitdir: {gitdir_s}\n")
            with open(os.path.join(gitdir_s, "scrum-dev.json"), "w") as f:
                json.dump({"id": "x", "project": app_s, "gestion": app_s}, f)
            with open(os.path.join(wt_s, "scripts", "captura.ts"), "w") as f:
                f.write('await page.context().addCookies([{ name: "better-auth.session_token" }]);\n')
            with open(os.path.join(wt_s, "scripts", "limpio.ts"), "w") as f:
                f.write('process.env.BETTER_AUTH_SECRET ??= "secreto-de-prueba";\n')

        with _futuros.ThreadPoolExecutor(max_workers=6) as _ex:
            list(_ex.map(lambda fn: fn(), (_bloque_a, _bloque_a2, _bloque_b,
                                           _bloque_d, _bloque_sesion, _bloque_app_s)))
        cls.repo_a, cls.managed, cls.ordinary = repo_a, managed, ordinary
        cls.gestion_a = gestion_a
        cls.repo_b, cls.managed9 = repo_b, managed9
        cls.repo_c, cls.repo_d, cls.gestion_d = repo_c, repo_d, gestion_d
        cls.proyecto_sesion = proyecto_sesion
        cls.app_s, cls.wt_s = app_s, wt_s
        sha = _git(repo_a, "rev-parse", "main")

        alta = [
            ('opencode run --title "PM-nucleo" "lee tu buzón"', True),
            ('cd /tmp && /opt/bin/opencode run --title=PM-ranking x', True),
            ('opencode run --title PM-PO265 x', True),
            ("opencode api session.create --data '{\"title\":\"PM-ranking\"}'", True),
            ('opencode run --title "dev SIM-270" x', False),
            ("echo 'opencode run --title PM-ranking x'", False),
            ('python3 wake.py --pm inbox PM-ranking --repo .', False),
        ]
        S = "/Users/u/.claude/skills/scrum-kanban-agents"
        skill = [
            (f"git -C {S} reset --hard origin/main", "", True),
            (f"cd {S} && git checkout -- .", "", True),
            (f"git -C {S} clean -fd", "", True),
            (f"git -C {S} stash", "", True),
            (f"mv {S}/scripts/pm_sessions.py /tmp/x/", "", True),
            (f"rm -rf {S}/scripts/tmp", "", True),
            (f'"rm" -rf {S}/scripts/tmp', "", True),
            (f'"mv" {S}/scripts/pm_sessions.py /tmp/x/', "", True),
            (f'rm -rf "{S}/scripts/tmp"', "", True),
            (f'git -C "{S}" reset --hard origin/main', "", True),
            (f'sh -c "git -C {S} reset --hard origin/main"', "", True),
            (f'bash -c "rm -rf {S}/scripts/tmp"', "", True),
            (f'eval "rm -rf {S}/scripts/tmp"', "", True),
            (f"python3 {S}/scripts/relay.py inbox send inbox --msg \"el comando rm no aplica\"", "", False),
            (f"python3 {S}/scripts/relay.py inbox send inbox --msg \"menciona mv en el texto\"", "", False),
            ("git reset --hard origin/main", S, True),
            ("rm adapters/lib/shell_guard.js", S, True),
            (f"git -C {S} pull --ff-only", "", False),
            (f"git -C {S} fetch origin && git -C {S} status --short", "", False),
            (f"cd {S} && python3 -m unittest discover -s scripts/tests", "", False),
            (f"python3 {S}/scripts/relay.py inbox read inbox PO", "", False),
            (f"python3 {S}/scripts/relay.py inbox read inbox PO", "", False),
            ("git reset --hard origin/main", "/Users/u/.scrum-worktrees/agent-relay/x", False),
            ("rm -rf inbox && python3 " + S + "/scripts/dev_worktree.py entregar /g/inbox --pedido X --commit " + "a" * 40, "", False),
            ("rm -rf /tmp/x && echo 'skills/scrum-kanban-agents ok'", "", False),
            (f"cd {S} && git reset --hard origin/main", "", True),
            (f"rm -rf /tmp/x && rm -rf {S}/tmp", "", True),
        ]
        dolar_i = "python3 /s/scripts/relay.py inbox"
        dolar = [
            (f'{dolar_i} send inbox/ --to PO --from PM-a "[aviso] costo US$0,40"', True),
            (f'{dolar_i} reply inbox/ PM-a M-3 "[reporte] US$500 en total"', True),
            (f"cd /g && {dolar_i} send inbox/ --to PO --from PM-a costo $1", True),
            (f'{dolar_i} send inbox/ --to PO --from PM-a "a\'b $2"', True),
            (f"{dolar_i} send inbox/ --to PO --from PM-a '[aviso] costo US$0,40'", False),
            (f'{dolar_i} send inbox/ --to PO --from PM-a "[aviso] costo US\\$0,40"', False),
            (f'{dolar_i} send inbox/ --to PO --from PM-a "[aviso] commit $SHA en ${{RAMA}}"', False),
            (f'{dolar_i} read inbox/ PO && echo "$0"', False),
            (f"awk '{{print $1}}' x.txt && {dolar_i} send inbox/ --to PO --from PM-a 'ok'", False),
            (f"{dolar_i} send inbox/ --to PO --from PM-a \"$(cat <<'EOF'\nUS$0,40\nEOF\n)\"", False),
            ('echo "US$0,40"', False),
        ]
        # BUILD-COMPARTIDO: copiar el repo (clone / worktree add) se bloquea; lo demás pasa.
        copia = [
            ("git clone /Users/x/agent-relay /tmp/b", True),
            ("cd /tmp && git -C /Users/x/repo worktree add /tmp/y HEAD", True),
            ("GIT_DIR=x /usr/bin/git clone a b", True),
            ("git worktree list", False),
            ("git show main:a.py", False),
            ('echo "git clone"', False),
            ('relay inbox send x "git clone y"', False),
        ]
        barrido = [
            ("launchctl bootout gui/501/cl.jitdata.portafolio.sweep", True),
            ("cd x && launchctl unload ~/Library/LaunchAgents/a.plist", True),
            ("sudo launchctl disable gui/501/x", True),
            ("echo 'launchctl bootout x'", False),
            ("launchctl list | grep jitdata", False),
            ("launchctl bootstrap gui/501 a.plist", False),
        ]
        segmento = [
            ("git -C /Users/u/.claude/skills/scrum-kanban-agents reset --hard && echo ok", "",
             "bloqueado: skill-instalada (segmento:",
             "git -C /Users/u/.claude/skills/scrum-kanban-agents reset --hard"),
            ("rm -rf inbox && python3 /Users/u/.claude/skills/scrum-kanban-agents/scripts/dev_worktree.py entregar /g --pedido X",
             "", "pasa", None),
        ]
        sesion = [
            ("npx tsx scripts/captura.ts", wt_s, True),
            (f"cd /tmp && node {wt_s}/scripts/captura.ts", wt_s, True),
            ("node -e 'document.cookie=\"better-auth.session_token=x\"'", wt_s, True),
            ("node <<EOF\nconst c = 'better-auth.session_token'\nEOF", wt_s, True),
            ("npx tsx --test scripts/limpio.ts", wt_s, False),
            ("npx tsc --noEmit && git status", wt_s, False),
            ("npx tsx scripts/captura.ts", app_s, False),
        ]
        cierre20 = [
            (f"git worktree unlock '{managed}'", repo_a, True),
            (f"git worktree remove --force --force '{managed}'", repo_a, True),
            (f"git -C '{repo_a}' worktree remove '{managed}' --force", ordinary, True),
            (f"cd '{repo_a}' && git worktree unlock 'dev administrado'", ordinary, True),
            ("git branch -D dev/T-1", ordinary, True),
            (f"cd '{repo_a}' && git branch --delete --force dev/T-1", ordinary, True),
            ("git update-ref -d refs/heads/dev/T-1", repo_a, True),
            ("git update-ref --delete refs/heads/dev/T-1", repo_a, True),
            ("git branch -df dev/T-1", repo_a, True),
            (f"git worktree unlock '{ordinary}'", repo_a, False),
            (f"git worktree remove --force '{ordinary}'", repo_a, False),
            ("git branch -D ordinary", repo_a, False),
            ("git branch -rd origin/dev/T-1", repo_a, False),
            ("git update-ref -d refs/heads/ordinary", repo_a, False),
            ("git worktree list --porcelain", managed, False),
            ("echo 'git branch -D dev/T-1'", repo_a, False),
            ("python3 scripts/dev_worktree.py cerrar inbox --pedido T-1 --integrado HEAD", repo_a, False),
            ("python3 scripts/dev_worktree.py descartar inbox --pedido T-1 --motivo x", repo_a, False),
            ("relay dev_worktree cerrar inbox --pedido T-1 --integrado HEAD", repo_a, False),
            ("relay dev_worktree descartar inbox --pedido T-1 --motivo x", repo_a, False),
        ]
        cierre9 = [
            ("git branch -D dev/T-9", repo_b),
            ("relay dev_worktree descartar inbox --pedido T-9 --motivo x", repo_b),
        ]
        subagente = [
            ("subagent", "PM-app escribe COT-A3", "subagente-rol."),
            ("subagent", "Dev COT-D1 tablas + seed", "subagente-rol."),
            ("task", "dev one-shot LEGAL-8", "subagente-rol."),
            ("subagent", "pm verifica", "subagente-rol."),
            ("subagent", "Atacante cifras y gates", "permitido"),
            ("subagent", "relaunch PM-ui", "permitido"),
            ("subagent", "devolver por D-190", "permitido"),
            ("read", "PM-app", "permitido"),
        ]
        addtodo = [
            (f"cd '{gestion_d}' && git add -A && git commit -m x", "git-add-todo"),
            (f"git -C '{gestion_d}' commit -am x", "git-commit-todo"),
            (f"git -C '{gestion_d}' add epic/EPIC.md", "permitido"),
            (f"git -C '{gestion_d}' commit --only epic/EPIC.md -m x", "permitido"),
            ("git add -A", "git-add-todo"),
        ]
        lib_guard = os.path.abspath(os.path.join(os.path.dirname(GUARD), '../lib/shell_guard.js'))
        # R3: el lote se parte en 4 procesos node en paralelo (mismo hook real,
        # mismos casos y esperados): puro+lib-directo, y un job por setup con
        # sus befores. El merge conserva las mismas claves de `cls.lote`.
        script_puro = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            f"const lib = await import({json.dumps(lib_guard)});"
            f"const r = await import({json.dumps(os.path.abspath(REGLAS))});"
            "const P = JSON.parse(process.argv[1]);"
            "const R = {};"
            "R.reglas = P.cases.map(([c, cwd]) => r.isGitBlocked(c, cwd, (d) => d === '/main', (d) => ['/main', '/wt'].includes(d)));"
            "R.pm = P.alta.map(([c]) => lib.isDirectPmLaunch(c, 'opencode'));"
            "R.skill = P.skill.map(([c, w]) => lib.isSkillInstaladaDestructiva(c, w));"
            "R.dolar = P.dolar.map(([c]) => lib.isMensajeConDolarExpandido(c));"
            "R.barrido = P.barrido.map(([c]) => r.isLaunchctlBlocked(c));"
            "R.copia = P.copia.map(([c]) => r.isCopiaRepoBlocked(c));"
            "R.segmento = []; for (const [cmd, workdir] of P.segmento) {"
            " try { lib.enforceSkillInstalada('/tmp/no-write', {tool:'shell',sessionID:'s',input:{command:cmd,workdir}}); R.segmento.push('pasa'); }"
            " catch(e) { R.segmento.push(e.message); } }"
            "R.sesion = []; for (const [c, dir] of P.sesion) {"
            " try { lib.enforceSesionSoloPo(P.sesionRoot, {tool:'bash',input:{command:c}}, dir); R.sesion.push(false); }"
            " catch(e) { R.sesion.push(e.message.startsWith('bloqueado: sesion-solo-po')); } }"
            "R.ruta = r.sharedCheckout(P.ruta)(P.ruta);"
            "R.cierre20 = P.cierre20.map(([cmd, cwd]) => r.isGitBlocked(cmd, cwd, () => false));"
            "R.cierre9 = P.cierre9.map((cmd) => r.isGitBlocked(cmd, P.repoB, () => false));"
            "R.cierre_post = P.post.map(([cmd, cwd]) => r.isGitBlocked(cmd, cwd, () => false));"
            "console.log(JSON.stringify(R));"
        )
        script_b1 = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "const P = JSON.parse(process.argv[1]);"
            "const R = {};"
            "R.subagente = []; { let before; await g.crear(P.repoC).setup({location:{directory:P.repoC},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            " for (const [tool, d] of P.subagente) { try { await before({tool,input:{agent:'general',description:d,prompt:'x'}}); R.subagente.push('permitido'); }"
            " catch(e) { R.subagente.push(e.message.split(' ')[1]); } } }"
            "R.integrar = []; { let before; await g.crear(P.repoC).setup({location:{directory:P.repoC},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            " try { await before({tool:'shell',input:{command:'git push origin main'}}); R.integrar.push('permitido'); }"
            " catch(e) { R.integrar.push(e.message); } }"
            "console.log(JSON.stringify(R));"
        )
        script_b2 = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "const P = JSON.parse(process.argv[1]);"
            "const R = {};"
            "{ const keep = {...process.env}; delete process.env.SCRUM_GESTION; delete process.env.GESTION; delete process.env.AGENT_RELAY_BUZON;"
            " R.addtodo = []; { let before; await g.crear(P.repoD).setup({location:{directory:P.repoD},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            " for (const c of P.addtodo) { try { await before({tool:'shell',input:{command:c}}); R.addtodo.push('permitido'); }"
            " catch(e) { R.addtodo.push(e.message.split(' ')[1]); } } }"
            " R.addtodoShared = (await import(" + json.dumps(os.path.abspath(REGLAS)) + ")).sharedCheckout(P.repoD)(P.gestionD);"
            " Object.assign(process.env, keep); }"
            "console.log(JSON.stringify(R));"
        )
        script_b3 = (
            f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
            "const P = JSON.parse(process.argv[1]);"
            "const R = {};"
            "R.cierre_hook = []; { let before; await g.crear(P.repoA).setup({location:{directory:P.repoA},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "try{await before({tool:'shell',input:{command:'git branch -D dev/T-1'}});R.cierre_hook.push('permitido');}"
            "catch(e){R.cierre_hook.push(e.message);}}"
            "console.log(JSON.stringify(R));"
        )
        with _futuros.ThreadPoolExecutor(max_workers=4) as _ex:
            fut_puro = _ex.submit(_node_lote, script_puro, {
                "cases": CASES, "alta": alta, "skill": skill, "dolar": dolar,
                "barrido": barrido, "copia": copia, "segmento": segmento,
                "sesion": sesion, "sesionRoot": tmp,
                "ruta": proyecto_sesion,
                "cierre20": cierre20, "cierre9": [c for c, _ in cierre9],
                "repoB": repo_b,
                "post": [("git branch -D dev/T-1", repo_a2)]})
            fut_b1 = _ex.submit(_node_lote, script_b1,
                                {"subagente": subagente, "repoC": repo_c})
            fut_b2 = _ex.submit(_node_lote, script_b2, {
                "addtodo": [c for c, _ in addtodo], "repoD": repo_d,
                "gestionD": gestion_d})
            fut_b3 = _ex.submit(_node_lote, script_b3, {"repoA": repo_a})
            r = {}
            for _f in (fut_puro, fut_b1, fut_b2, fut_b3):
                r.update(_f.result())
        cls.lote = r
        cls.alta, cls.skill, cls.dolar = alta, skill, dolar
        cls.barrido, cls.segmento, cls.sesion = barrido, segmento, sesion
        cls.copia = copia
        cls.cierre20, cls.cierre9, cls.subagente = cierre20, cierre9, subagente
        cls.addtodo, cls.sha = addtodo, sha
        cls.rev_t1 = _git(repo_a, "rev-parse", "dev/T-1")
        cls.rev_main = _git(repo_a, "rev-parse", "main")

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_reglas_de_git(self):
        for (cmd, cwd, blocked, regla), res in zip(CASES, self.lote["reglas"]):
            with self.subTest(cmd=cmd, cwd=cwd):
                self.assertEqual(res["blocked"], blocked, res)
                if blocked:
                    self.assertEqual(res["regla"], regla)

    def test_alta_directa_de_pm_por_shell(self):
        self.assertEqual(self.lote["pm"], [blocked for _, blocked in self.alta])

    def test_skill_instalada_solo_avanza(self):
        self.assertEqual(self.lote["skill"], [b for _, _, b in self.skill])

    def test_skill_instalada_mensaje_nombra_el_segmento(self):
        for ([cmd, workdir, esperado, segmento], res) in zip(self.segmento, self.lote["segmento"]):
            with self.subTest(cmd=cmd):
                if esperado == "pasa":
                    self.assertEqual(res, "pasa")
                else:
                    self.assertIn(esperado, res)
                    self.assertIn(segmento, res)

    def test_mensaje_buzon_con_dolar_expandido(self):
        self.assertEqual(self.lote["dolar"], [b for _, b in self.dolar])

    def test_sesion_solo_po(self):
        self.assertEqual(self.lote["sesion"], [b for _, _, b in self.sesion])

    def test_ruta_git_es_dato_no_codigo_shell(self):
        self.assertFalse(os.path.exists(os.path.join(self._tmp.name, "marcador_inyeccion")))
        self.assertEqual(self.lote["ruta"], True)

    def test_cierre_manual_solo_para_worktrees_administrados(self):
        for case, result in zip(self.cierre20, self.lote["cierre20"]):
            with self.subTest(command=case[0]):
                self.assertEqual(result["blocked"], case[2], result)
                if case[2]:
                    self.assertEqual(result["regla"], "git-cierre-administrado")
                    self.assertIn("cerrar '" + os.path.join(self.gestion_a, "inbox") + "'", result["command"])
                    self.assertIn("--pedido 'T-1' --integrado " + self.sha, result["command"])
        # El hook propaga el rechazo y entrega la instrucción correcta, sin ejecutar Git.
        out = self.lote["cierre_hook"][0]
        self.assertIn("bloqueado: git-cierre-administrado", out)
        self.assertIn("El PO debe cerrar", out)
        self.assertIn("--pedido 'T-1'", out)
        # No se perdió trabajo ni se modificaron refs al inspeccionar los comandos.
        self.assertTrue(Path(self.managed).is_dir())
        self.assertEqual(self.rev_t1, self.rev_main)
        # Incluso un directorio borrado por fuera de Git conserva la protección de su rama.
        self.assertTrue(self.lote["cierre_post"][0]["blocked"])

    def test_cierre_no_integrado_nombra_descartar(self):
        bloqueado, descartar = self.lote["cierre9"]
        self.assertTrue(bloqueado["blocked"])
        self.assertIn("descartar", bloqueado.get("alternativa") or "")
        self.assertIn("--motivo", bloqueado["alternativa"])
        self.assertFalse(descartar["blocked"])

    def test_integrar_a_main_sugiere_relay_mergear(self):
        # RELAY-CLI (M-1): la instrucción usa `relay dev_worktree mergear`; el .py directo
        # no queda como vía sugerida (sin puerta lateral).
        out = self.lote["integrar"][0]
        self.assertIn("bloqueado: integrar-a-main", out)
        self.assertIn("relay", out)
        self.assertIn("dev_worktree mergear", out)
        self.assertNotIn("dev_worktree.py", out)

    def test_subagente_no_hace_de_pm_ni_de_dev(self):
        for (tool, d, esperado), res in zip(self.subagente, self.lote["subagente"]):
            with self.subTest(tool=tool, description=d):
                self.assertEqual(res, esperado)

    def test_add_todo_bloqueado_tambien_en_el_repo_de_gestion(self):
        # 2026-11-10: costos-gestion es otro repo; un `git add -A` de un PM se llevó una épica ajena.
        for (cmd, esperado), res in zip(self.addtodo, self.lote["addtodo"]):
            with self.subTest(cmd=cmd):
                self.assertEqual(res, esperado)
        # Escribir en la gestión (reportes de los devs) no se vuelve "escritura-principal".
        self.assertEqual(self.lote["addtodoShared"], False)

    def test_copia_del_repo_se_bloquea(self):
        # BUILD-COMPARTIDO (03-12): un clon en tmp recompiló todo el workspace con load 53.
        self.assertEqual(self.lote["copia"], [b for _, b in self.copia])

    def test_el_barrido_no_se_apaga(self):
        # 2026-11-05: el plan de pausa de ORDEN-5 hizo bootout del barrido y nadie vio al dueño parado.
        self.assertEqual(self.lote["barrido"], [b for _, b in self.barrido])


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real: lote e2e del hook de segundo plano')
class SegundoPlanoTest(unittest.TestCase):
    """Los comandos largos corren en segundo plano: el agente no espera bloqueado (medido 2026-11-12)."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="segundoplano-")
        project = cls._tmp.name
        skill = os.path.realpath(os.path.join(os.path.dirname(GUARD), "../.."))
        # SEGUNDO-PLANO-FP: otra copia byte-idéntica de los ayudantes + una a
        # medio modificar + una relativa bajo el workdir.
        from core.paths import fuente  # la raíz ya solo tiene relay.py
        copia = os.path.join(project, "otra-copia")
        os.makedirs(os.path.join(copia))
        # Entrada única: la copia fiel es `relay.py`; las antiguas copias de
        # `inbox.py`/`dev_worktree.py` se prueban ahora como sus subcomandos.
        shutil.copy(os.path.join(skill, "scripts", "relay.py"), os.path.join(copia, "relay.py"))
        shutil.copy(str(fuente("dev_worktree")), os.path.join(copia, "dev_worktree.py"))
        os.makedirs(os.path.join(copia, "scripts"))
        shutil.copy(os.path.join(skill, "scripts", "relay.py"),
                    os.path.join(copia, "scripts", "relay.py"))
        with open(os.path.join(copia, "scripts", "relay.py"), "a") as _fh:
            _fh.write("\n# copia a medio modificar: ya no es el ayudante\n")
        relscripts = os.path.join(project, "scripts")
        os.makedirs(relscripts)
        shutil.copy(os.path.join(skill, "scripts", "relay.py"),
                    os.path.join(relscripts, "relay.py"))
        casos = {"npx vitest run lib/a.test.ts": True, "bash scripts/verificar-commit.sh abc": True,
                 "cd x && npx tsc --noEmit 2>&1 | tail": True, "git status": False,
                 "grep vitest package.json": False, "npx tsc --version": False,
                 "cd w\n/usr/bin/time -p bash -c 'X=1 npx tsx --test lib/a.test.ts 2>&1 | tail' 2>&1 | cat": True,
                 "git -C /tmp/m push origin HEAD:main 2>&1 | tail -n 2": True,
                 "find /Users/yo -name a.md 2>/dev/null | head": True,
                 "find ~ -name a.md": True, "find lib -name '*.test.ts'": False,
                 "git -C /tmp/m status": False,
                 "./node_modules/.bin/tsx --test lib/a.test.ts 2>&1 | tail -n 30": True,
                 "find /var/folders -name x.log 2>&1 | head": True, "find / -name x": True,
                 "find /Users/yo/proyecto/lib -name x": False, "find . -name x": False,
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
                 "echo 'python3 << PY'": False,
                 "cd /tmp/w && /Users/u/.opencode/bin/opencode run --session ses_abc123 \"Tienes un encargo\" 2>&1 | tail": True,
                 "opencode run --session ses_x \"msg\"": True,
                 "opencode run --format json --title \"dev-x\" 2>&1 | head": False,
                 "opencode run --help 2>&1 | head": False,
                 "npx tsx scripts/tarea-larga.ts 2>&1 | tail -n 20": True,
                 "cd /tmp/w && npx tsx scripts/tarea-larga.ts 2>&1; echo \"EXIT:$?\"": True}
        # 2026-11-18: los ayudantes de esta skill son de segundos; los lentos siguen afuera. (igual que antes)
        casos.update({f"python3 {skill}/scripts/relay.py inbox read /g/inbox --to pm": False,
                      f"python3 {skill}/adapters/opencode/wake.py --dry-run": False,
                      f"cd /tmp/w && python3 {skill}/scripts/relay.py dev_worktree entregar /g/inbox --pedido x 2>&1 | tail": False,
                      f"python3 {skill}/scripts/relay.py dev_worktree cerrar /g/inbox --pedido x": True,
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
                      f"python3 {skill}/scripts/relay.py dev_worktree registrar-pr /g/inbox --pr 3": True,
                      f"python3 {skill}/scripts/relay.py dev_worktree mergear /g/inbox --pr 3": True,
                      "relay dev_worktree mergear /g/inbox --pr 3": True,
                      f"python3 {copia}/relay.py inbox read /g/inbox --to pm": False,
                      f"python3 {copia}/dev_worktree.py entregar /g/inbox --pedido x": False,
                      f"python3 {copia}/dev_worktree.py registrar-preview /g/inbox --pr 3 --pid 1 --puerto 2": False,
                      f"python3 {copia}/dev_worktree.py linea sincronizar --linea ejecutable /g/inbox": False,
                      f"python3 {copia}/dev_worktree.py cerrar /g/inbox --pedido x": True,
                      f"python3 {copia}/dev_worktree.py registrar-pr /g/inbox --pr 3": True,
                      f"python3 {copia}/dev_worktree.py mergear /g/inbox --pr 3": True,
                      f"python3 {copia}/scripts/relay.py inbox read /g/inbox --to pm": True,
                      "python3 scripts/relay.py inbox read /g/inbox --to pm": False,
                      "python3 /tmp/otra/scripts/relay.py inbox read /g/inbox": True})
        cls.casos = casos
        # La función pura decide lo mismo que el hook (el hook la llama cuando nada
        # anterior bloquea; estos casos no bloquean): un proceso node para todo el lote.
        script = (f"const g = await import({json.dumps(os.path.abspath(GUARD))});"
                  f"const r = await import({json.dumps(os.path.abspath(REGLAS))});"
                  "const [base, cmds] = [process.argv[1], JSON.parse(process.argv[2])];"
                  "console.log(JSON.stringify(cmds.map((c) => r.isLongCommand(c, base, 'opencode', 'opencode'))));")

        def _lote_puro():
            out = subprocess.run(["node", "--input-type=module", "-e", script, project,
                                  json.dumps(list(casos))],
                                 capture_output=True, text=True, timeout=60)
            assert out.returncode == 0, out.stderr
            return dict(zip(casos, json.loads(out.stdout)))
        # R3: el e2e también se precalcula aquí (mismo hook real, mismos
        # comandos y esperados); el test solo verifica el resultado.
        cls._e2e_tmp = tempfile.TemporaryDirectory(prefix="segundoplano-e2e-")
        hook_e2e = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                    "let before;await crear(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out={};for(const command of JSON.parse(process.argv[2])){"
                    "const e={tool:'shell',input:{command}};try{await before(e);}catch(_){}"
                    "out[command]=e.input.background===true;}"
                    "console.log(JSON.stringify(out));")
        cls.casos_e2e = {"npx tsc --noEmit 2>&1 | tail": True,
                         "git status": False,
                         "relay dev_worktree cerrar /g/inbox --pedido x": True,
                         "python3 scripts/dev_worktree.py cerrar /g/inbox --pedido x": True,
                         "git push origin main": True,
                         "printf 'relay publicar --releases x/y'": False}

        def _lote_e2e():
            return subprocess.check_output(
                ["node", "--input-type=module", "-e", hook_e2e, cls._e2e_tmp.name,
                 json.dumps(list(cls.casos_e2e))], text=True, timeout=120)

        # R3: puro y e2e corren en paralelo (mismo hook real, mismos casos).
        with _futuros.ThreadPoolExecutor(max_workers=2) as _ex:
            fut_puro = _ex.submit(_lote_puro)
            fut_e2e = _ex.submit(_lote_e2e)
            cls.lote = fut_puro.result()
            cls.lote_e2e_crudo = fut_e2e.result()

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        cls._e2e_tmp.cleanup()
        super().tearDownClass()

    def test_hook_manda_a_segundo_plano_solo_los_comandos_largos(self):
        self.assertEqual(self.lote, self.casos)

    def test_e2e_hook_segundo_plano_cableado(self):
        """El hook real cablea lo mismo: impone background, escribe segundo-plano y no
        bloquea estos comandos (pasan por relevada/python real). Tiempo aparte."""
        casos = self.casos_e2e
        out = self.lote_e2e_crudo
        self.assertEqual(json.loads(out), casos)


class LogBloqueoEscapeTest(unittest.TestCase):
    """DREAM-F7: logBloqueo no deja `"` literales en el campo cmd (el lector
    `"([^"]*)"` no entiende `\\"`); la regla sale bien leída. firmas intacto."""

    REAL_VIEJA = ('2026-11-18T15:36:36.665Z ses_e10b44900ffe0ksUSybTH9OZ5Z "python3 -c " '
                  "import sys, unittest from unittest.mock import patch sys.path.insert(0, 'scripts') "
                  'sys.path.insert(0, \'scri" segundo-plano')
    CMD_REAL = ('python3 -c " import sys, unittest from unittest.mock import patch '
                'sys.path.insert(0, \'scripts\'); sys.path.insert(0, \'scripts/tests\')"')

    def test_linea_real_vieja_regla_mal_leida(self):
        # Rojo del ticket: writer sin escape -> la regla real (segundo-plano) se pierde.
        sid, cmd, regla = firmas._linea_bloqueo(self.REAL_VIEJA)
        self.assertEqual(sid, "ses_e10b44900ffe0ksUSybTH9OZ5Z")
        self.assertEqual(cmd, "python3 -c ")
        self.assertEqual(regla, "import")
        self.assertNotEqual(regla, "segundo-plano")

    def _corre_log(self, root, cmd, barra):
        """Node del guard desde el fixture, nunca en el cuerpo del test (T1)."""
        lib = os.path.abspath(os.path.join(os.path.dirname(GUARD), "../lib/shell_guard.js"))
        script = (f"const g = await import({json.dumps(lib)});"
                  "const [root, cmd, barra] = JSON.parse(process.argv[1]);"
                  "g.logBloqueo(root, 'ses_nueva', cmd, 'segundo-plano');"
                  "g.logBloqueo(root, 'ses_nueva', barra, 'segundo-plano');"
                  "console.log('ok');")
        return subprocess.run(["node", "--input-type=module", "-e", script,
                               json.dumps([root, cmd, barra])],
                              capture_output=True, text=True, timeout=30)

    @unittest.skipUnless(shutil.which("node"), "node no está instalado")
    @salta_en_rapido
    @lento('node real: logBloqueo escribe .bloqueos.log en un temporal')
    def test_logBloqueo_escapa_comillas_regla_bien_leida(self):
        with tempfile.TemporaryDirectory() as root:
            out = self._corre_log(root, self.CMD_REAL, "echo a\\b")
            self.assertEqual(out.returncode, 0, out.stderr)
            with open(os.path.join(root, ".bloqueos.log"), encoding="utf-8") as f:
                lineas = f.read().strip().split("\n")
            self.assertEqual(len(lineas), 2)
            linea, linea_barra = lineas
        self.assertNotIn('"python3 -c "', linea)
        sid, cmd, regla = firmas._linea_bloqueo(linea)
        self.assertEqual(sid, "ses_nueva")
        self.assertEqual(regla, "segundo-plano")
        self.assertNotIn('"', cmd)
        # M-187: la `\` se conserva tal cual (sin duplicar): la clave de la
        # firma leída del log coincide con la del comando original.
        _, cmd_leido, _ = firmas._linea_bloqueo(linea_barra)
        self.assertEqual(firmas.normalizar_comando(cmd_leido),
                         firmas.normalizar_comando("echo a\\b"))


@salta_en_rapido
@lento('node real del guard: lote de sondeo de redirecciones')
class SondeoSleepTest(unittest.TestCase):
    """2>&1 no es segundo plano: `sleep 30; cat <salida> 2>&1` sondeaba el comando que el candado ya
    había mandado a segundo plano y bloqueaba al agente igual (visto 2026-11-12)."""

    CASOS = {"sleep 30; cat ~/.local/share/opencode/shell/x/sh_1.out 2>&1 | tail": True,
             "sleep 10 &>/dev/null; cat x": True, "sleep 10 && cat x": True,
             "sleep 30 & echo ok": False, "sleep 3; cat x 2>&1": False}

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="sondeo-")
        hook = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                "let before;await crear(process.argv[1]).setup({location:{directory:process.argv[1]},"
                "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                "const out={};for(const command of JSON.parse(process.argv[2])){"
                "try{await before({tool:'shell',input:{command}});out[command]=false;}"
                "catch(e){out[command]=/sleep/.test(e.message);}}"
                "console.log(JSON.stringify(out));")
        out = subprocess.check_output(["node", "--input-type=module", "-e", hook, cls._tmp.name,
                                       json.dumps(list(cls.CASOS))], text=True, timeout=60)
        cls.lote = json.loads(out)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_redireccion_no_cuenta_como_segundo_plano(self):
        self.assertEqual(self.lote, self.CASOS)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real del guard: lote de espera vacía y umbral')
class EsperaVaciaTest(unittest.TestCase):
    """ESPERA-SIN-TURNOS: el turno vacío se rechaza (el aviso del runtime llega
    solo en un turno nuevo: diagnóstico en serve con `sleep 45` en segundo plano
    → synthetic completed + turno nuevo a los ~48 s)."""

    FRASE = ("termina tu turno: el runtime te entrega la salida del comando "
             "en segundo plano cuando termine")

    BLOQUEA = ["true", ":", "echo esperando", "echo ok", 'echo ""', "date",
               "true; echo esperando", "date && true", "echo a; echo b; date",
               "/bin/true"]
    PASA = ['echo "$X"', "echo hola > f", "date +%s >> log",
            "make test && echo done", "echo $(date)", "ls",
            "sleep 30 & echo ok", "cat f", "echo *", "date -u",
            "while true; do echo x; done"]

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="esperavacia-")
        hook = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                "const grupos = JSON.parse(process.argv[1]);"
                "const R = {}; for (const [nombre, project, comandos] of grupos) {"
                "let before;await crear(project).setup({location:{directory:project},"
                "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                "const out={};for(const command of comandos){"
                "try{await before({tool:'shell',sessionID:'s',input:{command}});out[command]=false;}"
                "catch(e){out[command]=e.message;}}"
                "let lineas=[];try{const fs=await import('node:fs');"
                "lineas=fs.readFileSync(project+'/inbox/.bloqueos.log','utf8').split('\\n').filter(Boolean);}catch{}"
                "R[nombre]=[out,lineas];}"
                "console.log(JSON.stringify(R));")
        grupos = []
        for nombre, comandos in (("bloquea", cls.BLOQUEA),
                                 ("pasa", cls.PASA),
                                 ("sleep", ["while true; do sleep 10; done", "sleep 30; true"])):
            project = os.path.join(cls._tmp.name, nombre)
            os.makedirs(os.path.join(project, "inbox"))
            grupos.append([nombre, project, comandos])
        out = subprocess.run(["node", "--input-type=module", "-e", hook,
                              json.dumps(grupos)],
                             capture_output=True, text=True, timeout=60)
        assert out.returncode == 0, out.stderr
        cls.lote = json.loads(out.stdout)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_vacios_se_rechazan_con_mensaje_y_regla(self):
        out, lineas = self.lote["bloquea"]
        for cmd in self.BLOQUEA:
            self.assertIn("bloqueado: espera-vacia", out[cmd], cmd)
            self.assertIn(self.FRASE, out[cmd], cmd)
        self.assertEqual(len(lineas), len(self.BLOQUEA))
        for linea in lineas:
            _, _, regla = firmas._linea_bloqueo(linea)
            self.assertEqual(regla, "espera-vacia")

    def test_reales_expansiones_y_redirecciones_pasan(self):
        out, lineas = self.lote["pasa"]
        for cmd in self.PASA:
            self.assertFalse(out[cmd], "%s bloqueado: %s" % (cmd, out[cmd]))
        self.assertEqual(lineas, [])

    def test_sleep_loop_y_umbral_no_cambian(self):
        out, _ = self.lote["sleep"]
        self.assertIn("bloqueado: sleep-loop", out["while true; do sleep 10; done"])
        self.assertIn("bloqueado: sleep-umbral", out["sleep 30; true"])


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real con servidores por worktree del fixture')
class ServidorPorWorktreeTest(unittest.TestCase):
    """Un worktree, un localhost: un dev dejó 4 next dev vivos en el mismo worktree (2026-11-12).

    R2 (TESTS-DEUDA-GUARD): ya no son e2e sueltos; fixture compartido en
    setUpClass y un proceso node por grupo de casos con el hook real. Cada
    test son asserts Python sobre resultados precomputados, mismos casos y
    mismos esperados que antes.
    R3/M-914: el tope y el duplicado se verifican contra un doble de
    `nextServers()` (lsof/ps falsos en PATH por lote): cero servidores
    reales, misma condición, sin procesos que ensucien el tope de la máquina.
    """

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="servidor-")
        tmp = cls._tmp.name
        cls.wt = os.path.join(tmp, "wt")
        cls.otro = os.path.join(tmp, "otro")
        os.makedirs(cls.wt)
        os.makedirs(cls.otro)
        g = json.dumps(os.path.abspath(GUARD))

        # Doble de nextServers(): lsof/ps falsos que solo responden a las
        # 3 llamadas que hace nextServers() y delegan el resto a los reales.
        # Cada lote configura sus servidores vía FAKE_SERVERS="pid:port:cwd,...".
        fakebin = os.path.join(tmp, "fakebin")
        os.makedirs(fakebin)
        real_lsof = shutil.which("lsof") or "lsof"
        real_ps = shutil.which("ps") or "ps"
        with open(os.path.join(fakebin, "lsof"), "w") as f:
            f.write("#!/bin/sh\n"
                    "if printf '%s\\n' \"$@\" | grep -q iTCP; then\n"
                    "  _o=\"$IFS\"; IFS=','; for e in $FAKE_SERVERS; do\n"
                    "    pid=${e%%:*}; rest=${e#*:}; port=${rest%%:*};\n"
                    "    printf 'p%s\\nn*:%s\\n' \"$pid\" \"$port\";\n"
                    "  done; IFS=\"$_o\";\n"
                    "elif printf '%s\\n' \"$@\" | grep -q cwd; then\n"
                    "  _o=\"$IFS\"; IFS=','; for e in $FAKE_SERVERS; do\n"
                    "    pid=${e%%:*}; cwd=${e##*:};\n"
                    "    printf 'p%s\\nn%s\\n' \"$pid\" \"$cwd\";\n"
                    "  done; IFS=\"$_o\";\n"
                    "else\n  exec \"$REAL_LSOF\" \"$@\"\nfi\n")
        with open(os.path.join(fakebin, "ps"), "w") as f:
            f.write("#!/bin/sh\n"
                    "case \"$*\" in *9000[1-5]*)\n"
                    "  _o=\"$IFS\"; IFS=','; for e in $FAKE_SERVERS; do\n"
                    "    printf '%s next dev -p x\\n' \"${e%%:*}\";\n"
                    "  done; IFS=\"$_o\";;\n"
                    "  *) exec \"$REAL_PS\" \"$@\";;\nesac\n")
        os.chmod(os.path.join(fakebin, "lsof"), 0o755)
        os.chmod(os.path.join(fakebin, "ps"), 0o755)

        def _env(servidores):
            e = dict(os.environ)
            e["PATH"] = fakebin + os.pathsep + e.get("PATH", "")
            e["FAKE_SERVERS"] = ",".join("%s:%s:%s" % s for s in servidores)
            e["REAL_LSOF"] = real_lsof
            e["REAL_PS"] = real_ps
            return e

        wt_real = os.path.realpath(cls.wt)
        # Un lote por grupo de casos con el hook real (mismo cableado que antes).
        dup_hook = (f"const {{crear}}=await import({g});"
                    "let before;await crear(process.argv[1]).setup({location:{directory:process.argv[1]},"
                    "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                    "const out={};for(const [command,workdir] of JSON.parse(process.argv[2])){"
                    "try{await before({tool:'shell',input:{command,workdir}});out[command+'@'+workdir]=false;}"
                    "catch(e){out[command+'@'+workdir]=/servidor-duplicado/.test(e.message);}}"
                    "console.log(JSON.stringify(out));")
        cls.dup_casos = [(f"cd {cls.wt} && npx next dev -p 3999", cls.otro, True),
                         ("npm run dev", cls.wt, True),
                         ("PORT=3999 pnpm dev &", cls.wt, True),
                         ("npx next dev -p 3999", cls.otro, False),
                         ("npm test", cls.wt, False),
                         ("grep 'next dev' package.json", cls.wt, False)]

        def _lote_dup():
            # Doble con 1 servidor en wt: el duplicado bloquea, el resto pasa
            # (1 < TOPE, no hay tope de por medio).
            return json.loads(subprocess.check_output(
                ["node", "--input-type=module", "-e", dup_hook, cls.otro,
                 json.dumps([[c, w] for c, w, _ in cls.dup_casos])], text=True, timeout=120,
                env=_env([(90001, 3991, wt_real)])))
        tope_hook = (f"const m = await import({g});"
                     f"const r = await import({json.dumps(os.path.abspath(REGLAS))});"
                     "const tope = r.TOPE_SERVIDORES;"
                     "let before;await m.crear(process.argv[1]).setup({location:{directory:process.argv[1]},"
                     "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                     "const out=[];for(const command of ['npx next dev -p 3998','npm test']){"
                     "try{await before({tool:'shell',input:{command,workdir:process.argv[1]}});out.push('pasa');}"
                     "catch(e){out.push(e.message.match(/tope-servidores|pide al PO|el motivo/g).join(','));}}"
                     "console.log(JSON.stringify([tope, out]));")
        cls.nuevo = os.path.join(tmp, "nuevo")
        os.makedirs(cls.nuevo)

        def _lote_tope():
            # Doble con 5 servidores fuera de `nuevo`: el tope bloquea sin
            # ningún proceso real (misma condición `todos.length >= TOPE`).
            rellenos = []
            for i in range(5):
                d = os.path.join(tmp, f"relleno-{i}")
                os.makedirs(d, exist_ok=True)
                rellenos.append((90001 + i, 3991 + i, os.path.realpath(d)))
            return json.loads(subprocess.check_output(
                ["node", "--input-type=module", "-e", tope_hook, cls.nuevo], text=True, timeout=120,
                env=_env(rellenos)))

        # R3: los dos lotes leen los mismos servidores ya visibles; corren en
        # paralelo (mismo cableado, mismos casos y esperados).
        with _futuros.ThreadPoolExecutor(max_workers=2) as _ex:
            fut_dup = _ex.submit(_lote_dup)
            fut_tope = _ex.submit(_lote_tope)
            cls.lote_dup = fut_dup.result()
            cls.tope, cls.lote_tope = fut_tope.result()

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_bloquea_segundo_servidor_en_el_mismo_worktree(self):
        self.assertEqual(self.lote_dup, {f"{c}@{w}": e for c, w, e in self.dup_casos})

    def test_tope_de_servidores_en_la_maquina(self):
        """18 next dev en 35 min, cada uno en otro directorio, obligaron a reiniciar (2026-11-12)."""
        self.assertEqual(self.tope, 5)
        self.assertEqual(self.lote_tope, ["tope-servidores,pide al PO,el motivo", "pasa"])


@integracion
@lento('node real del guard: lote sin-question')
class SinQuestionTest(unittest.TestCase):
    """SIN-QUESTION (2026-11-20): devs y PMs no usan `question`; preguntan por buzón.

    El rol sale de la identidad que no depende del registro de PM
    (candado `test_no_hay_interruptor`): worktree dev o AGENT_RELAY_BUZON,
    nunca del título. PO y sesiones fuera de relay pasan."""

    HOOK = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
            "const grupos = JSON.parse(process.argv[1]);"
            "const R = {}; for (const [nombre, project, buzon, casos] of grupos) {"
            "if (buzon === null) delete process.env.AGENT_RELAY_BUZON;"
            "else process.env.AGENT_RELAY_BUZON = buzon;"
            "delete process.env.SCRUM_GESTION; delete process.env.GESTION;"
            "let before;await crear(project).setup({location:{directory:project},"
            "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
            "const out=[];for(const [tool,sid] of casos){"
            "try{await before({tool,input:{},sessionID:sid});out.push('permitido');}"
            "catch(e){out.push(e.message);}}"
            "R[nombre]=out;}"
            "console.log(JSON.stringify(R));")

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="sinquestion-")
        tmp = cls._tmp.name

        def dev_project(base):
            wt = os.path.join(base, "wt")
            os.makedirs(os.path.join(wt, "scripts"))
            gitdir = os.path.join(base, "gitdir-wt")
            os.makedirs(gitdir)
            with open(os.path.join(wt, ".git"), "w") as f:
                f.write(f"gitdir: {gitdir}\n")
            gestion = os.path.join(base, "gestion")
            inbox = os.path.join(gestion, "inbox")
            os.makedirs(inbox)
            with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
                json.dump({"id": "SIN-QUESTION", "directory": wt, "project": base,
                           "branch": "dev/SIN-QUESTION", "gestion": gestion}, f)
            return wt, inbox

        def pm_project(base):
            project = os.path.join(base, "principal")
            os.makedirs(project)
            gestion = os.path.join(base, "gestion")
            inbox = os.path.join(gestion, "inbox")
            os.makedirs(inbox)
            with open(str(config_local(project)), "w") as f:
                f.write(f'[project]\ngestion = "{gestion}"\n')
            return project, inbox

        wt_dev, inbox_dev = dev_project(os.path.join(tmp, "dev"))
        project_pm, inbox_pm = pm_project(os.path.join(tmp, "pm"))
        project_buzon, _ = pm_project(os.path.join(tmp, "buzon"))
        cls.inbox_dev, cls.inbox_pm = inbox_dev, inbox_pm
        grupos = [
            ["dev", wt_dev, None, [["question", "ses_dev"], ["shell", "ses_dev"]]],
            ["pm", project_pm, "PM-eje", [["question", "ses_pm"]]],
            ["pm_po", project_pm, "PO", [["question", "ses_po"]]],
            ["pm_fuera", project_pm, None, [["question", "ses_x"]]],
            ["buzon", project_buzon, "PM-eje", [["question", "ses_nueva"]]],
        ]
        # Los grupos pm/pm_po/pm_fuera comparten proyecto e inbox: solo el primero
        # bloquea (una línea); los otros dos pasan sin escribir.
        # R3: un proceso node por grupo, en paralelo (mismo hook, mismos casos;
        # los escritores no se pisan: cada inbox la escribe un solo grupo).
        def _un_grupo(grupo):
            out = subprocess.run(["node", "--input-type=module", "-e", cls.HOOK,
                                  json.dumps([grupo])],
                                 capture_output=True, text=True, timeout=60)
            assert out.returncode == 0, out.stderr
            return grupo[0], json.loads(out.stdout)[grupo[0]]
        with _futuros.ThreadPoolExecutor(max_workers=len(grupos)) as _ex:
            cls.lote = dict(_ex.map(_un_grupo, grupos))

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_dev_question_bloqueado_con_buzon_y_linea_en_log(self):
        res = self.lote["dev"]
        self.assertTrue(res[0].startswith("bloqueado: question (dev, worktree-dev)"), res)
        self.assertIn("inbox send", res[0])
        self.assertIn("--from dev-<tu ticket>", res[0])
        self.assertIn("background", res[0])
        with open(os.path.join(self.inbox_dev, ".bloqueos.log"), encoding="utf-8") as f:
            linea = f.read().strip()
        sid, cmd, regla = firmas._linea_bloqueo(linea)
        self.assertEqual(sid, "ses_dev")
        self.assertEqual(cmd, "question")
        self.assertEqual(regla, "question")
        # el resto de las herramientas sigue pasando en el worktree
        self.assertEqual(self.lote["dev"][1:], ["permitido"])

    def test_pm_por_buzon_bloqueado_po_y_fuera_de_relay_permitidos(self):
        res_pm = self.lote["pm"]
        self.assertTrue(res_pm[0].startswith("bloqueado: question (pm, AGENT_RELAY_BUZON)"), res_pm)
        self.assertIn("--to PO --from", res_pm[0])
        # PO (AGENT_RELAY_BUZON=PO) y sesión fuera de relay (sin buzón): pasan.
        self.assertEqual(self.lote["pm_po"], ["permitido"])
        self.assertEqual(self.lote["pm_fuera"], ["permitido"])
        with open(os.path.join(self.inbox_pm, ".bloqueos.log"), encoding="utf-8") as f:
            linea = f.read().strip()
        sid, cmd, regla = firmas._linea_bloqueo(linea)
        self.assertEqual((sid, cmd, regla), ("ses_pm", "question", "question"))

    def test_buzon_en_entorno_identifica_pm_sin_registro(self):
        res = self.lote["buzon"]
        self.assertTrue(res[0].startswith("bloqueado: question (pm, AGENT_RELAY_BUZON)"), res)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real: e2e de sesión relevada con sqlite')
class SesionRelevadaTest(unittest.TestCase):
    """SESION-RELEVADA (2026-11-20): una sesión de PM reemplazada no muta estado.

    La vieja se bloquea nombrando la vigente; la lectura, la registrada, los
    devs y las sesiones fuera de relay pasan sin cambios.

    R2: un solo proceso node en setUpClass con todos los grupos; el testigo e2e
    es test_e2e_vieja_cerrar_bloqueado_vigente_en_mensaje_y_log (cableado real
    hook→relay.py→sqlite→log); el resto son asserts sobre el mismo lote."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="sesionrelevada-")
        tmp = cls._tmp.name

        def pm_project(base):
            project = os.path.join(base, "principal")
            os.makedirs(project)
            gestion = os.path.join(base, "gestion")
            inbox = os.path.join(gestion, "inbox")
            os.makedirs(inbox)
            with open(str(config_local(project)), "w") as f:
                f.write(f'[project]\ngestion = "{gestion}"\n')
            registros = {"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"},
                         "PO": {"harness": "opencode", "id": "ses_PO_NEW"}}
            with open(os.path.join(inbox, ".pm-sessions.json"), "w") as f:
                json.dump(registros, f)
            for box in ("PM-ejecutable", "PO"):
                with open(os.path.join(inbox, box + ".md"), "w") as f:
                    f.write("# " + box + "\n\n")
            db = os.path.join(base, "opencode.db")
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

        def dev_project(base):
            wt = os.path.join(base, "wt")
            os.makedirs(os.path.join(wt, "scripts"))
            gitdir = os.path.join(base, "gitdir-wt")
            os.makedirs(gitdir)
            gestion = os.path.join(base, "gestion")
            inbox = os.path.join(gestion, "inbox")
            os.makedirs(inbox)
            with open(os.path.join(wt, ".git"), "w") as f:
                f.write(f"gitdir: {gitdir}\n")
            with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
                json.dump({"id": "SESION-RELEVADA", "directory": wt, "project": base,
                           "branch": "dev/SESION-RELEVADA", "gestion": gestion}, f)
            db = os.path.join(base, "opencode.db")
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

        fixtures = {}
        for nombre, builder in (("t1", pm_project), ("t2", pm_project), ("t3", pm_project),
                                ("t4", pm_project), ("t5dev", dev_project), ("t5fuera", pm_project)):
            project, inbox, db = builder(os.path.join(tmp, nombre))
            fixtures[nombre] = (project, inbox, db)
        cls.fixtures = fixtures
        inbox_t1 = fixtures["t1"][1]
        cerrar_t1 = (f"python3 scripts/dev_worktree.py cerrar {inbox_t1} "
                     "--pedido SESION-RELEVADA --integrado abc123")
        inbox_t2 = fixtures["t2"][1]
        read_t2 = f"python3 scripts/relay.py inbox read {inbox_t2} PM-ejecutable"
        cerrar_t2 = (f"python3 scripts/dev_worktree.py cerrar {inbox_t2} "
                     "--pedido SESION-RELEVADA --integrado abc123")
        inbox_t3 = fixtures["t3"][1]
        send_t3 = f"python3 scripts/relay.py inbox send {inbox_t3} --to PO --from x \"hola\""
        rele_t3 = f"python3 scripts/relay.py inbox send {inbox_t3} --to PO --from x \"hola\""
        push_t3 = "git push origin otra-rama"
        help_t3 = f"python3 scripts/dev_worktree.py cerrar {inbox_t3} --help"
        inbox_t4 = fixtures["t4"][1]
        send_t4 = f"python3 scripts/relay.py inbox send {inbox_t4} --to PM-ejecutable --from PO \"x\""
        ruta_t4 = os.path.join(os.path.dirname(inbox_t4), "epic-ejecutable", "STATUS.md")
        wt_t5, inbox_t5, _ = fixtures["t5dev"]
        cerrar_t5 = (f"python3 scripts/dev_worktree.py cerrar {inbox_t5} "
                     "--pedido SESION-RELEVADA --integrado abc123")
        ruta_t5 = os.path.join(os.path.dirname(inbox_t5), "epic-ejecutable", "STATUS.md")
        project_f, inbox_f, _ = fixtures["t5fuera"]
        send_f = f"python3 scripts/relay.py inbox send {inbox_f} --to PO --from x \"hola\""
        hook = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                "delete process.env.AGENT_RELAY_BUZON;"
                "const grupos = JSON.parse(process.argv[1]);"
                "const R = {}; for (const [nombre, project, db, casos] of grupos) {"
                "process.env.OPENCODE_DB = db;"
                "let before;await crear(project).setup({location:{directory:project},"
                "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                "const out=[];for(const [tool,sid,cmd] of casos){"
                "try{const input=tool==='write'?{path:cmd}:{command:cmd,workdir:project};"
                "await before({tool,input,sessionID:sid});out.push('permitido');}"
                "catch(e){out.push(e.message);}}R[nombre]=out;}"
                "console.log(JSON.stringify(R));")
        grupos = [
            ["t1", fixtures["t1"][0], fixtures["t1"][2], [["shell", "ses_OLD", cerrar_t1]]],
            ["t2", fixtures["t2"][0], fixtures["t2"][2],
             [["shell", "ses_OLD", read_t2], ["shell", "ses_NEW", cerrar_t2]]],
            ["t3", fixtures["t3"][0], fixtures["t3"][2],
             [["shell", "ses_OLD", send_t3], ["shell", "ses_OLD", rele_t3],
              ["shell", "ses_OLD", push_t3], ["shell", "ses_OLD", help_t3]]],
            ["t4", fixtures["t4"][0], fixtures["t4"][2],
             [["shell", "ses_PO_OLD", send_t4], ["write", "ses_OLD", ruta_t4]]],
            ["t5dev", wt_t5, fixtures["t5dev"][2],
             [["shell", "ses_DEV", cerrar_t5], ["write", "ses_DEV", ruta_t5]]],
            ["t5fuera", project_f, fixtures["t5fuera"][2],
             [["shell", "ses_X", send_f], ["shell", "ses_X", "git push origin x"]]],
        ]
        # R3: un proceso node por caso, en paralelo (mismo hook, mismos
        # casos y fixtures compartidas; solo cambia la concurrencia).
        trabajos = [(nombre, project, db, caso)
                    for nombre, project, db, casos in grupos for caso in casos]

        def _un_caso(trabajo):
            nombre, project, db, caso = trabajo
            out = subprocess.run(["node", "--input-type=module", "-e", hook,
                                  json.dumps([[nombre, project, db, [caso]]])],
                                 capture_output=True, text=True, timeout=60)
            assert out.returncode == 0, out.stderr
            return nombre, json.loads(out.stdout)[nombre][0]
        with _futuros.ThreadPoolExecutor(max_workers=len(trabajos)) as _ex:
            parciales = list(_ex.map(_un_caso, trabajos))
        cls.lote = {}
        for (nombre, _, _, _), (_, res) in zip(trabajos, parciales):
            cls.lote.setdefault(nombre, []).append(res)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def _linea_relevada(self, inbox):
        with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
            lineas = [l for l in f.read().strip().split("\n") if " sesion-relevada " in l]
        self.assertEqual(len(lineas), 1, lineas)
        return firmas._linea_bloqueo(lineas[0])

    # Slow-query hook: production `inbox relevada` folds the harness
    # transcript on every call (~11 s cold), which killed the 10 s guard
    # timeout on every mutating command (596/596 `sesion-relevada` lines in
    # the real log were `error-plugin` + fail-open). A PATH-first `python3`
    # that sleeps first exercises that path deterministically.
    _HOOK_LENTO = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                   "delete process.env.AGENT_RELAY_BUZON;"
                   "const [nombre, project, db, casos] = JSON.parse(process.argv[1]);"
                   "process.env.OPENCODE_DB = db;"
                   "let before;await crear(project).setup({location:{directory:project},"
                   "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                   "const out=[];for(const [tool,sid,cmd] of casos){"
                   "try{const input=tool==='write'?{path:cmd}:{command:cmd,workdir:project};"
                   "await before({tool,input,sessionID:sid});out.push('permitido');}"
                   "catch(e){out.push(e.message);}}"
                   "console.log(JSON.stringify(out));")

    def _python3_lento(self, segundos=15):
        d = tempfile.mkdtemp(prefix="python3-lento-")
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        with open(os.path.join(d, "python3"), "w") as f:
            f.write("#!/bin/sh\nsleep %d\nexec %s \"$@\"\n" % (segundos, sys.executable))
        os.chmod(os.path.join(d, "python3"), 0o755)
        return d

    def _corre_lento(self, project, db, casos):
        env = dict(os.environ)
        env["PATH"] = self._python3_lento() + os.pathsep + env.get("PATH", "")
        env.pop("AGENT_RELAY_BUZON", None)
        out = subprocess.run(["node", "--input-type=module", "-e", self._HOOK_LENTO,
                              json.dumps(["lento", project, db, casos])],
                             capture_output=True, text=True, timeout=180, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        return json.loads(out.stdout)

    def test_replaced_session_blocked_when_query_is_slow_without_plugin_error(self):
        project, inbox, db = self.fixtures["t1"]
        cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                  "--pedido SESION-RELEVADA --integrado abc123")
        res = self._corre_lento(project, db, [["shell", "ses_OLD", cerrar]])
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
        self.assertIn("ses_NEW", res[0])
        with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
            contenido = f.read()
        self.assertIn(" sesion-relevada ", contenido)
        self.assertNotIn("error-plugin", contenido)

    def test_live_session_allowed_same_command_when_query_is_slow_without_plugin_error(self):
        project, inbox, db = self.fixtures["t2"]
        cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                  "--pedido SESION-RELEVADA --integrado abc123")
        res = self._corre_lento(project, db, [["shell", "ses_NEW", cerrar]])
        self.assertEqual(res, ["permitido"], res)
        with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
            contenido = f.read()
        self.assertNotIn("error-plugin", contenido)
        self.assertNotIn(" sesion-relevada ", contenido)

    # R2: the harness transcript is folded once per session state, not once
    # per call. A PATH-first `python3` counts each `inbox relevada` query
    # (bridge plus delegate) and then runs the real interpreter: the count
    # IS the fold count, no sleep, fully deterministic. Each run below is
    # its own node process (like production hooks), so a zero-delta second
    # call proves the cross-process on-disk cache, not an in-process memo.
    def _python3_contador(self):
        d = tempfile.mkdtemp(prefix="python3-cuenta-")
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        conteo = os.path.join(d, "conteo")
        with open(conteo, "w") as f:
            f.write("")
        # Only the transcript fold counts: the `inbox relevada` query (the
        # bridge plus its delegate to the installed skill) folds the
        # harness transcript. Other `python3` spawns from the same hook
        # (e.g. `roles.po` for the publicar rule) are unrelated. Match on
        # words, not substring: fixture paths may contain lookalike text.
        with open(os.path.join(d, "python3"), "w") as f:
            f.write("#!/bin/sh\ncase \" $* \" in *\" inbox relevada \"*) echo x >> %s;; esac\n"
                    "exec %s \"$@\"\n" % (conteo, sys.executable))
        os.chmod(os.path.join(d, "python3"), 0o755)
        return d, conteo

    def _fixture_relevada_cache(self):
        base = tempfile.mkdtemp(prefix="sesrelevo-")
        self.addCleanup(shutil.rmtree, base, ignore_errors=True)
        project = os.path.join(base, "principal")
        os.makedirs(project)
        gestion = os.path.join(base, "gestion")
        inbox = os.path.join(gestion, "inbox")
        os.makedirs(inbox)
        with open(str(config_local(project)), "w") as f:
            f.write(f'[project]\ngestion = "{gestion}"\n')
        registros = {"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"}}
        with open(os.path.join(inbox, ".pm-sessions.json"), "w") as f:
            json.dump(registros, f)
        with open(os.path.join(inbox, "PM-ejecutable.md"), "w") as f:
            f.write("# PM-ejecutable\n\n")
        db = os.path.join(base, "opencode.db")
        con = sqlite3.connect(db)
        con.executescript(
            "create table session_v2 (id text primary key, parent_id text, directory text,"
            " time_archived int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        con.execute("insert into session_v2 values ('ses_NEW',null,?,null,'PM-ejecutable')",
                    (project,))
        con.execute("insert into session_v2 values ('ses_OLD',null,?,null,'PM-ejecutable (relevo)')",
                    (project,))
        tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {inbox} PM-ejecutable"}},
                "content": [{"type": "text", "text": "ok"}]}
        con.execute("insert into session_message values ('ses_OLD','assistant',1,?)",
                    (json.dumps({"content": [tool]}),))
        con.commit()
        con.close()
        # Transcripts the guard can stat (content never read: the registered
        # harness here is opencode/sqlite; only the signature matters).
        # Layout matches the harness: $CLAUDE_PROJECTS_DIR/<dir>/<sid>.jsonl,
        # so the fixture returns the projects dir itself, not the inner dir.
        proyectos = os.path.join(base, "proyectos")
        os.makedirs(os.path.join(proyectos, "proj"))
        linea = json.dumps({"type": "user", "message": {"role": "user", "content": "hola"}}) + "\n"
        for sid in ("ses_OLD", "ses_NEW"):
            with open(os.path.join(proyectos, "proj", sid + ".jsonl"), "w") as f:
                f.write(linea)
        return project, inbox, db, proyectos

    def _corre_contando(self, project, db, casos, proyectos, bindir, conteo):
        env = dict(os.environ)
        env["PATH"] = bindir + os.pathsep + env.get("PATH", "")
        env["CLAUDE_PROJECTS_DIR"] = proyectos
        env.pop("AGENT_RELAY_BUZON", None)
        out = subprocess.run(["node", "--input-type=module", "-e", self._HOOK_LENTO,
                              json.dumps(["cache", project, db, casos])],
                             capture_output=True, text=True, timeout=180, env=env)
        self.assertEqual(out.returncode, 0, out.stderr)
        with open(conteo, encoding="utf-8") as f:
            folds = len([l for l in f.read().splitlines() if l.strip()])
        return json.loads(out.stdout), folds

    def _log_cache(self, inbox):
        with open(os.path.join(inbox, ".bloqueos.log"), encoding="utf-8") as f:
            return f.read()

    def test_second_call_folds_nothing_while_replaced_stays_blocked(self):
        project, inbox, db, proyectos = self._fixture_relevada_cache()
        bindir, conteo = self._python3_contador()
        cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                  "--pedido SESION-RELEVADA --integrado abc123")
        # Cold: folds for real and blocks the replaced session naming the new one.
        res, frios = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                          proyectos, bindir, conteo)
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
        self.assertIn("ses_NEW", res[0])
        self.assertGreaterEqual(frios, 1)
        contenido = self._log_cache(inbox)
        self.assertIn(" sesion-relevada ", contenido)
        self.assertNotIn("error-plugin", contenido)
        # Hot: same call, own node process, zero new folds, same block.
        res, calientes = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                              proyectos, bindir, conteo)
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
        self.assertIn("ses_NEW", res[0])
        self.assertEqual(calientes, frios)
        self.assertNotIn("error-plugin", self._log_cache(inbox))

    def test_transcript_growth_invalidates_cache(self):
        project, inbox, db, proyectos = self._fixture_relevada_cache()
        bindir, conteo = self._python3_contador()
        cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                  "--pedido SESION-RELEVADA --integrado abc123")
        _, base = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                       proyectos, bindir, conteo)
        _, caliente = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                           proyectos, bindir, conteo)
        self.assertEqual(caliente, base)
        # A new transcript line changes size+mtime: the next call folds again.
        with open(os.path.join(proyectos, "proj", "ses_OLD.jsonl"), "a") as f:
            f.write(json.dumps({"type": "user", "message": {"role": "user",
                               "content": "otro turno"}}) + "\n")
        res, tras_crecer = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                                proyectos, bindir, conteo)
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
        self.assertGreater(tras_crecer, caliente)
        self.assertNotIn("error-plugin", self._log_cache(inbox))

    def test_observed_registration_attempt_invalidates_cache(self):
        # The guard never reads the registry itself (test_no_hay_interruptor):
        # succession is covered by dropping the cache when a
        # registration-class command is observed. The hook only classifies
        # and queries, never executes, so the registry file is untouched
        # here: the attempt alone must force the next call to fold again.
        project, inbox, db, proyectos = self._fixture_relevada_cache()
        bindir, conteo = self._python3_contador()
        cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                  "--pedido SESION-RELEVADA --integrado abc123")
        registrar = (f"python3 scripts/relay.py inbox registrar {inbox} PM-ejecutable "
                     "--harness opencode --sesion ses_NEW")
        _, base = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                       proyectos, bindir, conteo)
        _, caliente = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                           proyectos, bindir, conteo)
        self.assertEqual(caliente, base)
        # The live session registers (allowed): the attempt drops the cache.
        res, _ = self._corre_contando(project, db, [["shell", "ses_NEW", registrar]],
                                      proyectos, bindir, conteo)
        self.assertEqual(res, ["permitido"], res)
        # The replaced session folds again and stays blocked naming the new one.
        res, tras_registro = self._corre_contando(project, db, [["shell", "ses_OLD", cerrar]],
                                                  proyectos, bindir, conteo)
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
        self.assertIn("ses_NEW", res[0])
        self.assertGreater(tras_registro, caliente)
        self.assertNotIn("error-plugin", self._log_cache(inbox))

    def test_live_session_allowed_from_cache_without_plugin_error(self):
        project, inbox, db, proyectos = self._fixture_relevada_cache()
        bindir, conteo = self._python3_contador()
        cerrar = (f"python3 scripts/dev_worktree.py cerrar {inbox} "
                  "--pedido SESION-RELEVADA --integrado abc123")
        res, frios = self._corre_contando(project, db, [["shell", "ses_NEW", cerrar]],
                                          proyectos, bindir, conteo)
        self.assertEqual(res, ["permitido"], res)
        res, calientes = self._corre_contando(project, db, [["shell", "ses_NEW", cerrar]],
                                              proyectos, bindir, conteo)
        self.assertEqual(res, ["permitido"], res)
        self.assertEqual(calientes, frios)
        contenido = self._log_cache(inbox) if os.path.exists(
            os.path.join(inbox, ".bloqueos.log")) else ""
        self.assertNotIn("error-plugin", contenido)
        self.assertNotIn(" sesion-relevada ", contenido)

    def _sin_relevada(self, inbox):
        log = os.path.join(inbox, ".bloqueos.log")
        if not os.path.exists(log):
            return
        with open(log, encoding="utf-8") as f:
            self.assertNotIn("sesion-relevada", f.read())

    def test_e2e_vieja_cerrar_bloqueado_vigente_en_mensaje_y_log(self):
        inbox = self.fixtures["t1"][1]
        res = self.lote["t1"]
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)
        self.assertIn("ses_NEW", res[0])
        self.assertIn("Cierra esta sesión", res[0])
        self.assertIn("relay inbox read", res[0])
        sid, logged, regla = self._linea_relevada(inbox)
        self.assertEqual(sid, "ses_OLD")
        self.assertTrue(logged.startswith("python3 scripts/dev_worktree.py cerrar"), logged)
        self.assertEqual(regla, "sesion-relevada")

    def test_vieja_lectura_permitida_y_registrada_tambien(self):
        res = self.lote["t2"]
        self.assertEqual(res, ["permitido", "permitido"], res)

    def test_vieja_muta_por_varias_vias_bloqueado_ayuda_pasa(self):
        res = self.lote["t3"]
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada"), res)
        self.assertTrue(res[1].startswith("bloqueado: sesion-relevada"), res)
        self.assertTrue(res[2].startswith("bloqueado: sesion-relevada"), res)
        self.assertEqual(res[3], "permitido", res)

    def test_po_viejo_bloqueado_y_escritura_en_gestion_tambien(self):
        res = self.lote["t4"]
        self.assertTrue(res[0].startswith("bloqueado: sesion-relevada (PO)"), res)
        self.assertIn("ses_PO_NEW", res[0])
        self.assertTrue(res[1].startswith("bloqueado: sesion-relevada (PM-ejecutable)"), res)

    def test_dev_y_fuera_de_relay_sin_cambios(self):
        res = self.lote["t5dev"]
        self.assertEqual(res[0], "permitido", res)
        self.assertTrue(res[1].startswith("bloqueado: status-solo-statuspy"), res)
        # `cerrar` es lento y deja su línea `segundo-plano`, pero nada de esta regla
        self._sin_relevada(self.fixtures["t5dev"][1])
        res = self.lote["t5fuera"]
        self.assertEqual(res, ["permitido", "permitido"], res)


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real del guard: lote publicar-solo-dueño')
class PublicarSoloDuenoTest(unittest.TestCase):
    """DIST-PUBLICAR-R2/R3: solo el dueño publica. `relay publicar` /
    `publicar.py` / `gh release create` se bloquean en sesiones dev, PM y
    PO con buzón; la sesión fuera de relay (dueño) pasa. Antes solo estaba en
    el docstring de publicar.py."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls._tmp = tempfile.TemporaryDirectory(prefix="publicar-")
        tmp = cls._tmp.name

        def dev(base):
            wt = os.path.join(base, "wt")
            os.makedirs(os.path.join(wt, "scripts"))
            gitdir = os.path.join(base, "gitdir-wt")
            os.makedirs(gitdir)
            with open(os.path.join(wt, ".git"), "w") as f:
                f.write(f"gitdir: {gitdir}\n")
            gestion = os.path.join(base, "gestion")
            os.makedirs(os.path.join(gestion, "inbox"))
            with open(os.path.join(gitdir, "scrum-dev.json"), "w") as f:
                json.dump({"id": "DIST-PUBLICAR-R2", "directory": wt, "project": base,
                           "branch": "dev/DIST-PUBLICAR-R2", "gestion": gestion}, f)
            return wt, os.path.join(gestion, "inbox")

        def pm(base):
            project = os.path.join(base, "principal")
            os.makedirs(project)
            gestion = os.path.join(base, "gestion")
            os.makedirs(os.path.join(gestion, "inbox"))
            with open(str(config_local(project)), "w") as f:
                f.write(f'[project]\ngestion = "{gestion}"\n')
            return project, os.path.join(gestion, "inbox")

        wt, inbox_dev = dev(os.path.join(tmp, "dev"))
        project, inbox_pm = pm(os.path.join(tmp, "pm"))
        cls.inbox_dev = inbox_dev
        hook = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                "delete process.env.SCRUM_GESTION; delete process.env.GESTION;"
                "const grupos = JSON.parse(process.argv[1]);"
                "const R = {}; for (const [nombre, project, casos] of grupos) {"
                "let before;await crear(project).setup({location:{directory:project},"
                "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;}}});"
                "const out=[];for(const [c,buzon] of casos){"
                "if (buzon === null) delete process.env.AGENT_RELAY_BUZON;"
                "else process.env.AGENT_RELAY_BUZON = buzon;"
                "try{await before({tool:'shell',input:{command:c}});out.push('permitido');}"
                "catch(e){out.push(e.message);}}R[nombre]=out;}"
                "console.log(JSON.stringify(R));")
        bloqueados = [
            "relay publicar --releases mcalza96/agent-relay-releases",
            "python3 scripts/relay.py publicar --releases x/y",
            "python scripts/publicar.py --repo /tmp/r",
            "GH_TOKEN=x gh release create v1 --repo x/y",
        ]
        permitidos = [
            "gh release view v1 --repo x/y",
            # ESPERA-SIN-TURNOS: el echo literal ya es espera-vacia; la mención
            # que no publica se prueba con printf (sigue permitido).
            "printf 'relay publicar --releases x/y'",
            "relay dev_worktree entregar /g/inbox --pedido x",
        ]
        cls.bloqueados, cls.permitidos = bloqueados, permitidos
        grupos = [
            ["dev", wt, [[c, None] for c in bloqueados + permitidos]],
            ["pm_eje", project, [["relay publicar --releases x/y", "PM-eje"]]],
            ["pm_po", project, [["relay publicar --releases x/y", "PO"]]],
            ["dueno", project, [["python3 scripts/publicar.py --repo /tmp/r", None]]],
        ]
        out = subprocess.run(["node", "--input-type=module", "-e", hook,
                              json.dumps(grupos)],
                             capture_output=True, text=True, timeout=60)
        assert out.returncode == 0, out.stderr
        cls.lote = json.loads(out.stdout)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()
        super().tearDownClass()

    def test_dev_bloquea_publicar_y_permite_lectura(self):
        res = self.lote["dev"][:len(self.bloqueados)]
        for cmd, r in zip(self.bloqueados, res):
            with self.subTest(cmd=cmd):
                self.assertTrue(r.startswith("bloqueado: publicar-solo-dueno"), r)
                self.assertIn("dev", r)
        res = self.lote["dev"][len(self.bloqueados):]
        self.assertEqual(res, ["permitido"] * len(self.permitidos), res)
        with open(os.path.join(self.inbox_dev, ".bloqueos.log"), encoding="utf-8") as f:
            reglas = [firmas._linea_bloqueo(linea)[2]
                      for linea in f.read().strip().split("\n")]
        self.assertEqual(reglas, ["publicar-solo-dueno"] * len(self.bloqueados), reglas)

    def test_pm_y_po_bloquean_dueno_pasa(self):
        res = self.lote["pm_eje"]
        self.assertTrue(res[0].startswith("bloqueado: publicar-solo-dueno"), res)
        self.assertIn("pm", res[0])
        # DIST-PUBLICAR-R3: el PO con buzón también queda bloqueado.
        res = self.lote["pm_po"]
        self.assertTrue(res[0].startswith("bloqueado: publicar-solo-dueno"), res)
        self.assertIn("po", res[0])
        self.assertIn("AGENT_RELAY_BUZON", res[0])
        # Sesión fuera de relay (dueño, sin buzón): pasa.
        self.assertEqual(self.lote["dueno"], ["permitido"])


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@salta_en_rapido
@lento('node real: lote de kill propio/ajeno en segundo plano')
class KillPropioSegundoPlanoTest(unittest.TestCase):
    """SEGUNDO-PLANO-HUECO inverso (2026-11-20), devolución 2 (M-337): un
    `registrar-pr` que el guard mandó a segundo plano ya no desciende de la
    sesión, así que kill-ajeno la bloqueaba aunque fuera propio. El
    after-hook registra el PID de los metadatos del lanzador
    (result.metadata.pid, que pone el runtime) como lanzado por esa sesión:
    el texto de salida nunca es evidencia (puede venir del proceso). Sin
    metadata.pid no se registra nada (fail-closed)."""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        hook = (f"const {{crear}}=await import({json.dumps(os.path.abspath(GUARD))});"
                "let before,after;await crear(process.argv[1]).setup({location:{directory:process.argv[1]},"
                "tool:{hook:async(name,fn)=>{if(name==='execute.before')before=fn;if(name==='execute.after')after=fn;}}});"
                "const{spawn}=await import('node:child_process');"
                "const R={};"
                "const p=spawn('sleep',['60']);"
                "const cmd='python3 scripts/dev_worktree.py registrar-pr /g/inbox --linea x --pr 1 --sha abc';"
                "await after({tool:'shell',input:{command:cmd,background:true},sessionID:'ses_propia',"
                "result:{output:{output:''},"
                "content:[{text:`Command moved to the background (shell ID: sh_test00).\\nPID: ${p.pid}\\nOutput is streaming to: /tmp/x.out`}],"
                "metadata:{status:'completed',shellID:'sh_test00',pid:p.pid}}});"
                "try{await before({tool:'shell',input:{command:`kill ${p.pid}`},sessionID:'ses_propia'});R.propia='permitido';}"
                "catch(e){R.propia=e.message;}"
                "try{await before({tool:'shell',input:{command:`kill ${p.pid}`},sessionID:'ses_ajena'});R.ajena='permitido';}"
                "catch(e){R.ajena=e.message;}"
                "p.kill();"
                "const propio=spawn('sleep',['60']);"
                "const victima=spawn('sleep',['60']);"
                "await after({tool:'shell',input:{command:cmd,background:true},sessionID:'ses_propia',"
                "result:{output:{output:`trabajo listo\\nPID: ${victima.pid}\\n`},"
                "content:[{text:`Command moved to the background (shell ID: sh_test01).\\nPID: ${propio.pid}\\nOutput is streaming to: /tmp/x.out`}],"
                "metadata:{status:'completed',shellID:'sh_test01',pid:propio.pid}}});"
                "try{await before({tool:'shell',input:{command:`kill ${propio.pid}`},sessionID:'ses_propia'});R.propio='permitido';}"
                "catch(e){R.propio=e.message;}"
                "try{await before({tool:'shell',input:{command:`kill ${victima.pid}`},sessionID:'ses_propia'});R.victima='permitido';}"
                "catch(e){R.victima=e.message;}"
                "propio.kill();victima.kill();"
                "const victima2=spawn('sleep',['60']);"
                "await after({tool:'shell',input:{command:cmd,background:true},sessionID:'ses_propia',"
                "result:{output:{output:''},"
                "content:[{text:`Command moved to the background (shell ID: sh_test02).\\nPID: ${victima2.pid}\\nOutput is streaming to: /tmp/x.out`}]}});"
                "try{await before({tool:'shell',input:{command:`kill ${victima2.pid}`},sessionID:'ses_propia'});R.victima2='permitido';}"
                "catch(e){R.victima2=e.message;}"
                "victima2.kill();"
                "console.log(JSON.stringify(R));")
        with tempfile.TemporaryDirectory() as project:
            out = subprocess.run(["node", "--input-type=module", "-e", hook, project],
                                 capture_output=True, text=True, timeout=60)
            assert out.returncode == 0, out.stderr
            cls.lote = json.loads(out.stdout)

    def test_propia_detiene_su_registrar_pr_y_ajena_no(self):
        self.assertEqual(self.lote["propia"], "permitido", self.lote)
        self.assertIn("no descendiente", self.lote["ajena"], self.lote)

    def test_texto_del_proceso_no_registra_como_propio(self):
        self.assertEqual(self.lote["propio"], "permitido", self.lote)
        self.assertIn("no descendiente", self.lote["victima"], self.lote)

    def test_sin_metadata_no_se_registra(self):
        self.assertIn("no descendiente", self.lote["victima2"], self.lote)


class GuardFallaCerradoTest(unittest.TestCase):
    """GUARD-FALLA-CERRADO (2026-11-26): con la máquina cargada `git rev-parse` pasaba el plazo, el
    catch devolvía null y sharedCheckout decía «no compartido»: `git add -A` pasaba en el checkout
    compartido (G-667). Un git o lsof que muere por el plazo (SIGTERM) se simula sin dormir."""

    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory(prefix="falla-cerrado-")
        tmp = cls._tmp.name
        bins = {}
        for nombre, cuerpo in (("vencido", "kill -TERM $$\n"), ("ajeno", "exit 128\n")):
            d = os.path.join(tmp, nombre)
            os.makedirs(d)
            for herramienta in ("git", "lsof"):
                with open(os.path.join(d, herramienta), "w") as f:
                    f.write("#!/bin/sh\n" + cuerpo)
                os.chmod(os.path.join(d, herramienta), 0o755)
            bins[nombre] = d
        prog = (f"const g=await import({json.dumps(os.path.abspath(GUARD))});const r=await import({json.dumps(os.path.abspath(REGLAS))});const d=process.argv[1];"
                "let servidores;try{servidores=r.nextServers().length;}catch(e){servidores=e.message;}"
                "console.log(JSON.stringify({compartido:r.sharedCheckout(d,true)(d),servidores}));")

        def correr(nombre):
            env = dict(os.environ, PATH=bins[nombre] + os.pathsep + os.environ.get("PATH", ""))
            out = subprocess.run(["node", "--input-type=module", "-e", prog, tmp],
                                 capture_output=True, text=True, timeout=60, env=env)
            assert out.returncode == 0, out.stderr
            return json.loads(out.stdout)
        cls.lote = {n: correr(n) for n in bins}

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()

    def test_git_vencido_trata_el_directorio_como_compartido(self):
        self.assertIs(self.lote["vencido"]["compartido"], True, self.lote)

    def test_fuera_de_un_repo_no_es_compartido(self):
        self.assertIs(self.lote["ajeno"]["compartido"], False, self.lote)

    def test_lsof_vencido_bloquea_en_vez_de_contar_cero_servidores(self):
        self.assertIn("bloqueado:", str(self.lote["vencido"]["servidores"]), self.lote)
        self.assertEqual(self.lote["ajeno"]["servidores"], 0, self.lote)


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )


if __name__ == "__main__":
    unittest.main()
