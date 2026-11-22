"""Puerto de harness: contrato y matriz declarativa de capacidades.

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

import ast
import importlib.util
import os
import re
import subprocess
import sys
from datetime import datetime, timezone

# Capacidades declarables. BASICA cubre sesiones/encontrar/estado/enviar
# (con `muerta` informada por el adapter); cada grupo sigue a su primitiva.
BASICA = "basica"
HISTORIAL = "historial"
INTERRUMPIR = "interrumpir"
PREGUNTAS = "preguntas"
BORRAR = "borrar"
LANZAR = "lanzar"
GUARD = "guard"
ENTORNO = "entorno"
PERMISOS_RESUME = "permisos-resume"
MODELO_POR_ROL = "modelo-por-rol"
CUOTA = "cuota"
ANCLA_COMPACTACION = "ancla-compactacion"

CONOCIDAS = frozenset({BASICA, HISTORIAL, INTERRUMPIR, PREGUNTAS, BORRAR, LANZAR, GUARD,
                       ENTORNO, PERMISOS_RESUME, MODELO_POR_ROL, CUOTA, ANCLA_COMPACTACION})
TODAS = frozenset(CONOCIDAS)

def estado_pendiente(ticket):
    return {"estado": "pendiente", "ticket": ticket}

def estado_verificado(fecha, evidencia):
    return {"estado": "verificado", "fecha": fecha, "evidencia": evidencia}

class Matriz(dict):
    """Mapa total; la pertenencia conserva compatibilidad con el contrato ejecutable."""
    def __contains__(self, capacidad):
        return dict.__contains__(self, capacidad) and self[capacidad]["estado"] == "verificado"

def matriz(pendientes=None, evidencia="contrato local; sin binario externo"):
    pendientes = pendientes or {}
    return Matriz({
        cap: estado_pendiente(pendientes[cap]) if cap in pendientes else
        estado_verificado("2026-11-22", evidencia)
        for cap in CONOCIDAS
    })

def validar_matriz(modulo, nombre="adapter"):
    matriz = getattr(modulo, "CAPACIDADES", None)
    if not isinstance(matriz, dict) or set(matriz) != set(CONOCIDAS):
        raise ValueError(f"{nombre}: CAPACIDADES debe declarar todas las capacidades conocidas")
    for capacidad, registro in matriz.items():
        if not isinstance(registro, dict) or registro.get("estado") not in {
                "verificado", "no-soporta", "pendiente"}:
            raise ValueError(f"{nombre}.{capacidad}: estado invalido")
        if registro["estado"] == "pendiente" and not registro.get("ticket"):
            raise ValueError(f"{nombre}.{capacidad}: pendiente requiere ticket")
        if registro["estado"] == "verificado" and not (registro.get("fecha") and registro.get("evidencia")):
            raise ValueError(f"{nombre}.{capacidad}: verificado requiere fecha y evidencia")
        if registro["estado"] == "no-soporta" and not registro.get("motivo"):
            raise ValueError(f"{nombre}.{capacidad}: no-soporta requiere motivo")
    return matriz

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
    matriz = validar_matriz(mod, nombre)
    caps = frozenset(k for k, v in matriz.items() if v["estado"] in ("verificado", "no-soporta"))
    if not caps <= CONOCIDAS:
        raise ValueError(f"{nombre}: capacidades desconocidas {sorted(caps - CONOCIDAS)}")
    if not callable(getattr(mod, "crear", None)):
        raise ValueError(f"{nombre}: harness.py sin crear(root, capacidades=None)")
    return mod

def matriz_texto(dir_adapters):
    nombres = adaptadores(dir_adapters)
    capacidades = sorted(CONOCIDAS)
    mods = {n: cargar(dir_adapters, n) for n in nombres}
    filas = ["capacidad | " + " | ".join(nombres)]
    for cap in capacidades:
        filas.append(cap + " | " + " | ".join(
            mods[n].CAPACIDADES[cap]["estado"] +
            ((" " + mods[n].CAPACIDADES[cap]["ticket"])
             if mods[n].CAPACIDADES[cap]["estado"] == "pendiente" else "")
            for n in nombres))
    return "\n".join(filas)

def verificar(nombre, dir_adapters):
    mod = cargar(dir_adapters, nombre)
    if nombre not in adaptadores(dir_adapters):
        raise ValueError(f"verificar no tiene humo real para {nombre}")
    cmd = [nombre, "--version"]
    proceso = subprocess.run(cmd, text=True, capture_output=True)
    salida = (proceso.stdout + proceso.stderr).strip()
    fecha = datetime.now(timezone.utc).isoformat(timespec="seconds")
    print(f"fecha: {fecha}")
    print(f"comando: {' '.join(cmd)}")
    print(f"version: {salida}")
    print(f"resultado: {'OK' if proceso.returncode == 0 and salida else 'FALLO'} (rc={proceso.returncode})")
    if proceso.returncode:
        return 1
    return 0

def exigir_capacidades_nuevas(base_source, head_source, adapter_sources):
    """La compuerta exige declarar completas las capacidades recién añadidas al puerto."""
    def conocidas(fuente):
        valores = dict(re.findall(r'^([A-Z_]+) = "([^"]+)"$', fuente, re.M))
        bloque = re.search(r"CONOCIDAS = frozenset\(\{(.*?)\}\)", fuente, re.S)
        return {valores[n] for n in re.findall(r"\b[A-Z_]+\b", bloque.group(1))
                if n in valores} if bloque else set()
    nuevas = conocidas(head_source) - conocidas(base_source)
    if not nuevas:
        return
    valores = dict(re.findall(r'^([A-Z_]+) = "([^"]+)"$', head_source, re.M))
    constantes = {v: k for k, v in valores.items() if v in nuevas}
    for nombre, fuente in adapter_sources.items():
        arbol = ast.parse(fuente)
        asignacion = next((n.value for n in arbol.body
                           if isinstance(n, ast.Assign)
                           and any(isinstance(t, ast.Name) and t.id == "CAPACIDADES"
                                   for t in n.targets)), None)
        pendientes = set()
        if isinstance(asignacion, ast.Call) and len(asignacion.args) > 1:
            segundo = asignacion.args[1]
            if isinstance(segundo, ast.Dict):
                for clave in segundo.keys:
                    if isinstance(clave, ast.Attribute):
                        pendientes.add(clave.attr)
        incompletas = sorted(c for c in nuevas if constantes.get(c) in pendientes)
        if incompletas:
            raise ValueError(f"{nombre}: capacidades nuevas pendientes: {', '.join(incompletas)}")

def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    base = os.path.abspath(os.path.join(os.path.dirname(__file__), "../adapters"))
    if argv in (["--help"], ["-h"]):
        print("uso: relay harness matriz | relay harness verificar <harness>")
        return 0
    if argv == ["matriz"]:
        print(matriz_texto(base))
        return 0
    if len(argv) == 2 and argv[0] == "verificar":
        try:
            return verificar(argv[1], base)
        except (OSError, ValueError, LookupError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 1
    print("uso: relay harness matriz | relay harness verificar <harness>", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
