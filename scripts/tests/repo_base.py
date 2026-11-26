"""Un repo git base por proceso; cada test lo clona en vez de hacer `git init`.

La plantilla se arma una vez (init, config y commit inicial). Cada clon es un
`cp -cR` (APFS copy-on-write: un syscall, sin recorrer el árbol); si el FS no
clona, cae a una copia normal. Un commit en un clon nunca aparece en otro:
cada clon tiene su propio `.git`.
"""
import shutil
import subprocess
import tempfile
from pathlib import Path

_TEMPS = []
_BASE = None
_SHA = None


def ejecutar(repo, *args):
    return subprocess.run(['git', '-C', str(repo), *args], check=True,
                          capture_output=True, text=True).stdout.strip()


def plantilla():
    """Par (repo, sha) de la plantilla del proceso; lo construye el primer uso."""
    global _BASE, _SHA
    if _BASE is None:
        temp = tempfile.TemporaryDirectory(prefix='repo-base-')
        base = Path(temp.name) / 'repo'
        base.mkdir()
        ejecutar(base, 'init', '-q', '-b', 'main')
        ejecutar(base, 'config', 'user.email', 'fixture@example.test')
        ejecutar(base, 'config', 'user.name', 'Fixture')
        ejecutar(base, 'config', 'core.hooksPath', '/dev/null')
        (base / '.gitignore').write_text('node_modules/\n')
        ejecutar(base, 'add', '.gitignore')
        ejecutar(base, 'commit', '-qm', 'Base')
        _BASE, _SHA = base, ejecutar(base, 'rev-parse', 'HEAD')
        _TEMPS.append(temp)
    return _BASE, _SHA


def copiar(origen, destino):
    """Clon aislado de `origen` en `destino` (puede existir y tener archivos)."""
    destino = Path(destino)
    destino.mkdir(parents=True, exist_ok=True)
    if subprocess.run(['cp', '-cR', str(Path(origen)) + '/.', str(destino) + '/'],
                      capture_output=True).returncode == 0:
        return
    shutil.rmtree(destino / '.git', ignore_errors=True)
    shutil.copytree(origen, destino, symlinks=True, dirs_exist_ok=True)


def clonar(destino):
    """Copia aislada de la plantilla en `destino`; devuelve el SHA base."""
    base, sha = plantilla()
    copiar(base, destino)
    return sha
