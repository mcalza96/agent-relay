"""Primitivas del turno y del relay en capa 0 (RUST-50 bridge).

La composición del argv vive en `relay motor` ahora (`argv.relay`): este
módulo solo resuelve rutas y entorno localmente y delega la forma. Misma API.
"""
from __future__ import annotations

import ast
import importlib
import os
import re
import shlex
import zipfile
from pathlib import Path

from core import main as refmain
from core import paths as _paths
from core import roles
from core import rust_puente as _puente
from core.bridge import destino_de, es_puente
from core.consumer import _pyz_relay as _pyz, _ruta_relay as ruta, invoca_relay as invoca
from core.layout import MODULES


# --- resolución del ejecutable (antes en cli/relay.py) ----------------------

def resuelve(proyecto=None) -> list:
    """argv para invocar relay en PROYECTO (punto único, DIST-MODO)."""
    if proyecto is None:
        return ["python3", str(ruta())]
    import core.config as gestion
    if gestion.modo_relay(str(proyecto)) != "binario":
        return ["python3", os.environ.get("RELAY_PY") or str(ruta())]
    pyz = gestion.ruta_binario(str(proyecto))
    if not Path(pyz).is_file():
        raise ValueError("modo binario sin %s: instala con el pyz" % pyz)
    return ["python3", str(pyz)]


def cita(modulo: str, *args: str) -> str:
    """`invoca()` citado para shell (textos que lee un agente)."""
    local = invoca(modulo, *args)
    if local is None:  # sin relay instalable: misma falla que antes
        return shlex.join(local)
    argv = _puente.llamar(
        "motor", {"op": "argv.relay", "ruta": local[1],
                  "modulo": modulo, "args": list(args)})["argv"]
    return shlex.join(argv or local)


def cita_para(proyecto, modulo: str, *args: str) -> str:
    """`resuelve()` citado para shell (textos que lee un agente)."""
    base = resuelve(proyecto)
    argv = _puente.llamar(
        "motor", {"op": "argv.relay", "ruta": base[1],
                  "modulo": modulo, "args": list(args)})["argv"]
    return shlex.join(argv or [*base, modulo, *args])


# --- descubrimiento de módulos (antes en cli/relay.py) ----------------------

def _declara_main(texto):
    try:
        arbol = ast.parse(texto)
    except (SyntaxError, ValueError):
        return False
    return any(isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef))
               and nodo.name == refmain.NOMBRE for nodo in arbol.body)


def _despachable(texto, nombre=None):
    """Declara main, o es puente cuyo destino declara main (R2, M-4926)."""
    if _declara_main(texto):
        return True
    if not es_puente(texto):
        return False
    try:
        fuente = _lee_modulo(destino_de(nombre))
    except (KeyError, TypeError):
        return True
    return fuente is not None and _declara_main(fuente)


def _fuente_real(nombre, texto):
    """Si el `.py` es un puente, entrega el fuente de su destino (R2/M-64843)."""
    if texto is None:
        return None
    if es_puente(texto):
        try:
            return _lee_modulo(destino_de(nombre)) or texto
        except (KeyError, TypeError):
            pass
    return texto


def _nombre_despacho(nombre):
    """Nombre importable para `import_module`: destino si el viejo ya no está."""
    if nombre in MODULES and _lee_modulo(nombre) is None:
        return destino_de(nombre)
    return nombre


def _texto_despacho(nombre):
    """Texto que se inspecciona: el fuente real, nunca el alias del puente."""
    texto = _fuente_real(nombre, _lee_modulo(nombre))
    if texto is None and nombre in MODULES:
        return _lee_modulo(destino_de(nombre))
    return texto


def _fuentes():
    """Pares (nombre, texto) de cada módulo declarado o `.py` suelto."""
    base = ruta().parent
    if base.is_dir():
        sueltos = {p.stem for p in base.glob("*.py")}
    else:
        sueltos = set()
        pyz = _pyz()
        if pyz is not None:
            with zipfile.ZipFile(str(pyz)) as z:
                sueltos = {n[:-3] for n in z.namelist()
                           if "/" not in n and n.endswith(".py")}
    candidatos = sueltos | {c for c in MODULES if "." not in c}
    for nombre in sorted(candidatos):
        texto = _texto_despacho(nombre)
        if texto is not None:
            yield nombre, texto


def modulos() -> dict:
    """Nombre -> módulo de `scripts/` con `main()`, sin `relay`."""
    return {nombre: nombre for nombre, texto in _fuentes()
            if nombre != "relay" and _despachable(texto, nombre)}


def _lee_modulo(nombre):
    """Texto de un módulo por su nombre importable, en checkout o zipapp."""
    relativo = nombre.replace(".", "/") + ".py"
    base = ruta().parent
    if base.is_dir():
        try:
            return (base / relativo).read_text(encoding="utf-8")
        except OSError:
            return None
    pyz = _pyz()
    if pyz is not None:
        try:
            with zipfile.ZipFile(str(pyz)) as z:
                return z.read(relativo).decode("utf-8")
        except (KeyError, UnicodeDecodeError, zipfile.BadZipFile):
            return None
    return None


def _lee_fuente(nombre):
    """Texto de un solo `.py` junto al relay, o None si no se lee."""
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", nombre or ""):
        return None
    if nombre == _paths.ruta_vieja("relay").stem:
        return None
    return _texto_despacho(nombre)


# --- identidad y ancla (antes en cli/relay.py) ------------------------------

def linea_turno() -> str | None:
    """La línea del turno, leída en un solo lugar."""
    return os.environ.get("PM_LINE", "").strip() or None


def identidad_turno(buzon: str, linea: str | None = None):
    """Fija la identidad mientras se compone el ancla y la restaura al salir."""
    import contextlib
    previos = {k: os.environ.get(k) for k in ("AGENT_RELAY_BUZON", "PM_LINE")}

    @contextlib.contextmanager
    def _contexto():
        try:
            os.environ["AGENT_RELAY_BUZON"] = buzon
            if linea:
                os.environ["PM_LINE"] = str(linea)
            else:
                os.environ.pop("PM_LINE", None)
            yield
        finally:
            for clave, valor in previos.items():
                if valor is None:
                    os.environ.pop(clave, None)
                else:
                    os.environ[clave] = valor
    return _contexto()


def _modulo_anclas():
    """El módulo que sabe imprimir anclas, descubierto por su fuente."""
    for nombre, texto in _fuentes():
        if "def anchor(" in texto:
            return importlib.import_module(_nombre_despacho(nombre))  # puente retirado: el destino
    raise LookupError("no hay módulo que imprima anclas")


def ancla_texto(proyecto=None) -> str:
    """El ancla del turno: proyecto y, si el entorno la da, su línea."""
    modulo = _modulo_anclas()
    root = str(Path(proyecto).resolve()) if proyecto else os.getcwd()
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip()
    linea = linea_turno()
    if linea:
        return modulo.anchor(root, linea)
    if roles.es_pm(buzon, root):
        return modulo.anchor_pm(root, buzon)
    return modulo.anchor(root)


def raiz_pendientes(proyecto=None) -> str:
    """La carpeta `inbox` de la gestión, derivada de la raíz del proyecto."""
    import core.config as gestion
    base = Path(proyecto).resolve() if proyecto else Path.cwd()
    nombres = gestion._nombres_config()
    for candidata in (base, *base.parents):
        if any((candidata / nombre).is_file() for nombre in nombres):
            return gestion.inbox_root(str(candidata))
    return gestion.inbox_root(str(base))
