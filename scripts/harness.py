"""Puerto de harness: contrato entre el nucleo (scripts/) y los adapters (paso 2 HARNESS-PUERTO).

El nucleo decide la politica (que es un turno trabado, cuando cancelar una
pregunta, cuando borrar, a quien avisar); el adapter ejecuta cada primitiva
en su harness. Un adapter es `adapters/<nombre>/harness.py` con dos
atributos de modulo:

- `CAPACIDADES`: subconjunto de las conocidas aqui.
- `crear(root, capacidades=None)`: devuelve un objeto con las 10 primitivas.

Lo que un harness no puede hacer lo declara ausente: llamar a una primitiva
sin su capacidad falla con `NoSoportado`, y el nucleo lo trata como "no
soportado" y lo dice en el log. Nunca se finge. `estado` siempre informa
`muerta`: solo el adapter sabe si el proceso existe.

Extiende el embrion existente (`despertar.driver_de(harness)` localiza el
driver por datos, nunca por literal; la triada
encontrar_sesion/sesion_ocupada/entregar_aviso sigue viva en cada driver):
este modulo fija las firmas y las capacidades para que el paso 3
(WAKE-PUERTO) pase la vigilancia al nucleo contra el puerto.

Solo stdlib. No nombra ningun harness.
"""
from __future__ import annotations

import importlib.util
import os
import re

# Capacidades declarables. BASICA cubre sesiones/encontrar/estado/enviar
# (con `muerta` informada por el adapter); cada grupo sigue a su primitiva.
BASICA = "basica"
HISTORIAL = "historial"
INTERRUMPIR = "interrumpir"
PREGUNTAS = "preguntas"
BORRAR = "borrar"
LANZAR = "lanzar"
GUARD = "guard"

CONOCIDAS = frozenset({BASICA, HISTORIAL, INTERRUMPIR, PREGUNTAS, BORRAR, LANZAR, GUARD})
TODAS = frozenset(CONOCIDAS)

ESTADOS = ("ocupada", "inactiva", "muerta")

_PRIMITIVA_CAPACIDAD = {
    "sesiones": BASICA,
    "encontrar": BASICA,
    "estado": BASICA,
    "enviar": BASICA,
    "ultimo_turno": HISTORIAL,
    "interrumpir": INTERRUMPIR,
    "preguntas": PREGUNTAS,
    "cancelar_pregunta": PREGUNTAS,
    "archivar": BORRAR,
    "borrar": BORRAR,
    "lanzar": LANZAR,
    "instalar_guard": GUARD,
}

NOMBRE_RE = re.compile(r"^[a-z][a-z0-9-]*$")


class NoSoportado(NotImplementedError):
    """El harness declara ausente esta capacidad: no se finge, se informa."""


class SesionOcupada(RuntimeError):
    """`enviar` a una sesion con turno en curso: el turno no se interfiere."""


class SesionMuerta(RuntimeError):
    """La sesion termino (lo informa el adapter): no acepta mas turnos."""


def exigir(capacidades, capacidad: str, primitiva: str) -> None:
    """Falla con NoSoportado si la capacidad no esta declarada."""
    if capacidad not in (capacidades or frozenset()):
        raise NoSoportado(f"{primitiva} requiere capacidad {capacidad!r} (no declarada)")


class Harness:
    """Base del contrato: cada primitiva exige su capacidad.

    Un adapter real hereda y ejecuta contra su harness; el falso
    (`adapters/falso/harness.py`) lo hace en memoria con TODAS.
    `root` es la carpeta del buzon; `capacidades` permite a los tests
    ejercer un adapter parcial (lo no declarado falla como no soportado).
    """

    CAPACIDADES = frozenset()

    def __init__(self, root: str, capacidades=None):
        self._root = os.path.abspath(root)
        self._capacidades = (frozenset(capacidades) if capacidades is not None
                             else frozenset(type(self).CAPACIDADES))

    @property
    def capacidades(self):
        return set(self._capacidades)

    def _pide(self, primitiva: str, root: str) -> None:
        if os.path.abspath(root) != self._root:
            raise ValueError(f"root {root!r} no es el de este harness ({self._root!r})")
        exigir(self._capacidades, _PRIMITIVA_CAPACIDAD[primitiva], primitiva)

    # -- basica -----------------------------------------------------------
    def sesiones(self, root: str) -> list:
        """Sesiones relay: dicts con id, rol, buzon, ticket, padre, directorio."""
        self._pide("sesiones", root)
        raise NoSoportado("sesiones")

    def encontrar(self, root: str, buzon: str):
        """El id de la sesion de ese buzon, o None."""
        self._pide("encontrar", root)
        raise NoSoportado("encontrar")

    def estado(self, sid: str) -> dict:
        """`{"estado": ocupada|inactiva|muerta, "desde": iso}`. La muerte la informa el adapter."""
        exigir(self._capacidades, BASICA, "estado")
        raise NoSoportado("estado")

    def enviar(self, sid: str, texto: str) -> bool:
        """Entrega un prompt a una sesion inactiva. Recibo: True = el aviso salio."""
        exigir(self._capacidades, BASICA, "enviar")
        raise NoSoportado("enviar")

    # -- historial --------------------------------------------------------
    def ultimo_turno(self, sid: str) -> dict:
        """`{"prompt", "herramientas", "shell", "cuando"}`. Vale tambien sobre muerta."""
        exigir(self._capacidades, HISTORIAL, "ultimo_turno")
        raise NoSoportado("ultimo_turno")

    # -- control de turno -------------------------------------------------
    def interrumpir(self, sid: str) -> bool:
        """Corta el turno en curso. True si habia turno; False si ya estaba inactiva."""
        exigir(self._capacidades, INTERRUMPIR, "interrumpir")
        raise NoSoportado("interrumpir")

    # -- preguntas --------------------------------------------------------
    def preguntas(self, sid: str) -> list:
        """Forms abiertos: `[{"id", "texto", "desde"}]`. Cuando cancelar lo decide el nucleo."""
        exigir(self._capacidades, PREGUNTAS, "preguntas")
        raise NoSoportado("preguntas")

    def cancelar_pregunta(self, sid: str, qid: str) -> bool:
        """Cancela un form abierto. True si existia."""
        exigir(self._capacidades, PREGUNTAS, "cancelar_pregunta")
        raise NoSoportado("cancelar_pregunta")

    # -- archivo y borrado ------------------------------------------------
    def archivar(self, sid: str, destino: str) -> str:
        """Archiva la sesion y sus hijas en destino. Devuelve el destino."""
        exigir(self._capacidades, BORRAR, "archivar")
        raise NoSoportado("archivar")

    def borrar(self, sid: str) -> bool:
        """Borra la sesion y sus hijas. True si existia."""
        exigir(self._capacidades, BORRAR, "borrar")
        raise NoSoportado("borrar")

    # -- lanzamiento ------------------------------------------------------
    def lanzar(self, pedido: dict) -> str:
        """Arranca un dev en el worktree con el prompt. `pedido` trae buzon,
        rol, ticket, padre, directorio y prompt. Devuelve el sid."""
        exigir(self._capacidades, LANZAR, "lanzar")
        raise NoSoportado("lanzar")

    # -- guard ------------------------------------------------------------
    def instalar_guard(self, repo: str):
        """Engancha las reglas al harness. Devuelve como quedo instalado."""
        exigir(self._capacidades, GUARD, "instalar_guard")
        raise NoSoportado("instalar_guard")


def lanzar_proceso(pedido: dict, cmd: list, leer_sid) -> str:
    """Cuerpo común de `lanzar` para un harness que arranca un CLI con el prompt.

    La política pone en el pedido `ejecutar(cmd, prompt, directorio, al_ver, leer)`
    (corre el CLI, suelta el turno al primer id) y `al_observar(sid)` (el recibo).
    El adapter solo aporta `cmd` y cómo leer el id de una línea del stream.
    """
    vistos = []

    def al_ver(sid):
        vistos.append(sid)
        pedido["al_observar"](sid)

    _, err, code = pedido["ejecutar"](cmd, pedido["prompt"], pedido["directorio"], al_ver, leer_sid)
    if not vistos:
        raise RuntimeError(err or f"CLI terminó con código {code} sin sessionID")
    return vistos[0]


def adaptadores(dir_adapters: str) -> list:
    """Nombres con `harness.py` (el puerto implementado), ordenados."""
    out = []
    try:
        entradas = sorted(os.listdir(dir_adapters))
    except OSError:
        return out
    for nombre in entradas:
        if not NOMBRE_RE.match(nombre):
            continue
        ruta = os.path.join(dir_adapters, nombre, "harness.py")
        if os.path.isfile(ruta):
            out.append(nombre)
    return out


def cargar(dir_adapters: str, nombre: str):
    """Carga `adapters/<nombre>/harness.py` por ruta (sin importar `adapters`).

    El nombre viene de los datos (registro, CLI), nunca de un literal en el
    nucleo. Valida forma, `CAPACIDADES` (subconjunto de las conocidas) y
    `crear(root, capacidades=None)`.
    """
    if not NOMBRE_RE.match(nombre or ""):
        raise ValueError(f"harness invalido {nombre!r}")
    ruta = os.path.normpath(os.path.join(dir_adapters, nombre, "harness.py"))
    if not os.path.isfile(ruta):
        raise LookupError(f"sin puerto para {nombre!r} ({ruta})")
    modulo = "puerto_" + nombre.replace("-", "_")
    spec = importlib.util.spec_from_file_location(modulo, ruta)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    caps = frozenset(getattr(mod, "CAPACIDADES", frozenset()))
    if not caps <= CONOCIDAS:
        raise ValueError(f"{nombre}: capacidades desconocidas {sorted(caps - CONOCIDAS)}")
    if not callable(getattr(mod, "crear", None)):
        raise ValueError(f"{nombre}: harness.py sin crear(root, capacidades=None)")
    return mod
