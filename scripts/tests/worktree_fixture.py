"""Repositorios temporales reales para probar el lanzador sin tocar checkouts operativos."""
from pathlib import Path
import json
import os
import subprocess
import shutil
import sys
import tempfile
import time

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import install


def _origin_de(project):
    project = Path(project)
    return project.parent / f'{project.name}-origin.git'


def init(project):
    inicio = time.monotonic()
    project=Path(project)
    subprocess.run(['git','init','-qb','main',str(project)],check=True,capture_output=True)
    (project/'.gitignore').write_text('node_modules/\n')
    install.install(project)
    subprocess.run(['git','-C',str(project),'add','.opencode','scripts','.gitignore'],check=True,capture_output=True)
    if (project/'.scrum.toml').exists():
        subprocess.run(['git','-C',str(project),'add','.scrum.toml'],check=True,capture_output=True)
    subprocess.run(['git','-C',str(project),'-c','user.name=Fixture','-c','user.email=fixture@example.invalid','commit','-qm','Base'],check=True,capture_output=True)
    # Los worktrees nacen de origin/main recién traído: el fixture trae su origin bare local.
    origin=_origin_de(project)
    subprocess.run(['git','init','-q','--bare',str(origin)],check=True,capture_output=True)
    subprocess.run(['git','-C',str(project),'remote','add','origin',str(origin)],check=True,capture_output=True)
    subprocess.run(['git','-C',str(project),'push','-q','origin','main'],check=True,capture_output=True)
    _anotar('cero', time.monotonic() - inicio)


# Plantilla reutilizable (patrón de test_dev_worktree): el repo base con su
# remoto bare se arma una vez por proceso; cada prueba parte de una copia
# aislada en su propio temporal, con su propio bare. Ninguna prueba ve las
# mutaciones de otra (cada copia apunta a su propio origin).
_PLANTILLA_TEMPS = []
_PLANTILLA_REPO = None
_PLANTILLA_ORIGIN = None
_PLANTILLA_SHA = None

# Conteo y tiempo de preparaciones Git, para distinguir la preparación del
# repo del trabajo de cada caso (serie ACELERAR). Con WORKTREE_FIXTURE_STATS
# apuntando a una ruta, cada preparación agrega una línea JSON
# {"tipo": "cero"|"plantilla", "segundos": ...}.
_PREPARACIONES = {'desde_cero': 0, 'desde_plantilla': 0, 's_cero': 0.0, 's_plantilla': 0.0}


def _anotar(tipo, segundos):
    if tipo == 'cero':
        _PREPARACIONES['desde_cero'] += 1
        _PREPARACIONES['s_cero'] += segundos
    else:
        _PREPARACIONES['desde_plantilla'] += 1
        _PREPARACIONES['s_plantilla'] += segundos
    ruta = os.environ.get('WORKTREE_FIXTURE_STATS')
    if ruta:
        with open(ruta, 'a', encoding='utf-8') as f:
            f.write(json.dumps({'tipo': tipo, 'segundos': round(segundos, 3)}) + '\n')


def preparaciones():
    """Conteo y segundos acumulados de preparaciones Git en este proceso."""
    return dict(_PREPARACIONES)


def _plantilla():
    """Par (repo, bare) plantilla del proceso; lo construye el primer uso."""
    global _PLANTILLA_REPO, _PLANTILLA_ORIGIN, _PLANTILLA_SHA
    if _PLANTILLA_REPO is None:
        tmp = tempfile.TemporaryDirectory(prefix='wf-plantilla-')
        repo = Path(tmp.name) / 'repo'
        init(repo)
        sha = subprocess.run(['git', '-C', str(repo), 'rev-parse', 'HEAD'],
                             check=True, capture_output=True, text=True).stdout.strip()
        _PLANTILLA_REPO, _PLANTILLA_ORIGIN, _PLANTILLA_SHA = repo, _origin_de(repo), sha
        _PLANTILLA_TEMPS.append(tmp)
    return _PLANTILLA_REPO, _PLANTILLA_ORIGIN, _PLANTILLA_SHA


def init_desde_plantilla(project):
    """Copia aislada de la plantilla en `project`, con su propio remoto bare.

    Equivale a `init(project)` pero sin repetir el costo de instalar Relay,
    commitear y empujar: copia el repo y el bare ya preparados y reescribe
    el remote `origin` a la copia propia. Devuelve el SHA base de la plantilla.
    """
    inicio = time.monotonic()
    repo_plantilla, origin_plantilla, sha = _plantilla()
    project = Path(project)
    if (project / '.git').exists():
        shutil.rmtree(project / '.git')
    if project.exists():
        # El proyecto puede ser el temporal mismo (ya trae buzón, db,
        # prompts): fusiona la plantilla sin tocar lo existente.
        shutil.copytree(repo_plantilla, project, symlinks=True, dirs_exist_ok=True)
    else:
        shutil.copytree(repo_plantilla, project, symlinks=True)
    origin = _origin_de(project)
    if origin.exists():
        shutil.rmtree(origin)
    shutil.copytree(origin_plantilla, origin, symlinks=True)
    subprocess.run(['git', '-C', str(project), 'remote', 'set-url', 'origin', str(origin)],
                   check=True, capture_output=True)
    _anotar('plantilla', time.monotonic() - inicio)
    return sha


def cleanup(project):
    crudo=Path(project)
    project=crudo.resolve()
    r=subprocess.run(['git','-C',str(project),'worktree','list','--porcelain'],capture_output=True,text=True)
    for line in r.stdout.splitlines():
        if line.startswith('worktree ') and Path(line[9:]).resolve()!=project:
            subprocess.run(['git','-C',str(project),'worktree','unlock',line[9:]],capture_output=True)
            subprocess.run(['git','-C',str(project),'worktree','remove','--force',line[9:]],capture_output=True)
    container=project.parent/'.scrum-worktrees'/project.name
    if container.exists(): shutil.rmtree(container)
    # El bare propio de la copia (init e init_desde_plantilla lo dejan como
    # hermano `<nombre>-origin.git`): también es de la prueba.
    for candidato in (crudo.parent / f'{crudo.name}-origin.git',
                      project.parent / f'{project.name}-origin.git'):
        if candidato.name.endswith('-origin.git') and candidato.exists():
            shutil.rmtree(candidato, ignore_errors=True)


def registrar_pms(root, *pms):
    """Una línea nueva exige que su PM tenga sesión registrada (dev_worktree.open_line)."""
    import json
    Path(root).mkdir(parents=True, exist_ok=True)
    (Path(root)/'.pm-sessions.json').write_text(json.dumps({pm: {'id': f'ses_fixture_{pm}'} for pm in pms}))
