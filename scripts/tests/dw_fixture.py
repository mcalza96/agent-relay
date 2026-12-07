import copy
import errno
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from integracion import integracion, salta_en_rapido
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from worktree import close as dw_cierre; from worktree import delivery as dw_entrega; from gate import runner as dw_gate; from worktree import lines as dw_lineas; from worktree import state as dw_nucleo; from worktree import register as dw_registro
import core.rust_puente as puente  # noqa: E402  (after the path setup)
import binario_relay  # noqa: E402
import _junit_falso  # JUnit mínimo de los gates falsos (JUNIT-OBLIGATORIO)
import gate.queue as gate_cola  # noqa: E402
import cli.dev_worktree as dw
from dist import install  # noqa: E402
import messaging.mailbox as inbox
import harness
import worktree.pr_watch as pr_watch
import wakeup.wake_loop as wake_nucleo
import worktree_fixture
import repo_base
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


# Un repo plantilla por suite, no por test. El repo base (con su remoto bare y su
# gestión) se arma una vez; cada test arranca de una copia de esa plantilla en el
# MISMO path absoluto, así que no hay que reescribir .scrum.toml, el gate ni el
# insteadOf del remote. La copia se renueva en setUp: ningún test ve mutaciones del anterior.
# `gh` double for the Rust binary: answers what `registrar-pr` asks.
_GH_FALSO = '''import json, sys
estado = json.load(open({estado!r}))
args = sys.argv[1:]
if args[:2] == ["api", "--paginate"]:
    print(json.dumps([[]])); sys.exit(0)
if args and args[0] == "api":
    ruta = args[-1]
    if ruta.endswith("/statuses"):
        print(json.dumps(estado["statuses"])); sys.exit(0)
    if "deployments" in ruta:
        print(json.dumps(estado["deployments"])); sys.exit(0)
    clave = "api " + ruta
    if clave in estado:
        print(json.dumps(estado[clave])); sys.exit(0)
print("gh falso: sin respuesta para " + " ".join(args), file=sys.stderr); sys.exit(1)
'''

_FIXTURE_TEMPS = []
_BASE = None
_PLANTILLA = None



def _dev_worktree(*args, cwd, env=None):
    """`relay dev_worktree …` nativo; un rechazo sale como ValueError con la línea `error:`."""
    env = env or {k: v for k, v in os.environ.items() if k != 'AGENT_RELAY_BUZON'}
    r = subprocess.run([str(binario_relay.verificar_binario()), 'dev_worktree', *args],
                       capture_output=True, text=True, env=env, cwd=str(cwd))
    if r.returncode != 0:
        linea_error = next((l for l in r.stderr.splitlines() if l.startswith('error: ')), r.stderr)
        raise ValueError(linea_error.removeprefix('error: '))
    return r


def integrar_pedido(root, request_id, database, project):
    """`integrar` (nativo desde RUST-90-ESTADO): el recibo proyectado tras integrar en la línea.

    Si el caso ya registró una PR, el doble de `gh` del binario se pone al día con lo
    que hoy responde el doble de Python (p. ej. la PR ya mergeada).
    """
    env = {k: v for k, v in os.environ.items() if k != 'AGENT_RELAY_BUZON'}
    env['OPENCODE_DB'] = str(database)
    base = Path(database).parent
    estado = base / 'gh-estado.json'
    if estado.exists():
        datos = json.loads(estado.read_text())
        for clave in [k for k in datos if k.startswith('api repos/owner/app/pulls/')]:
            try:
                datos[clave] = json.loads(pr_watch._gh('owner/app', *clave.split(' ')))
            except (AssertionError, ValueError, KeyError):
                pass
        estado.write_text(json.dumps(datos))
        env['PATH'] = f'{base / "bin"}:{env["PATH"]}'
    return json.loads(_dev_worktree('integrar', str(root), '--pedido', request_id, '--completo',
                                    cwd=project, env=env).stdout)


def abrir_linea(root, name, pm, project):
    """`linea abrir` (nativo desde RUST-66 3e): el registro de la línea."""
    return json.loads(_dev_worktree('linea', 'abrir', str(root), '--linea', name, '--pm', pm,
                                    '--repo', str(project), '--completo', cwd=project).stdout)

def _construir_base(base):
    """Repositorio base, remoto bare y gestión: lo que antes se repetía en cada setUp."""
    project = base / 'app'
    project.mkdir()
    root = base / 'gestion/inbox'
    (root / '.lanzar').mkdir(parents=True)
    worktree_fixture.registrar_pms(root, 'PM-calidad', 'PM-a', 'PM-ui', 'PM-test', 'PM-feed', 'PM-otro')

    def git(*args):
        return subprocess.run(['git', '-C', str(project), *args],
                              capture_output=True, text=True, check=True).stdout.strip()

    git('init', '-q', '-b', 'main')
    # Config y remote se escriben en .git/config: son archivos, no procesos.
    repo_base.escribir_config(project, f'''[user]
\temail = fixture@example.test
\tname = Fixture
[core]
\thooksPath = /dev/null
[remote "origin"]
\turl = https://github.com/owner/app.git
\tfetch = +refs/heads/*:refs/remotes/origin/*
''')
    config_local(project).write_text(
        f'gestion = "{root.parent}"\njunit = "reports/junit.xml"\nmerge_autoriza = ["po", "tecnica"]\n'
        'rojo = "python3 -m unittest {tests}"\n'
        'compartidos = ["scripts/dev_worktree.py", "scripts/tests/__init__.py", '
        '"scripts/tests/integracion.py", "scripts/verificar-commit.sh", ".scrum.toml"]\n')
    (project / '.gitignore').write_text('node_modules/\n')
    install.install(project)
    gate = project / 'scripts/verificar-commit.sh'
    gate.write_text(f'''#!/bin/sh
{_junit_falso.comando()}
printf "%s\\n" "$1" >> "{base}/gate.log"
test ! -e "{base}/gate-red"
''')
    git('add', '.')
    git('commit', '-qm', 'Base del fixture')
    # Los worktrees nacen de origin/main recién traído: el fixture trae su origin bare local.
    bare = base / 'origin.git'
    subprocess.run(['git', 'init', '-q', '--bare', str(bare)], check=True, capture_output=True)
    repo_base.escribir_config(project, f'[url "{bare}"]\n\tinsteadOf = https://github.com/owner/app.git\n')
    git('push', '-q', 'origin', 'main')


def _fixture_base():
    """Par (base viva, plantilla) del proceso; lo crea el primer test que lo pide."""
    global _BASE, _PLANTILLA
    if _BASE is None:
        base_temp = tempfile.TemporaryDirectory(prefix='dw-base-')
        plantilla_temp = tempfile.TemporaryDirectory(prefix='dw-plantilla-')
        base = Path(base_temp.name).resolve()
        plantilla = Path(plantilla_temp.name).resolve()
        _construir_base(base)
        repo_base.clonar(plantilla, origen=base)
        _BASE, _PLANTILLA = base, plantilla
        _FIXTURE_TEMPS.extend((base_temp, plantilla_temp))
    return _BASE, _PLANTILLA


def borrar_con_reintento(borrar, *, intentos=8):
    """Único punto de borrado del fixture: reintenta SOLO ante ENOTEMPTY.

    Un hijo del test (CLI simulado, git, gate) todavía puede escribir en el
    árbol cuando se borra: `shutil.rmtree` falla con `[Errno 66] Directory not
    empty`. Ocho intentos espaciados 0,05 s (0,35 s en total) absorben esa
    carrera sin disfrazar otros errores ni subir un plazo: cualquier otro
    OSError y el último ENOTEMPTY se propagan tal cual. La espera es un literal
    (no un parámetro) para no violar el candado que prohíbe sleeps de duración
    no literal.
    """
    for restantes in range(intentos - 1, -1, -1):
        try:
            borrar()
            return
        except OSError as exc:
            if exc.errno != errno.ENOTEMPTY or not restantes:
                raise
            time.sleep(0.05)


def _restaurar_copia(base, plantilla):
    borrar_con_reintento(lambda: shutil.rmtree(base))
    repo_base.clonar(base, origen=plantilla)


# Plantillas de prefijo (DW-PLANTILLA-ENTREGADA): el setUp ya restaura la base
# en ~0,12 s con un proceso; el prefijo launch→commit→deliver→register cuesta
# ~0,56 s (medido: launch 0,12 + commit 0,04 + deliver 0,08 + register_pr 0,30)
# y linea abrir→integrate otro tanto. Los tests que NO prueban launch/deliver
# parten de una de estas copias ya hechas, restauradas igual que la base en la
# misma ruta absoluta (los recibos y worktrees quedan con rutas válidas, como
# con `_restaurar_copia`). Clave -> (snapshot, entry, sha, extra).
_PLANTILLAS = {}


def _congelar_prefijo(clave, base, entry, sha, extra):
    """Guarda `base` como plantilla `clave`; solo la primera vez por proceso."""
    temp = tempfile.TemporaryDirectory(prefix='dw-prefijo-')
    snap = Path(temp.name).resolve() / 'base'
    repo_base.clonar(snap, origen=base)
    _FIXTURE_TEMPS.append(temp)
    _PLANTILLAS[clave] = (snap, copy.deepcopy(entry),
                          sha, copy.deepcopy(extra or {}))


class HarnessEstadoFixture:
    """Doble mínimo del puerto para los estados que consulta el núcleo."""

    def __init__(self):
        self.estados = {}

    def crear(self, root):
        return self

    def estado(self, sid):
        if sid not in self.estados:
            raise KeyError(sid)
        return {"estado": self.estados[sid]}

    def lanzar(self, pedido):
        pedido["ejecutar"]([], pedido["prompt"], pedido["directorio"],
                           pedido["al_observar"],
                           lambda line: json.loads(line).get("sessionID"))


# Servidores simulados del candado TEST-PREVIEW-HUERFANO: se guardan con
# referencia para que el GC no emita ResourceWarning; los baja el cleanup.
_HUERFANOS_SIMULADOS = []


def _parchear(caso, parche):
    """Arranca un doble en `caso` y lo registra para que SIEMPRE se restaure.

    Aislamiento (R3): antes los dobles se parcheaban en setUp y se restauraban
    solo en tearDown. unittest NO llama a tearDown si setUp falló a mitad, así
    que un doble ya arrancado (gh, gate, harness, os.environ) quedaba vivo y el
    siguiente test leía el estado del anterior: el root del fixture es común a
    todas las clases, de modo que un `_pedidos_de_pr` sobre entregas ajenas
    hacía que `mergear` rechazara con «sin pedido». addCleanup corre aunque
    setUp falle o el test lance, así que el estado global no se filtra.
    Function de modulo: varias clases mezclan el fixture por asignación en vez
    de heredar, y no tendrían el método.
    """
    doble = parche.start()
    caso.addCleanup(parche.stop)
    return doble


def watch_merged_double(real):
    """RUST-63: `pr.watch_merged` answered over the case's fake `pr view` with the
    binary's verdict: MERGED, a watched head, an oid, the head on origin/main."""
    def bridge(subcommand, payload, **options):
        if not (isinstance(payload, dict) and payload.get("op") == "pr.watch_merged"):
            return real(subcommand, payload, **options)
        from worktree import merged_pr
        from worktree.close import _ancestor, git
        repo, merged = payload["repo"], []
        for item in payload["watched"]:
            try:
                view = merged_pr._vista_pr(repo, item["pr"])
                head, oid = view.get("headRefOid"), (view.get("mergeCommit") or {}).get("oid")
                if view.get("state") == "MERGED" and head in item["heads"] and oid:
                    git(repo, "fetch", "origin", "main")
                    if _ancestor(repo, head, git(repo, "rev-parse", "refs/remotes/origin/main")):
                        merged.append({"request": item["request"], "pr": item["pr"], "sha": oid})
            except (ValueError, OSError, subprocess.CalledProcessError):
                pass
        return {"merged": merged, "queries": len(payload["watched"])}
    return bridge


class DevWorktreeFixture:
    """Fixture compartido sin metodos test: las clases TestCase lo mezclan.

    Antes `GateDescartarTest` heredaba de `DevWorktreeTest` y discovery
    volvia a recoger sus 48 casos con la misma preparacion. Ahora ambas
    clases mezclan este fixture sin heredar casos entre si.
    """

    def setUp(self):
        base, plantilla = _fixture_base()
        _restaurar_copia(base, plantilla)
        self.base = base
        self.project = self.base / 'app'
        self.root = self.base / 'gestion/inbox'
        self.pr_number = 1
        self.pr_branch = None
        self.pr_sha = None
        self.gh_mock = _parchear(self, patch.object(pr_watch, '_gh', side_effect=self.gh))
        _parchear(self, patch.object(puente, "llamar", side_effect=watch_merged_double(puente.llamar)))
        # MERGE-PRECHECK-FUERA-DE-FILA: el precheck consulta la PR con `gh`; estos
        # dobles llevan guion de llamadas. Sus candados están en su propio archivo.
        _parchear(self, patch("worktree.merge_precheck.prechequear", return_value=None))
        # GATE-PROCESO-POR-PEDIDO: el gate corre en un hijo, pero estos dobles
        # viven en este proceso; se dobla el lanzador y se desactiva el disparo
        # al encolar para que ningún hilo de fondo drene antes del test.
        _parchear(self, patch.object(gate_cola, '_correr_hijo',
                                     side_effect=lambda g, p: gate_cola._ejecutar(p)))
        _parchear(self, patch.object(gate_cola, '_despertar', lambda g: None))
        # SKILL-AL-DIA: el post del merge actualiza la skill instalada con pull;
        # en tests se espía (no se toca la skill real ni la red).
        self.skill_mock = patch.object(dw_cierre, '_actualizar_skill_instalada')
        self.skill = _parchear(self, self.skill_mock)
        # BARRIDO-AL-MERGEAR: cada cierre dispara el barrido; se espía para que
        # ningún test de merge cree .consumidores/ ni imprima «raíz inválida».
        self.barrido_mock = patch.object(dw_cierre, '_barrido_tras_merge')
        self.barrido = _parchear(self, self.barrido_mock)
        # SIN-LSOF: _limpiar_worktree barría huérfanos con lsof en cada retiro
        # (0,22 s); los fakes mueren por stop/Popen y el huérfano usa wake directo.
        _parchear(self, patch.object(dw_nucleo, '_limpiar_worktree', lambda directory: None))
        # ENTREGA-SUITE: entregar corre el gate sobre el commit; en tests se dobla
        # (ningún test que entrega lanza la suite; test_entrega_suite lo configura).
        self.entrega_gate_mock = patch.object(dw_entrega, '_gate')
        self.entrega_gate = _parchear(self,self.entrega_gate_mock).gate
        self.temporal_original = dw_gate._correr_en_temporal
        def correr_temporal(*args, **kwargs):
            extras = dict(kwargs.get('extra_env') or {})
            extras.update({k: os.environ[k] for k in ('CONTEO', 'GATE_PID') if k in os.environ})
            kwargs['extra_env'] = extras
            return self.temporal_original(*args, **kwargs)
        self.temporal_mock = _parchear(self,
            patch.object(dw_gate, '_correr_en_temporal', side_effect=correr_temporal))
        self.database = self.base/'runtime.db'
        self.harness_estado = HarnessEstadoFixture()
        self.harness_mock = _parchear(self, patch.object(
            harness, 'cargar',
            return_value=type('HarnessLoader', (), {
                'CAPACIDADES': frozenset({harness.LANZAR}),
                'crear': lambda _self, root: self.harness_estado,
            })(),
        ))
        self.env = _parchear(self, patch.dict(os.environ, {'OPENCODE_DB':str(self.database)}))

    def tearDown(self):
        # R3: los dobles ya se restauran con addCleanup en _parchear (incluso si
        # setUp falló a mitad). Se conserva el método porque otras clases mezclan
        # el fixture por asignación (`tearDown = DevWorktreeFixture.tearDown`).
        pass

    def gh(self, repo, *args):
        if getattr(self, 'gh_extra', None) and args[:2] in (('pr', 'view'), ('pr', 'merge')):
            return self.gh_extra(*args)
        if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
            return 'owner/app'
        if len(args) == 2 and args[0] == 'api' and args[1].endswith('/statuses'):
            return json.dumps(getattr(self, 'statuses', []))
        if args == ('api', 'repos/owner/app/deployments?per_page=100'):
            return json.dumps(getattr(self, 'deployments', []))
        if args[:2] == ('api', '--paginate') and len(args) == 4 and 'pulls?' in args[3]:
            return json.dumps([[]])  # PR-UNICA-POR-CABEZA: lista abierta vacía, sin red
        self.assertEqual(args, ('api', f'repos/owner/app/pulls/{self.pr_number}'))
        return json.dumps({'number': self.pr_number, 'state': getattr(self, 'pr_state', 'open'), 'title': 'T-1',
            'html_url': f'https://github.com/owner/app/pull/{self.pr_number}',
            'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
            'head': {'ref': self.pr_branch, 'sha': self.pr_sha, 'repo': {'full_name': 'owner/app'}}})

    def gh_fila(self, *args):
        """`gh` de la fila de merge: la PR está MERGED cuando su head entró a origin/main; `pr merge` no existe."""
        if args[:2] == ('pr', 'merge'):
            raise AssertionError('la fila empuja F a main; no usa gh pr merge')
        mergeada = self.en_main_remoto(self.pr_sha)
        return json.dumps({'state': 'MERGED' if mergeada else 'OPEN',
                           'mergeCommit': {'oid': self.main_remoto()} if mergeada else None,
                           'headRefOid': self.pr_sha, 'headRefName': self.pr_branch or 'rama',
                           'headRepositoryOwner': {'login': 'owner'}, 'title': 'T-1'})

    def main_remoto(self):
        return self.git('rev-parse', 'refs/heads/main', repo=self.base / 'origin.git')

    def en_main_remoto(self, sha):
        try:
            self.git('merge-base', '--is-ancestor', sha, 'refs/heads/main', repo=self.base / 'origin.git')
        except subprocess.CalledProcessError:
            return False
        return True

    def mergear_por_fila(self, head):
        """`mergear` real contra el origin local: la fila empuja F y GitHub (doble) marca MERGED
        cuando `head` entró a main. Devuelve el resultado; afirma que main remoto avanzó."""
        self.pr_sha = head
        def gh_extra(*args):
            vista = self.gh_fila(*args)
            if json.loads(vista)['state'] == 'MERGED':
                self.pr_state = 'merged'  # GitHub ya no la ve abierta
            return vista
        self.gh_extra = gh_extra
        antes = self.main_remoto()
        resultado = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertNotEqual(self.main_remoto(), antes)
        self.assertTrue(self.en_main_remoto(head))
        return resultado

    def register_pr(self, entry, sha, pr=1, branch=None, linea=False, sin_rojo=None):
        """`relay dev_worktree registrar-pr` (Rust) with the `gh` double on PATH."""
        self.pr_number, self.pr_sha, self.pr_branch = pr, sha, branch or entry['branch']
        self.approve_head(pr, sha)
        bin_dir = self.base / 'bin'; bin_dir.mkdir(exist_ok=True)
        estado = self.base / 'gh-estado.json'
        conocidos = {}
        for n in range(1, pr + 1):  # el registro también consulta PRs previos del recibo
            try:
                conocidos[f'api repos/owner/app/pulls/{n}'] = json.loads(
                    pr_watch._gh('owner/app', 'api', f'repos/owner/app/pulls/{n}'))
            except (AssertionError, ValueError, KeyError):
                pass
        estado.write_text(json.dumps({
            **conocidos,
            'deployments': getattr(self, 'deployments', []),
            'statuses': getattr(self, 'statuses', [])}))
        gh = bin_dir / 'gh'
        gh.write_text(f'#!{sys.executable}\n' + _GH_FALSO.format(estado=str(estado)))
        gh.chmod(0o755)
        via = ['--linea', entry['linea']] if linea else ['--pedido', entry['id']]
        extra = ['--sin-rojo', sin_rojo] if sin_rojo else []
        env = {k: v for k, v in os.environ.items() if k != 'AGENT_RELAY_BUZON'}
        env['PATH'] = f'{bin_dir}:{env["PATH"]}'
        r = _dev_worktree('registrar-pr', str(self.root), *via, '--pr', str(pr), '--sha', sha, *extra,
                          '--completo', cwd=self.project, env=env)
        if not r.stdout.strip():
            raise AssertionError(f"registrar-pr sin salida: rc={r.returncode} stderr={r.stderr[-800:]}")
        try:
            data = json.loads(r.stdout)
            if linea and isinstance(data, list):  # el CLI de línea devuelve un recibo por pedido
                data = next(d for d in data if d.get('id') == entry['id'])
            return data
        except json.JSONDecodeError:
            raise AssertionError(f"registrar-pr salida no JSON: {r.stdout[:600]!r} stderr={r.stderr[-400:]!r}")

    def approve_head(self, pr, sha):
        path = self.root.parent / '.sesiones' / 'aprobaciones.jsonl'
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open('a', encoding='utf-8') as f:
            for por in ('po', 'tecnica'):
                f.write(json.dumps({'pr': pr, 'sha': sha, 'por': por}) + '\n')

    def git(self, *args, repo=None):
        result = subprocess.run(['git','-C',str(repo or self.project),*args], capture_output=True,text=True,check=True)
        return result.stdout.strip()

    def launch(self, request='T-1--PM-test--001', linea=None):
        entry={'id':request,'project':str(self.project),'ticket':'T-1','pm':'PM-test','session':'ses_'+request}
        if linea:
            entry['linea']=linea
        entry.update(dw_entrega.prepare(str(self.root),entry))
        with (self.root/'.lanzar/log').open('a') as f:f.write(json.dumps(entry)+'\n')
        self.harness_estado.estados[entry['session']] = 'inactiva'
        return entry

    def commit(self, entry, text='entrega'):
        path=Path(entry['directory'])/'resultado.txt'
        path.write_text(text+'\n')
        # ROJO-EN-REGISTRO: registrar-pr corre el rojo acotado a los tests que
        # toca el PR; sin test que falle sin el fix no registra. El fixture
        # trae su propio detector: existe solo con la entrega.
        test = Path(entry['directory'])/'test_resultado.py'
        test.write_text("import pathlib,unittest\nclass T(unittest.TestCase):\n"
                        "    def test_existe(self):\n"
                        "        self.assertTrue(pathlib.Path('resultado.txt').is_file())\n")
        self.git('add','resultado.txt','test_resultado.py',repo=entry['directory'])
        self.git('commit','-qm','Entrega del fixture',repo=entry['directory'])
        return self.git('rev-parse','HEAD',repo=entry['directory'])

    def avanzar_worktree(self, entry):
        # R4 (M-1043): mueve el HEAD del worktree del commit entregado; el git
        # vive en el fixture, no en el cuerpo del test (regla T1 de frontera).
        (Path(entry['directory'])/'avance.txt').write_text('sigue trabajando\n')
        self.git('add','avance.txt',repo=entry['directory'])
        self.git('commit','-qm','avance',repo=entry['directory'])

    def rev(self, *refs, entry=None):
        """rev-parse del proyecto o de un worktree; git vive en el fixture (T1)."""
        return self.git('rev-parse',*refs,repo=entry['directory'] if entry else None)

    def atrasar_main(self, sha):
        """Deja el main local en `sha` sin mover origin/main (REUBICAR-SOBRE-ORIGIN)."""
        self.git('update-ref','refs/heads/main',sha)

    def commit_archivo(self, entry, nombre, texto):
        """Commitea un archivo propio del worktree; git vive en el fixture (T1)."""
        (Path(entry['directory'])/nombre).write_text(texto)
        self.git('add',nombre,repo=entry['directory'])
        self.git('commit','-qm',texto.strip(),repo=entry['directory'])
        return self.git('rev-parse','HEAD',repo=entry['directory'])

    def deliver(self, entry, sha):
        data = dw_entrega.deliver(str(self.root),entry['id'],sha,entry['directory'])
        worktree_fixture.revisar_ok(str(self.root), entry['id'], sha)
        self.register_pr(entry, sha)
        dw_registro.registrar_sin_preview(str(self.root), entry['id'], 1)
        return json.loads(dw_nucleo.receipt(str(self.root),entry['id']).read_text())

    def main_local(self):
        return self.git('rev-parse', 'refs/heads/main')

    def main_remoto(self):
        return worktree_fixture.main_remoto(self.project)

    def close(self, entry):
        return dw_cierre.close(str(self.root),entry['id'],
                               worktree_fixture.main_remoto(self.project),str(self.database))

    def integrate(self, entry):
        # MAIN-UNA-FUENTE: integrado significa en origin/main; el main local del
        # checkout compartido se queda atrasado, como en la realidad.
        base = self.git('rev-parse','refs/heads/main')
        self.git('merge','--ff-only',entry['branch'])
        worktree_fixture.integrar_en_remoto(self.project, self.git('rev-parse','HEAD'),
                                            main_local=base)

    def prefijo(self, clave, construir):
        """Restaura la plantilla `clave` o la construye la primera vez.

        `construir(caso)` corre sobre la base recién restaurada y devuelve
        `(entry, sha, extra)`; `extra` trae lo que es por-test pero vive en la
        copia: `{'pr': (number, sha, branch)}` y/o `{'sesiones': [...]}`.
        Tras restaurar se repone el doble de harness (objeto nuevo por test)
        y los atributos `pr_*`. Devuelve copias: mutarlas no contamina la
        plantilla. Lo que afirma cada test no cambia, solo cómo arma el estado.
        """
        if clave not in _PLANTILLAS:
            entry, sha, extra = construir(self)
            _congelar_prefijo(clave, self.base, entry, sha, extra)
            nuevo = True
        else:
            nuevo = False
        snap, entry, sha, extra = _PLANTILLAS[clave]
        if not nuevo:
            _restaurar_copia(self.base, snap)
        entry, extra = copy.deepcopy(entry), copy.deepcopy(extra)
        self.harness_estado.estados.setdefault(entry['session'], 'inactiva')
        for sid in (extra.get('sesiones') or []):
            self.harness_estado.estados.setdefault(sid, 'inactiva')
        if 'pr' in extra:
            self.pr_number, self.pr_sha, self.pr_branch = extra['pr']
        return entry, sha, extra

    def prefijo_entregado(self):
        """T-1 lanzado, commit y `dw_entrega.deliver` (sin register ni preview)."""
        def construir(caso):
            e = caso.launch()
            sha = caso.commit(e)
            dw_entrega.deliver(str(caso.root), e['id'], sha, e['directory'])
            return e, sha, {}
        e, sha, _ = self.prefijo('entregado', construir)
        return e, sha

    def prefijo_registrado(self):
        """T-1 lanzado y entregado: deliver + revisar_ok + register_pr + preview."""
        def construir(caso):
            e = caso.launch()
            sha = caso.commit(e)
            dw_entrega.deliver(str(caso.root), e['id'], sha, e['directory'])
            worktree_fixture.revisar_ok(str(caso.root), e['id'], sha)
            caso.register_pr(e, sha)
            dw_registro.registrar_sin_preview(str(caso.root), e['id'], 1)
            return e, sha, {'pr': (1, sha, e['branch'])}
        e, sha, _ = self.prefijo('registrado', construir)
        return e, sha

    def prefijo_integrado(self):
        """T-1 registrado e integrado en main; se construye una vez por proceso."""
        def construir(caso):
            e, sha = caso.prefijo_registrado()
            caso.integrate(e)
            return e, sha, {'pr': (1, sha, e['branch'])}
        e, sha, _ = self.prefijo('integrado', construir)
        return e, sha

    def prefijo_con_pr(self):
        """T-1 entregado y registrado (sin revisar_ok ni preview); una vez por proceso."""
        def construir(caso):
            e, sha = caso.prefijo_entregado()
            caso.register_pr(e, sha)
            return e, sha, {'pr': (1, sha, e['branch'])}
        e, sha, _ = self.prefijo('con-pr', construir)
        return e, sha

    def prefijo_linea(self, name='repost', text='entrega', request=None, integrar=True):
        """Línea abierta con una entrega (integrada o no, sin register).

        Devuelve `(linea, entry, sha)`. La clave incluye nombre, pedido, texto
        del commit y si integra: cada combinación se construye una sola vez por
        proceso. Los tests que prueban `linea abrir`/`launch`/`deliver` no la usan.
        """
        request = request or 'T-1--PM-test--001'
        def construir(caso):
            ln = abrir_linea(str(caso.root), name, 'PM-test', str(caso.project))
            e = caso.launch(request, linea=name)
            sha = caso.commit(e, text)
            dw_entrega.deliver(str(caso.root), e['id'], sha, e['directory'])
            if integrar:
                integrar_pedido(caso.root, e['id'], caso.database, caso.project)
            return e, sha, {'linea': ln}
        e, sha, extra = self.prefijo(('linea', name, request, text, integrar), construir)
        return extra['linea'], e, sha


class DevWorktreeHelpers:
    """Helpers de DevWorktreeTest; viven una sola vez fuera de los tests."""

    def reubicar(self, entry, modo=None):
        return dw_cierre.rebase(str(self.root), entry['id'], str(self.database), modo)

    def _gh_con_prs(self, prs):
        """_gh falso con varios PRs: {numero: {state, merged, merged_at, head, branch}}."""
        def gh(repo, *args):
            if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
                return 'owner/app'
            if len(args) == 2 and args[0] == 'api':
                if args[1] == 'repos/owner/app/deployments?per_page=100':
                    return json.dumps(getattr(self, 'deployments', []))
                for number, info in prs.items():
                    if args[1] == f'repos/owner/app/pulls/{number}':
                        return json.dumps({'number': number, 'state': info['state'],
                            'merged': info.get('merged', False), 'merged_at': info.get('merged_at'), 'title': 'T-1',
                            'html_url': f'https://github.com/owner/app/pull/{number}',
                            'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
                            'head': {'ref': info['branch'], 'sha': info['head'],
                                     'repo': {'full_name': 'owner/app'}}})
            if args[:2] == ('api', '--paginate') and len(args) == 4 and 'pulls?' in args[3]:
                return json.dumps([[]])  # PR-UNICA-POR-CABEZA: sin PRs abiertas
            raise AssertionError(f'gh inesperado: {args!r}')
        return patch.object(pr_watch, '_gh', side_effect=gh)

    def _entrega_con_pr1(self):
        e, _ = self.prefijo_registrado()
        return e, self.commit(e, 'segunda')

    def _proyecto_descubrimiento(self):
        # Punto 6: gate por descubrimiento + 2 módulos sintéticos (test_foo
        # importa prod_foo; test_otro no importa nada) + el compartido
        # scripts/dev_worktree.py para el candado correspondiente.
        (self.project / 'scripts' / 'tests').mkdir(parents=True, exist_ok=True)
        (self.project / 'scripts' / 'prod_foo.py').write_text('VALOR = 1\n')
        (self.project / 'scripts' / 'dev_worktree.py').write_text('X = 1\n')
        (self.project / 'scripts' / 'tests' / 'test_foo.py').write_text(
            'import sys\nfrom pathlib import Path\nimport unittest\n'
            'sys.path.insert(0, str(Path(__file__).resolve().parents[1]))\n'
            'import prod_foo\n'
            'class T(unittest.TestCase):\n'
            '    def test_valor(self): self.assertEqual(prod_foo.VALOR, 1)\n')
        (self.project / 'scripts' / 'tests' / 'test_otro.py').write_text(
            'import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n')
        # M-242: el universo real tiene ~600 modulos de test; con solo 2,
        # 1 modulo cambiado daba 1/2 = 0,5 y el gate pedia la completa.
        # Relleno sin imports: la seleccion sigue siendo solo test_foo y la
        # fraccion queda 1/10 < 0,5. No cambia ningun assert.
        for i in range(8):
            (self.project / 'scripts' / 'tests' / f'test_relleno_{i:02d}.py').write_text(
                'import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n')
        with open(config_local(self.project), 'a', encoding='utf-8') as f:
            f.write('gate = "python3 -m unittest discover -s scripts/tests"\n')
        _junit_falso.escribir(self.project)  # el gate corre sobre el SHA: el XML viaja en el commit
        self.git('add', '.')
        self.git('commit', '-qm', 'gate por descubrimiento + modulos')
        self.git('push', '-q', 'origin', 'main')

    def _corregir_en_rama(self, e, relativo, texto):
        ruta = Path(e['directory']) / relativo
        ruta.write_text(texto)
        self.git('add', relativo, repo=e['directory'])
        self.git('commit', '-qm', 'correccion', repo=e['directory'])
        return self.git('rev-parse', 'HEAD', repo=e['directory'])

    def _filas_gate(self):
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        return [json.loads(linea) for linea in sesiones.read_text().splitlines() if linea.strip()]

    def _entrega_solo_py(self):
        e = self.launch()
        sha = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 1\nOTRO = 2\n')
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        return e, sha

    def _mock_varios_prs(self, fijos):
        # Punto 7: gh que sirve pulls/N desde `fijos`
        # {pr: {'branch': rama, 'sha': sha o callable, 'state': 'open'}}.
        def gh(repo, *args):
            if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
                return 'owner/app'
            if len(args) == 2 and args[0] == 'api' and args[1].endswith('/statuses'):
                return json.dumps(getattr(self, 'statuses', []))
            if args == ('api', 'repos/owner/app/deployments?per_page=100'):
                return json.dumps(getattr(self, 'deployments', []))
            if len(args) == 2 and args[0] == 'api' and '/pulls/' in args[1]:
                n = int(args[1].rsplit('/', 1)[-1])
                v = fijos[n]
                sha = v['sha']() if callable(v['sha']) else v['sha']
                return json.dumps({'number': n, 'state': v.get('state', 'open'), 'title': 'T-1',
                    'html_url': f'https://github.com/owner/app/pull/{n}',
                    'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
                    'head': {'ref': v['branch'], 'sha': sha, 'repo': {'full_name': 'owner/app'}}})
            raise AssertionError(f'gh inesperado en punto 7: {args!r}')
        # El fixture guarda el patcher en gh_mock: el mock activo es pr_watch._gh.
        pr_watch._gh.side_effect = gh

    def _linea_con_entrega(self, name, request, comun, texto):
        # Una entrega de un solo archivo: dos líneas solo solapan si tocan el
        # mismo `comun` (el commit genérico con resultado.txt solaparía todo).
        self.abrir_linea(name)
        e = self.launch(request, linea=name)
        Path(e['directory'], comun).write_text(texto)
        self.git('add', comun, repo=e['directory'])
        self.git('commit', '-qm', f'toca {comun}', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        integrar_pedido(self.root, e['id'], self.database, self.project)
        return e, self.git('rev-parse', f'pm/{name}')

    def _npx_falso(self, estado):
        """npx que sirve la portada con `estado` en el puerto pedido, como next dev.

        TEST-PREVIEW-HUERFANO rework: solo los tests que levantan el
        servidor falso pagan el barrido `lsof`. El cleanup se registra
        aquí (cubre cada test que usa `_npx_falso`) en vez de en `setUp`.
        """
        # Solo donde puede nacer un servidor: termina al cerrar el test,
        # pase o falle, todo proceso con cwd en el temporal.
        self.addCleanup(wake_nucleo.terminar_procesos_worktree, str(self.base))
        bin_dir = self.base / 'bin'; bin_dir.mkdir(exist_ok=True)
        npx = bin_dir / 'npx'
        npx.write_text('#!/bin/sh\nwhile [ "$1" != "--port" ]; do shift; done\n'
            f'exec {sys.executable} -c "import http.server as h,sys\n'
            'class R(h.BaseHTTPRequestHandler):\n'
            f'  def do_GET(s): s.send_response({estado}); s.end_headers()\n'
            '  def log_message(s,*a): pass\n'
            'h.HTTPServer((\'127.0.0.1\',int(sys.argv[1])),R).serve_forever()" "$2"\n')
        npx.chmod(0o755)
        return patch.dict(os.environ, {'PATH': f'{bin_dir}:{os.environ["PATH"]}'})

    def auxiliar_servidor_arriba_y_falla(self):
        """Falla a propósito con un servidor con cwd en el temporal.

        TEST-PREVIEW-HUERFANO: simula un test de preview fallido o cortado
        (nadie baja el servidor que arrancó). No empieza con `test` para que
        discovery no lo corra: solo lo corre `test_fallido_...` por dentro.
        """
        e = self.launch()
        _HUERFANOS_SIMULADOS.append(subprocess.Popen(
            [sys.executable, '-c', 'import http.server as h;'
             'h.HTTPServer(("127.0.0.1", 0), h.SimpleHTTPRequestHandler).serve_forever()'],
            cwd=e['directory'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        # TEST-PREVIEW-HUERFANO rework: este auxiliar levanta un servidor
        # crudo con Popen, así que registra el mismo cleanup que `_npx_falso`.
        self.addCleanup(wake_nucleo.terminar_procesos_worktree, str(self.base))
        self.fail('falla a propósito: simula un test de preview cortado con el servidor arriba')

    def abrir_linea(self, name='repost'):
        return abrir_linea(str(self.root), name, 'PM-test', str(self.project))

    def entregar_en_linea(self, request, name='repost', text=None):
        e = self.launch(request, linea=name)
        sha = self.commit(e, text or request)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        return e, sha

    def launch_legacy(self, request='T-9--PM-test--legada'):
        """Lanzamiento anterior al 2026-11-11: rama codex/dev/<pedido>, mismo directorio."""
        entry = {'id': request, 'project': str(self.project), 'ticket': 'T-9',
                 'pm': 'PM-test', 'session': 'ses_' + request}
        directory, _ = dw_nucleo._location(str(self.project), request)
        branch = f"codex/dev/{request}"
        base = self.git('rev-parse', 'refs/heads/main')
        Path(directory).parent.mkdir(parents=True, exist_ok=True)
        self.git('worktree', 'add', '-b', branch, directory, base)
        self.git('worktree', 'lock', '--reason', 'pedido pendiente de integración y gate', directory)
        entry.update(directory=directory, branch=branch, base=base,
                     gestion=str(self.root.parent))
        gd = dw_nucleo._gitdir(directory)
        assert gd is not None
        (gd / dw_nucleo.MARKER).write_text(json.dumps(
            {"id": entry["id"], "project": entry["project"], "branch": branch,
             "base": base, "gestion": entry["gestion"], "directory": directory},
            ensure_ascii=False, indent=2) + "\n")
        with (self.root/'.lanzar/log').open('a') as f:
            f.write(json.dumps(entry) + '\n')
        self.harness_estado.estados[entry['session']] = 'inactiva'
        return entry
