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
sys.path.insert(0,str(Path(__file__).resolve().parent))
import dist.install as install  # ESTRUCTURA-ENTRADA-UNICA: la entrada se llama `relay install`
import repo_base


# ESTRUCTURA-CONFIG-UNICA: único punto por el que una fixture escribe config.
# Crea `.agent-relay/` y devuelve la ruta, así el mismo helper sirve para
# escribir, leer, borrar o hacer `git add` sin repetir `mkdir` en cada test.
RUTA_LOCAL = ".agent-relay/local.toml"
RUTA_PROYECTO = ".agent-relay/proyecto.toml"


def config_local(proyecto):
    """Ruta de `local.toml` de una fixture, con su carpeta ya creada."""
    destino = Path(proyecto) / RUTA_LOCAL
    destino.parent.mkdir(parents=True, exist_ok=True)
    return destino


def config_proyecto(proyecto):
    """Ruta de `proyecto.toml` de una fixture, con su carpeta ya creada."""
    destino = Path(proyecto) / RUTA_PROYECTO
    destino.parent.mkdir(parents=True, exist_ok=True)
    return destino


def escribir_config(proyecto, texto, *, nombre=RUTA_LOCAL, modo="w"):
    """Escribe config de fixture por el helper único; devuelve la ruta."""
    destino = config_proyecto(proyecto) if nombre == RUTA_PROYECTO else config_local(proyecto)
    with open(destino, modo, encoding="utf-8") as f:
        f.write(texto)
    return destino


def _origin_de(project):
    project = Path(project)
    return project.parent / f'{project.name}-origin.git'


def init(project):
    inicio = time.monotonic()
    project=Path(project)
    subprocess.run(['git','init','-qb','main',str(project)],check=True,capture_output=True)
    (project/'.gitignore').write_text('node_modules/\n')
    install.install(project)
    # Las entradas de una línea también viven en la raíz: install las escribe,
    # pero el commit del fixture debe incluirlas para que su main pase la
    # validación de entradas canónicas (AGENT-RELAY-DIR R4).
    subprocess.run(['git','-C',str(project),'add','.opencode','scripts','.gitignore',
                    'AGENTS.md','CLAUDE.md'],check=True,capture_output=True)
    if config_local(project).exists():
        subprocess.run(['git','-C',str(project),'add',RUTA_LOCAL],check=True,capture_output=True)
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
    # El proyecto puede ser el temporal mismo (ya trae buzón, db, prompts):
    # el clon fusiona la plantilla sin tocar lo existente.
    repo_base.clonar(project, origen=repo_plantilla, sha=sha)
    origin = _origin_de(project)
    if origin.exists():
        shutil.rmtree(origin)
    repo_base.clonar(origin, origen=origin_plantilla)
    repo_base.configurar_remote(project, origin)
    _anotar('plantilla', time.monotonic() - inicio)
    return sha


def _bajo_temporal(project):
    """¿El proyecto vive bajo el temporal del test y no es un checkout operativo?"""
    try:
        return Path(project).resolve().is_relative_to(Path(tempfile.gettempdir()).resolve())
    except (OSError, ValueError):
        return False


def cleanup(project):
    crudo=Path(project)
    project=crudo.resolve()
    container=project.parent/'.scrum-worktrees'/project.name
    if _bajo_temporal(project):
        # Los worktrees del fixture viven bajo `container`, dentro del temporal:
        # los borra el filesystem, sin lanzar git ni desregistrarlos (candado 3).
        if container.exists(): shutil.rmtree(container, ignore_errors=True)
    else:
        r=subprocess.run(['git','-C',str(project),'worktree','list','--porcelain'],capture_output=True,text=True)
        for line in r.stdout.splitlines():
            if line.startswith('worktree ') and Path(line[9:]).resolve()!=project:
                subprocess.run(['git','-C',str(project),'worktree','unlock',line[9:]],capture_output=True)
                subprocess.run(['git','-C',str(project),'worktree','remove','--force',line[9:]],capture_output=True)
    if container.exists(): shutil.rmtree(container)
    # El bare propio de la copia (init e init_desde_plantilla lo dejan como
    # hermano `<nombre>-origin.git`): también es de la prueba.
    for candidato in (crudo.parent / f'{crudo.name}-origin.git',
                      project.parent / f'{project.name}-origin.git'):
        if candidato.name.endswith('-origin.git') and candidato.exists():
            shutil.rmtree(candidato, ignore_errors=True)


def main_remoto(project):
    """SHA de origin/main del fixture: la fuente que leen los flujos, nunca el main local."""
    return subprocess.run(['git', '-C', str(project), 'rev-parse', 'refs/remotes/origin/main'],
                          check=True, capture_output=True, text=True).stdout.strip()


def integrar_en_remoto(project, sha, *, main_local):
    """Deja origin/main en `sha` y el main local en `main_local`.

    El fixture antes hacia `update-ref origin/main = main`: los dos refs
    siempre iguales ocultaban la clase de error de leer el main local del
    checkout compartido, que nadie sincroniza. El bare también avanza: si no,
    el `fetch` de registrar-pr devuelve origin/main a su sitio.
    """
    subprocess.run(['git', '-C', str(project), 'update-ref',
                    'refs/remotes/origin/main', sha], check=True, capture_output=True)
    # El commit vive en el proyecto: push (con objetos) al remoto, no update-ref
    # en un repo que todavía no lo tiene. Así el fetch posterior no retrocede.
    subprocess.run(['git', '-C', str(project), 'push', '-q', '--force', 'origin',
                    f'{sha}:refs/heads/main'], check=True, capture_output=True)
    if main_local != sha:
        subprocess.run(['git', '-C', str(project), 'reset', '--hard', main_local],
                       check=True, capture_output=True)


def crear_worktree(project, directorio, rama, base):
    """Crea un worktree del fixture por el helper git del núcleo (regla T1)."""
    from worktree import state as dw_nucleo
    dw_nucleo.git(str(project), 'worktree', 'add', '-b', rama, str(directorio), base)


def registrar_pms(root, *pms):
    """Una línea nueva exige que su PM tenga sesión registrada (dev_worktree.open_line)."""
    import json
    Path(root).mkdir(parents=True, exist_ok=True)
    (Path(root)/'.pm-sessions.json').write_text(json.dumps({pm: {'id': f'ses_fixture_{pm}'} for pm in pms}))


def sin_precheck(caso):
    """MERGE-PRECHECK-FUERA-DE-FILA: dobla `prechequear` (pasa) para fixtures que encolan sin PR real.

    El precheck consulta `gh` y git; sus candados viven en
    test_merge_precheck_fuera_de_fila. Devuelve el parche por si el caso lo quiere real.
    """
    from unittest.mock import patch
    parche = patch("worktree.merge_precheck.prechequear", return_value=None)
    parche.start()
    caso.addCleanup(parche.stop)
    return parche


def revisar_ok(root, pedido, commit=None):
    """Deja `revision` ok vigente en el recibo de una entrega de fixture.

    MOTOR-REVISAR: los flujos de merge/aprobar dan por hecha la revisión del PM.
    Escribe el mismo campo que `dw.revision.revisar`, sin identidad ni merge,
    sobre el commit entregado del recibo (o el que pase el llamador).
    """
    from worktree import state as dw_nucleo
    ruta = dw_nucleo.receipt(str(root), pedido)
    datos = json.loads(ruta.read_text(encoding='utf-8'))
    sha = datos.get('commit') or commit or datos.get('pr_head')
    if not sha:
        raise ValueError(f'{pedido}: el recibo del fixture no tiene commit; no se puede revisar')
    if not datos.get('commit'):
        datos['commit'] = sha
    # Fecha fija: los fixtures comparan recibos byte a byte; un reloj vivo
    # haría que dos entregas del mismo pedido difieran solo por este campo.
    datos['revision'] = {'veredicto': 'ok', 'commit': sha, 'por': 'PM-fixture',
                         'motivo': '', 'fecha': '2026-01-01T00:00:00+00:00'}
    ruta.write_text(json.dumps(datos), encoding='utf-8')
    return datos


# --- TESTS-TRINQUETE: marcador único, reloj simulado y duración por test. ---
# El fixture común de arriba (plantilla creada una vez y clonada) se reusa tal
# cual: aquí solo se agregan las herramientas que el test debe usar en vez de
# lanzar procesos o dormir por su cuenta.

# El puente es invisible también para los imports (AFECTADOS-DEL-ARBOL, G-789):
# la fuente vive en el árbol del gate (la skill instalada), y su `sys.path` y
# sus módulos (`gestion`, `install`...) taparían los del checkout bajo prueba.
_SITECUSTOMIZE = '''\
import os as _os, sys as _sys, importlib.util as _ilu
_ruta = _os.environ.get("SCRUM_TEST_DURACIONES")
_fuente = _os.environ.get("SCRUM_TEST_FUENTE_CRONOMETRO")
if _ruta and _fuente:
    _camino, _previos = list(_sys.path), set(_sys.modules)
    _raiz = _os.path.dirname(_os.path.dirname(_os.path.abspath(_fuente))) + _os.sep
    try:
        _spec = _ilu.spec_from_file_location("_trinquete_cronometro", _fuente)
        if _spec and _spec.loader:
            _mod = _ilu.module_from_spec(_spec)
            _spec.loader.exec_module(_mod)
            _mod.instalar_cronometro(_ruta)
    except BaseException:
        pass  # el puente es invisible: nada a stdout/stderr, veredicto intacto
    _sys.path[:] = _camino
    for _n in set(_sys.modules) - _previos:
        if (getattr(_sys.modules[_n], "__file__", None) or "").startswith(_raiz):
            del _sys.modules[_n]
'''


# TESTS-SIN-CARGA (G-386, M-418): el puente del cronómetro del gate inyecta
# estas variables (más su directorio en PYTHONPATH) en el proceso de la suite.
# Si un subproceso las hereda, `instalar_cronometro` ve la marca y no escribe
# el JSONL (FileNotFoundError), y el `sitecustomize` importa módulos desde la
# skill instalada en casa del usuario en vez del checkout bajo prueba. UN solo
# punto limpia las variables para todos esos hijos. El 380 de main hace lo
# mismo en `scripts/tests/__init__.py`: aquí no se duplica esa limpieza, este
# helper es para el entorno QUE ENTREGA EL FIXTURE a sus propios hijos.
_VARIABLES_GATE = ("SCRUM_TEST_CRONOMETRO_INSTALADO", "SCRUM_TEST_DURACIONES",
                   "SCRUM_TEST_FUENTE_CRONOMETRO")


def _es_puente(componente):
    """¿Es este directorio del PYTHONPATH el `sitecustomize` del puente?"""
    try:
        texto = (Path(componente) / "sitecustomize.py").read_text(encoding="utf-8")
    except (OSError, UnicodeError):
        return False
    return "SCRUM_TEST_DURACIONES" in texto and "instalar_cronometro" in texto


def entorno_limpio(base=None, *, skill=None, home=None):
    """Entorno sin las variables del gate para los subprocesos del fixture.

    `base` deja al llamador reintroducir solo lo suyo (p. ej. el
    `SCRUM_TEST_DURACIONES` propio del test del cronómetro). `skill` y `home`
    fijan en el mismo punto la raíz de skills y HOME, como en install (M-418).
    Del PYTHONPATH se quita SOLO el directorio del `sitecustomize` del puente:
    el gate incremental necesita su propio componente (`scripts/tests`) para
    importar los módulos que selecciona.
    """
    entorno = dict(os.environ if base is None else base)
    for nombre in _VARIABLES_GATE:
        entorno.pop(nombre, None)
    pythonpath = entorno.get("PYTHONPATH")
    if pythonpath:
        partes = [p for p in pythonpath.split(os.pathsep) if p and not _es_puente(p)]
        if partes:
            entorno["PYTHONPATH"] = os.pathsep.join(partes)
        else:
            entorno.pop("PYTHONPATH", None)
    if skill is not None:
        entorno["SCRUM_SKILL"] = str(skill)
    if home is not None:
        entorno["HOME"] = str(home)
    return entorno


def lento(motivo):
    """Declara un test (o clase) que espera un proceso de verdad.

    El motivo dice por qué no cabe en el presupuesto de 10 ms. Lo lee el gate
    con `es_lento`, sin ejecutar el test.
    """
    if not motivo or not str(motivo).strip():
        raise ValueError("lento('motivo'): el motivo es obligatorio")

    def decorar(obj):
        obj._lento = str(motivo).strip()
        return obj
    return decorar


def es_lento(obj):
    """Motivo del marcador `lento`, o None (método, clase o función)."""
    return getattr(obj, "_lento", None)


class RelojSimulado:
    """Reloj que avanza cuando se le dice, sin `time.sleep` real."""

    def __init__(self, inicio=0.0):
        self._ahora = float(inicio)

    def ahora(self):
        return self._ahora

    def avanzar(self, segundos):
        self._ahora += float(segundos)

    def dormir(self, segundos):
        """Duerme simuladamente: mueve el reloj, no duerme el proceso."""
        self.avanzar(segundos)

    def esperar(self, listo, tope, paso=1.0):
        """Espera a que `listo()` sea verdad con tope, sin dormir de verdad."""
        limite = self._ahora + float(tope)
        while not listo() and self._ahora < limite:
            self.avanzar(min(float(paso), limite - self._ahora))
        return bool(listo())


def reloj_simulado(inicio=0.0):
    return RelojSimulado(inicio)


# IMPORT-SIN-EFECTOS: un solo hijo por llamada, sobre una copia de `scripts/`
# sin tests, sin cachés y sin config. El guard de protocolo deja lanzar
# procesos solo a una clase `@integracion`, y el proceso sale de aquí (el
# fixture común), no del test: `procesos_permitidos.txt` no se toca.
_HIJO_IMPORTAR = '''\
import contextlib, importlib, io, json, sys
sys.path.insert(0, sys.argv[1])
fallos = {}
for nombre in json.loads(sys.argv[2]):
    try:
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            importlib.import_module(nombre)
    except BaseException as exc:
        lineas = [linea for linea in str(exc).splitlines() if linea.strip()]
        fallos[nombre] = "%s: %s" % (type(exc).__name__, lineas[-1] if lineas else "")
print("IMPORTAR_AISLADO=" + json.dumps(fallos, sort_keys=True))
'''

# Variables que harían resolver la config fuera de la copia: la gestión
# instalada, su alias, el aislamiento del propio chokepoint de la suite y el
# registro de PM/sesiones del adapter. Sin ellas el hijo ve solo su temporal.
_VARIABLES_AISLAMIENTO = ("SCRUM_GESTION", "GESTION", "SCRUM_TEST_REPO",
                          "SCRUM_TEST_GESTION_DIR")


def importar_aislado(modulos, extra=None):
    """Importa `modulos` en UN hijo python sobre una copia desnuda de scripts/.

    `extra` mapea nombre de módulo → código fuente para sondas escritas por el
    test dentro de la copia. Devuelve `{modulo: "TipoError: última línea"}` solo
    de los que fallan. El temporal se borra antes de devolver.
    """
    origen = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix="importar-aislado-") as temporal:
        copia = Path(temporal) / "scripts"
        shutil.copytree(origen, copia,
                        ignore=shutil.ignore_patterns("tests", "__pycache__", "*.pyc"))
        for nombre, fuente in (extra or {}).items():
            (copia / f"{nombre}.py").write_text(fuente, encoding="utf-8")
        entorno = entorno_limpio()
        for clave in list(entorno):
            if (clave in _VARIABLES_AISLAMIENTO or clave.startswith("AGENT_RELAY_")):
                entorno.pop(clave, None)
        corrida = subprocess.run(
            [sys.executable, "-I", "-c", _HIJO_IMPORTAR, str(copia),
             json.dumps(list(modulos) + list((extra or {})))],
            cwd=temporal, env=entorno, capture_output=True, text=True, timeout=10)
        lineas = [linea[len("IMPORTAR_AISLADO="):] for linea in corrida.stdout.splitlines()
                  if linea.startswith("IMPORTAR_AISLADO=")]
        if not lineas:
            raise AssertionError(f"el hijo no informó: rc={corrida.returncode} "
                                 f"stdout={corrida.stdout!r} stderr={corrida.stderr!r}")
        return json.loads(lineas[-1])
