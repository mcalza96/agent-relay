"""Puente por alias: un módulo viejo y su reemplazo son EL MISMO módulo.

Cada puente futuro es una sola línea ejecutable:

    from core.bridge import alias; alias(__name__)

`sys.modules[viejo]` queda apuntando al módulo nuevo, así que los parches
por cadena (`mock.patch("viejo.X")`) y por objeto siguen alcanzando al código,
y `python3 <viejo>.py` sigue corriendo desde cualquier cwd: en ese caso se
llama al `main()` del nuevo con el mismo argv y el mismo código de salida.
"""
from __future__ import annotations

import ast
import importlib
import sys
from pathlib import Path

from core.layout import MODULES


def _llamada_alias(nodo) -> bool:
    """¿Es `alias(__name__)` (sin palabras clave y con ese único argumento)?"""
    if not isinstance(nodo, ast.Call):
        return False
    func = nodo.func
    nombre = (func.attr if isinstance(func, ast.Attribute)
              else func.id if isinstance(func, ast.Name) else "")
    return (nombre == "alias" and not nodo.keywords and len(nodo.args) == 1
            and isinstance(nodo.args[0], ast.Name)
            and nodo.args[0].id == "__name__")


def es_puente(texto: str) -> bool:
    """El AST del archivo es solo imports y, al final, `alias(__name__)`."""
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return False
    if not arbol.body or not _llamada_alias(arbol.body[-1].value if
                                            isinstance(arbol.body[-1], ast.Expr)
                                            else None):
        return False
    return all(isinstance(n, (ast.Import, ast.ImportFrom))
               for n in arbol.body[:-1])


def destino_de(viejo: str, tabla=None) -> str:
    """Nombre importable del módulo nuevo (`harness` para el puerto)."""
    paquete, nuevo = (tabla if tabla is not None else MODULES)[viejo]
    return paquete if nuevo == "__init__" else f"{paquete}.{nuevo}"


def _archivo_del_llamador():
    """__file__ del módulo que ejecutó `alias` (el puente de una línea)."""
    try:
        return sys._getframe(2).f_globals.get("__file__")
    except ValueError:
        return None


def alias(viejo, *, tabla=None, importar=None, argv=None, salir=None):
    """Registra el alias o, si el archivo corre como `__main__`, delega en main.

    Los parámetros con valor por defecto son puntos de inyección para los
    candados (módulos de juguete y captura del código de salida). Si el nombre
    no está en la tabla —cargar el puente con `spec_from_file_location` bajo un
    nombre sintético— se resuelve por el stem del `__file__` del puente.
    """
    tabla = MODULES if tabla is None else tabla
    importar = importlib.import_module if importar is None else importar
    como_script = viejo == "__main__"
    argv = argv if argv is not None else sys.argv
    if como_script:
        viejo = Path(argv[0]).stem
    if viejo not in tabla:
        archivo = _archivo_del_llamador()
        candidato = Path(archivo).stem if archivo else ""
        if candidato not in tabla:
            raise ValueError(
                f"puente {archivo or '<sin __file__>'}: ni {viejo!r} ni su stem "
                f"{candidato!r} están en la tabla de módulos")
        viejo = candidato
    modulo = importar(destino_de(viejo, tabla))
    if como_script:
        rc = modulo.main(list(argv[1:]))
        (salir or sys.exit)(rc if isinstance(rc, int) else 0)
    sys.modules[viejo] = modulo
    return modulo
