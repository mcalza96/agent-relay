from pathlib import Path
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

# r2 (rojo-sin-fix): el descubrimiento por ruta mete los paquetes `dist` de
# tests en sys.path y tapan el namespace `dist` de scripts/, del que `install`
# reexporta. Restauramos las rutas reales antes de importar produccion; bajo
# `discover -s scripts/tests` este bloque no cambia nada.
sys.modules.pop("dist", None)
sys.path[:] = [p for p in sys.path if not p.endswith(("/dist", "/integration", "/unit"))]
_RAIZ_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, _RAIZ_TESTS)                   # scripts/tests -> integracion
sys.path.insert(0, os.path.dirname(_RAIZ_TESTS))  # scripts -> dist.install

from integracion import salta_en_rapido
from worktree_fixture import lento

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
import install
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

SKILL = str(Path(__file__).resolve().parents[4])


def corre_node(temp, code, env=None, cwd=None, check=True):
    """Node de verdad, lanzado fuera del método de test (T1)."""
    return subprocess.run(['node', '--input-type=module', '-e', code, temp],
                          env=env, cwd=cwd, check=check)


def corre_imports_checkout(project, env):
    """Intérprete que importa desde el checkout, fuera del test (T1)."""
    return subprocess.run(
        [sys.executable, '-c',
         'import inbox, gestion; print(inbox.pause.__code__.co_filename); '
         'print(gestion.__file__)'],
        cwd=project/'scripts', env=env, capture_output=True, text=True, check=True)


def inicia_repo_git(temp):
    """Inicializa el repo del guard fuera del test (T1)."""
    subprocess.run(["git", "init", "-q", temp], check=True)


@salta_en_rapido
class InstallTest(unittest.TestCase):
    @lento("instala y lanza node y un intérprete de verdad")
    def test_instala_carga_skill_y_rechaza_copia(self):
        from worktree_fixture import entorno_limpio
        # HOME y raíz de skills del test, antes del `with` para no reindentar (ni
        # borrar) ningún assert: ni ~/.claude ni la skill instalada pueden
        # ganarle al checkout bajo prueba (G-386, M-418). addCleanup restaura siempre.
        temporal_home = tempfile.TemporaryDirectory()
        self.addCleanup(temporal_home.cleanup)
        parche = mock.patch.dict(os.environ,
                                 {"HOME": temporal_home.name, "SCRUM_SKILL": SKILL})
        parche.start()
        self.addCleanup(parche.stop)
        with tempfile.TemporaryDirectory() as temp:
            project = Path(temp)
            self.assertEqual(install.install(project), [])
            self.assertEqual(install.install(project, check=True), [])
            env = entorno_limpio(skill=SKILL, home=temp)
            code = '''import { pathToFileURL } from 'node:url';
for (const name of ['inbox', 'guard']) {
  const { default: plugin } = await import(pathToFileURL(`${process.argv[1]}/.opencode/plugin/${name}.js`));
  if (plugin.id !== `scrum-kanban-agents.${name}` || typeof plugin.setup !== 'function') process.exit(1);
}'''
            corre_node(temp, code, env)
            result = corre_imports_checkout(project, env)
            self.assertIn(str(Path(SKILL, 'scripts/inbox.py')), result.stdout)
            self.assertIn(str(Path(SKILL, os.path.relpath(script("gestion"), SKILL))), result.stdout)
            # Una copia que vuelve a aparecer debe fallar, aunque la función sea idéntica.
            path = project/'.opencode/plugin/inbox.js'
            path.write_text(Path(SKILL, 'adapters/opencode/inbox.js').read_text())
            self.assertIn('.opencode/plugin/inbox.js', install.install(project, check=True))
            self.assertIn('.opencode/plugin/inbox.js', install.install(project))

    @lento("install.install recorre y copia la skill real en el filesystem")
    def test_rechaza_replicas_en_gestion(self):
        with tempfile.TemporaryDirectory() as temp:
            project = Path(temp)
            install.install(project)
            (project/".scrum.toml").write_text('gestion = "gestion"\n')
            replica = project/"gestion/adapters/opencode/wake.py"
            replica.parent.mkdir(parents=True)
            replica.write_text("# réplica obsoleta")
            self.assertIn(str(replica), install.install(project, check=True))

    @lento("guard.js corre con node y git reales")
    def test_guard_sin_location_protege_proyecto_explicito(self):
        with tempfile.TemporaryDirectory() as temp:
            inicia_repo_git(temp)
            code = """import {crear} from '""" + str(Path(SKILL, "adapters/opencode/guard.js")) + """';
let before;
await crear(process.argv[1]).setup({tool:{hook: async(name, fn) => {if(name === 'execute.before') before=fn;}}});
try { await before({tool:'shell', input:{command:'git stash'},sessionID:'test'}); process.exit(1); }
catch(e) { if(!e.message.includes('bloqueado: git-stash')) throw e; }
"""
            proc = corre_node(temp, code, cwd="/tmp", check=False)
            self.assertEqual(proc.returncode, 0, "el guard debe bloquear git stash fuera del proyecto")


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
