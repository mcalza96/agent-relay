"""Puerto de harness: contrato y matriz declarativa de capacidades.

El nucleo decide la politica (que es un turno trabado, cuando cancelar una
pregunta, cuando borrar, a quien avisar); el adapter ejecuta cada primitiva
en su harness. Un adapter es `adapters/<nombre>/harness.py` con dos
atributos de modulo:

- `CAPACIDADES`: subconjunto de las conocidas aqui.
- `crear(root, capacidades=None)`: devuelve un objeto con las primitivas del contrato.

Lo que un harness no puede hacer lo declara ausente: llamar a una primitiva
sin su capacidad falla con `NoSoportado`, y el nucleo lo trata como "no
soportado" y lo dice en el log. Nunca se finge. `estado` siempre informa
`muerta`: solo el adapter sabe si el proceso existe.

Extiende el embrion (`despertar.driver_de(harness)` localiza el driver por
datos; la triada encontrar_sesion/sesion_ocupada/entregar_aviso sigue viva):
fija firmas y capacidades para pasar la vigilancia al nucleo por el puerto.

Solo stdlib, sin nombres de harness.
"""
from __future__ import annotations

import ast
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
from datetime import datetime, timezone

# Capacidades declarables. BASICA cubre sesiones/encontrar/estado/enviar
# (con `muerta` informada por el adapter) y `activas` (cupo del lanzador);
# cada grupo sigue a su primitiva.
BASICA = "basica"
HISTORIAL = "historial"
INTERRUMPIR = "interrumpir"
PREGUNTAS = "preguntas"
BORRAR = "borrar"
LANZAR = "lanzar"
LIBERAR = "liberar"
GUARD = "guard"
ENTORNO = "entorno"
PERMISOS_RESUME = "permisos-resume"
MODELO_POR_ROL = "modelo-por-rol"
CUOTA = "cuota"
ANCLA_COMPACTACION = "ancla-compactacion"

CONOCIDAS = frozenset({BASICA, HISTORIAL, INTERRUMPIR, PREGUNTAS, BORRAR, LANZAR, LIBERAR, GUARD,
                       ENTORNO, PERMISOS_RESUME, MODELO_POR_ROL, CUOTA, ANCLA_COMPACTACION})
TODAS = frozenset(CONOCIDAS)

# F1 (dueño 2026-11-22 16:5x): toda capacidad sin prueba real de ESA capacidad
# queda pendiente de HARNESS-MATRIZ-F2 (nombre literal, sin variantes).
TICKET_F2 = "HARNESS-MATRIZ-F2"
FECHA_EVIDENCIA = "2026-11-22"
# Raiz neutral para instalar el adapter en el candado estructural: `crear`
# solo guarda el path, no toca disco.
_RAIZ_CANDADO = os.path.abspath(os.sep)

# F2: la evidencia del humo por capacidad vive en la GESTION, nunca en el
# codigo. Una fila por (fecha, harness, version, capacidad, resultado,
# salida). Sin fila `ok` para la version actual, la capacidad no es
# `verificado` (el estado no se declara en el adapter).
RUTA_EVIDENCIA = "harness-verificacion.jsonl"
HUMO_CAPACIDADES = (LANZAR, BASICA, HISTORIAL, INTERRUMPIR, BORRAR)
FRASE_HUMO = "responde ok"
RESULTADO_OK = "ok"
RESULTADO_FALLO = "fallo"

# Candado: `verificado` exige evidencia concreta y re-ejecutable, nunca una
# frase comodín. Estas son las genéricas que el ticket prohíbe (y las que
# usaba la matriz anterior); cualquier adapter que las use rompe el contrato.
EVIDENCIA_GENERICA = (
    "contrato local", "adapter existente", "sin binario externo",
    "pruebas locales", "harness falso en memoria",
)


def evidencia_generica(evidencia):
    texto = (evidencia or "").lower()
    return any(m in texto for m in EVIDENCIA_GENERICA)


def estado_pendiente(ticket):
    return {"estado": "pendiente", "ticket": ticket}


def estado_verificado(fecha, evidencia):
    return {"estado": "verificado", "fecha": fecha, "evidencia": evidencia}


def verificadas(matriz):
    """Capacidades ejecutables: solo las declaradas `verificado`."""
    return frozenset(k for k, v in matriz.items() if v["estado"] == "verificado")


def matriz(pendientes=None, evidencia=None, fecha=FECHA_EVIDENCIA, *, estados=None):
    """Matriz total: verificado con evidencia concreta, salvo brechas.

    Sin evidencia real que cite, `verificado` falla al cargar. `estados` (F2)
    es el resultado leido de `.sesiones/harness-verificacion.jsonl`: sustituye
    el estado declarado de cada capacidad, asi que `verificado` no se decide
    aqui sino en la evidencia de la version del binario.
    """
    pendientes = pendientes or {}
    desconocidos = set(pendientes) - set(CONOCIDAS)
    if desconocidos:
        raise ValueError(f"pendientes desconocidos: {sorted(desconocidos)}")
    if any(cap not in pendientes for cap in CONOCIDAS) and not evidencia:
        raise ValueError("matriz con capacidades verificadas sin evidencia")
    if evidencia_generica(evidencia):
        raise ValueError(f"evidencia genérica en matriz: {evidencia!r}")
    resultado = {
        cap: estado_pendiente(pendientes[cap]) if cap in pendientes else
        estado_verificado(fecha, evidencia)
        for cap in sorted(CONOCIDAS)
    }
    for cap, registro in (estados or {}).items():
        if cap in resultado and isinstance(registro, dict):
            resultado[cap] = dict(registro)
    return resultado

def validar_matriz(modulo, nombre="adapter"):
    # F2: el adapter declara MATRIZ (estados) y CAPACIDADES (pertenencia).
    # El puerto ya no reasigna ninguno de los dos al cargar.
    matriz = getattr(modulo, "MATRIZ", None)
    if matriz is None:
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
        if registro["estado"] == "verificado" and evidencia_generica(registro.get("evidencia")):
            raise ValueError(f"{nombre}.{capacidad}: verificado con evidencia genérica")
        if registro["estado"] == "no-soporta" and not registro.get("motivo"):
            raise ValueError(f"{nombre}.{capacidad}: no-soporta requiere motivo")
    # Candado estructural (M-603): una capacidad `verificado` exige que la
    # clase del adapter sobrescriba CADA primitiva que el puerto asocia a esa
    # capacidad. Heredarla de Harness no implementa nada: declararla
    # ejecutable seria el `verificado` falso que F1 prohibe.
    crear = getattr(modulo, "crear", None)
    if callable(crear):
        clase = type(crear(_RAIZ_CANDADO))
        for capacidad, registro in matriz.items():
            if registro["estado"] != "verificado":
                continue
            for primitiva, cap in _PRIMITIVA_CAPACIDAD.items():
                if cap != capacidad:
                    continue
                propia = clase.__dict__.get(primitiva)
                base = Harness.__dict__.get(primitiva)
                if propia is None or propia is base:
                    raise ValueError(
                        f"{nombre}.{capacidad}: verificado exige sobrescribir "
                        f"{primitiva} (heredado de Harness, no implementado por el adapter)")
    return matriz

ESTADOS = ("ocupada", "inactiva", "muerta")

# ADAPTERS-EQUILIBRIO (D-41): cada primitiva pertenece a una capacidad y lleva
# su firma; agregarla, quitarla o cambiarla modifica la capacidad y obliga a
# todos los adapters a redeclararla. La leen la compuerta y el test, sin copia.
PRIMITIVAS = {
    BASICA: ("sesiones(root)", "encontrar(root, buzon)", "estado(sid)",
             "enviar(sid, texto)", "activas(root, entradas)"),
    HISTORIAL: ("ultimo_turno(sid)",),
    INTERRUMPIR: ("interrumpir(sid)",),
    PREGUNTAS: ("preguntas(sid)", "cancelar_pregunta(sid, qid)"),
    BORRAR: ("archivar(sid, destino)", "borrar(sid)"),
    LANZAR: ("lanzar(pedido)",),
    LIBERAR: ("liberar(sid, directorio)",),
    GUARD: ("instalar_guard(repo)",),
    ANCLA_COMPACTACION: ("compacto_desde(sid, ts)",),
    ENTORNO: (), PERMISOS_RESUME: (), MODELO_POR_ROL: (), CUOTA: (),
}
# Vista inversa para el contrato; el literal inicial mantiene `compacto_desde`
# en la blanca de `frontera`, que no ve las funciones del puerto como primitiva.
_PRIMITIVA_CAPACIDAD = {"compacto_desde": ANCLA_COMPACTACION}
_PRIMITIVA_CAPACIDAD.update({f.split("(")[0]: c for c, fs in PRIMITIVAS.items() for f in fs})

NOMBRE_RE = re.compile(r"^[a-z][a-z0-9-]*$")


class NoSoportado(NotImplementedError):
    """El harness declara ausente esta capacidad: no se finge, se informa."""


class SesionOcupada(RuntimeError):
    """`enviar` a una sesion con turno en curso: el turno no se interfiere."""


class SesionMuerta(RuntimeError):
    """La sesion termino (lo informa el adapter): no acepta mas turnos."""


class CuotaAgotada(RuntimeError):
    """El adapter reconocio una cuota agotada en la salida del CLI.

    el texto del proveedor vive solo en el adapter; aquí viaja ya parseada la
    hora de reanudación para que el núcleo decida la política sin know-how de
    ningún harness.
    """
    def __init__(self, salida: str, reanudar, harness: str | None = None):
        self.salida = salida
        self.reanudar = reanudar
        self.harness = harness
        super().__init__(f"cuota agotada en {harness or 'harness'}; se reanuda {reanudar}")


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

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """De los pedidos lanzados, los que este harness ve todavia vivos (cupo).

        Solo el adapter sabe si su proceso/rollout existe: el nucleo cuenta
        lo que devuelve y, ante error del puerto, cuenta el pedido.
        """
        self._pide("activas", root)
        raise NoSoportado("activas")

    # -- historial --------------------------------------------------------
    def ultimo_turno(self, sid: str) -> dict:
        """`{"prompt", "herramientas", "shell", "cuando"}`. Vale tambien sobre muerta."""
        exigir(self._capacidades, HISTORIAL, "ultimo_turno")
        raise NoSoportado("ultimo_turno")

    def detalle_sesion(self, sid: str) -> dict:
        """Turnos, contexto, tokens y herramientas de la sesión (solo lectura)."""
        exigir(self._capacidades, HISTORIAL, "detalle_sesion")
        raise NoSoportado("detalle_sesion")

    def trabajo_pendiente(self, sid: str):
        """`(job, ultima_ms)` si hay trabajo en segundo plano sin cierre.

        Base sin pendiente: cada adapter sobrescribe con SU tabla. No finge
        capacidad: el que no observa jobs avisa igual.
        """
        return None

    def commits(self, sid: str) -> list:
        """SHAs de commits que la sesion hizo, en orden; [] si no se observa ninguno.

        Base: sin commits observables. Cada adapter sobrescribe con SU tabla
        si su harness la tiene. El que no observa commits avisa igual, sin shas.
        """
        return []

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

    # -- liberacion -------------------------------------------------------
    def liberar(self, sid: str, directorio: str):
        """Libera el estado del harness para que no levante procesos muertos.

        Base sin efecto: `verificado` solo si se sobrescribe, `no-soporta`
        con motivo, nunca `pendiente` (D-41).
        """
        return None

    # -- cuota ------------------------------------------------------------
    def cuota_agotada(self, salida: str, ahora=None) -> datetime | None:
        """Hora de reanudación si `salida` es un aviso de cuota de este harness.

        Base: no reconoce ningún mensaje. Cada adapter sobrescribe con SU texto
        y con la hora que él sepa leer (o el umbral por defecto). El núcleo no
        nombra ningún proveedor: solo recibe `datetime | None`.
        """
        return None

    # -- guard ------------------------------------------------------------
    def instalar_guard(self, repo: str):
        """Engancha las reglas al harness. Devuelve como quedo instalado."""
        exigir(self._capacidades, GUARD, "instalar_guard")
        raise NoSoportado("instalar_guard")


def vivas_por_estado(h, root: str, entradas: list[dict]) -> list[dict]:
    """Cupo del puerto: solo `ocupada` consume; `inactiva`/`muerta` libera y un
    id inobservable cuenta (falla cerrado). Cada adapter lo llama desde su
    `activas`: la regla vive aquí, no copiada. `estado` sigue siendo la
    primitiva que cada adapter sobrescribe (candado HARNESS-MATRIZ).
    """
    h._pide("activas", root)
    vivos = []
    for entry in entradas:
        try:
            estado = h.estado(entry.get("session"))["estado"]
        except Exception:
            vivos.append(entry)
            continue
        if estado == "ocupada":
            vivos.append(entry)
    return vivos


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

    out, err, code = pedido["ejecutar"](cmd, pedido["prompt"], pedido["directorio"], al_ver, leer_sid)
    if not vistos:
        detectar = pedido.get("cuota_agotada")
        if callable(detectar):
            try:
                reanudar = detectar("\n".join(x for x in (out, err) if x))
            except Exception:
                reanudar = None
            if reanudar is not None:
                raise CuotaAgotada(err or out or "", reanudar, pedido.get("harness"))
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
    # F2 (nit PR 207): el adapter declara MATRIZ y CAPACIDADES; el puerto no
    # reasigna atributos del modulo. `MATRIZ` tiene los estados y
    # `CAPACIDADES` es la pertenencia (la calcula `verificadas()`).
    return mod


def registrados(dir_adapters: str) -> list:
    """Adapters reales registrados, ordenados: los que declaran binario de humo.

    El de pruebas en memoria no es un harness registrado: no tiene binario y
    nunca instala nada en un repo. El nombre sale de los datos del directorio.
    """
    return [nombre for nombre in adaptadores(dir_adapters)
            if getattr(cargar(dir_adapters, nombre), "BINARIO_HUMO", None)]


def barrido_instalado(root: str, repo: str) -> bool | None:
    """Opcional: respuesta del puerto; None si nadie observa el job."""
    bases = os.path.normpath(os.path.join(os.path.dirname(__file__), "..", "adapters"))
    for nombre in registrados(bases):
        preguntar = getattr(cargar(bases, nombre).crear(root), "barrido_instalado", None)
        if callable(preguntar):
            respuesta = preguntar(repo)
            if respuesta is not None:
                return respuesta
    return None


def conectar_ancla_archivo(repo: str, relativo: str, comando: str, escribir=None) -> bool:
    """Fusiona SessionStart conservando los hooks ajenos y el JSON existente."""
    ruta = os.path.join(repo, relativo)
    try:
        with open(ruta, encoding="utf-8") as f:
            original = f.read()
        datos = json.loads(original)
        if not isinstance(datos, dict):
            raise ValueError("la raíz no es objeto")
    except (OSError, ValueError):
        original, datos = "{}", {}

    hooks = datos.get("hooks")
    if not isinstance(hooks, dict):
        hooks = {}
        datos["hooks"] = hooks
    for evento, entradas in list(hooks.items()):
        if isinstance(entradas, list):
            hooks[evento] = [e for e in entradas if not any(
                isinstance(h, dict) and "AGENT_RELAY_BUZON=" in str(h.get("command", ""))
                for h in (e.get("hooks", []) if isinstance(e, dict) else []))]
    sesion = hooks.get("SessionStart")
    if not isinstance(sesion, list):
        sesion = hooks["SessionStart"] = []
    if not any(isinstance(e, dict) and any(
            isinstance(h, dict) and h.get("command") == comando
            for h in (e.get("hooks") or [])) for e in sesion):
        sesion.append({"hooks": [{"type": "command", "command": comando}]})
    texto = json.dumps(datos, ensure_ascii=False, indent=2) + "\n"
    if texto == original:
        return True
    try:
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        if escribir is not None:
            escribir(ruta, texto)
        else:
            with open(ruta, "w", encoding="utf-8") as f:
                f.write(texto)
    except OSError:
        return False
    return True


def conectar_ancla(repo: str, comando: str, nombre: str | None = None,
                   dir_adapters: str | None = None) -> bool:
    """Conecta `comando` al arranque/post-compactación de un harness.

    El puerto solo despacha al adapter elegido (o a todos los registrados, si
    no se da `nombre`) y devuelve lo que cada uno declara. No sabe qué imprime
    el comando, qué es un ancla ni qué buzón lo ejecutará. Ante ausencia o
    error del adapter, False: nunca se finge que quedó conectado.
    """
    if dir_adapters is None:
        dir_adapters = os.path.normpath(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "adapters"))
    if nombre is None:
        resultados = [conectar_ancla(repo, comando, n, dir_adapters)
                      for n in registrados(dir_adapters)]
        return bool(resultados) and all(resultados)
    try:
        conectar = getattr(cargar(dir_adapters, nombre), "conectar_ancla", None)
        if not callable(conectar):
            return False
        return bool(conectar(repo, comando))
    except Exception:
        return False


def matriz_texto(dir_adapters, gestion=None, version=None):
    """Tabla de estados: `verificado` solo si la evidencia lo acredita (F2)."""
    nombres = adaptadores(dir_adapters)
    capacidades = sorted(CONOCIDAS)
    mods = {n: cargar(dir_adapters, n) for n in nombres}
    matrices = {n: matriz_efectiva(mods[n], n, gestion, version) for n in nombres}
    filas = ["capacidad | " + " | ".join(nombres)]
    for cap in capacidades:
        filas.append(cap + " | " + " | ".join(
            matrices[n][cap]["estado"] +
            ((" " + matrices[n][cap]["ticket"])
             if matrices[n][cap]["estado"] == "pendiente" else "")
            for n in nombres))
    return "\n".join(filas)

def _constantes_de(fuente):
    """{NOMBRE: valor} de las constantes de capacidad del puerto, sin ejecutarlo."""
    return dict(re.findall(r'^([A-Z_][A-Z0-9_]*) = "([^"]+)"$', fuente, re.M))


def _conocidas_de(fuente):
    """Valores de capacidad listados en CONOCIDAS, leídos del texto."""
    valores = _constantes_de(fuente)
    bloque = re.search(r"CONOCIDAS = frozenset\(\{(.*?)\}\)", fuente, re.S)
    if not bloque:
        return set()
    return {valores[n] for n in re.findall(r"\b[A-Z_]+\b", bloque.group(1))
            if n in valores}


def _literal(nodo):
    return nodo.value if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str) else None


def _nombre_cap(nodo):
    if isinstance(nodo, ast.Attribute):
        return nodo.attr
    if isinstance(nodo, ast.Name):
        return nodo.id
    return None


def _firma_adapter(fuente, constantes):
    """{valor: (estado, ticket|evidencia)} declarado en un adapter, sin ejecutarlo.

    Cubre `puerto.matriz({cap: ticket}, "evidencia")` (y su variante con
    keywords) y el estilo anterior `frozenset({puerto.CAP, ...})`.
    """
    firma = {}
    try:
        arbol = ast.parse(fuente)
    except SyntaxError:
        return firma
    # F2: los adapters declaran MATRIZ (estados) y CAPACIDADES (pertenencia);
    # las fuentes de prueba antiguas declaraban CAPACIDADES directamente.
    asignacion = None
    for nombre in ("MATRIZ", "CAPACIDADES"):
        asignacion = next((n.value for n in arbol.body
                           if isinstance(n, ast.Assign)
                           and any(isinstance(t, ast.Name) and t.id == nombre
                                   for t in n.targets)), None)
        if asignacion is not None:
            break
    if asignacion is None:
        return firma
    if not isinstance(asignacion, ast.Call):
        for nodo in ast.walk(asignacion):
            nombre = _nombre_cap(nodo)
            if nombre and nombre in constantes:
                firma[constantes[nombre]] = ("verificado", None)
        return firma
    func = asignacion.func
    nombre_fn = func.attr if isinstance(func, ast.Attribute) else getattr(func, "id", "")
    pendientes, evidencia = {}, None
    if nombre_fn == "matriz":
        primer = asignacion.args[0] if asignacion.args else None
        if len(asignacion.args) > 1:
            evidencia = _literal(asignacion.args[1])
        for kw in asignacion.keywords:
            if kw.arg == "pendientes":
                primer = kw.value
            elif kw.arg == "evidencia":
                evidencia = _literal(kw.value)
        if isinstance(primer, ast.Dict):
            for clave, valor in zip(primer.keys, primer.values):
                nombre = _nombre_cap(clave)
                if nombre:
                    pendientes[nombre] = _literal(valor)
        for nombre, valor in constantes.items():
            firma[valor] = (("pendiente", pendientes[nombre])
                            if nombre in pendientes else ("verificado", evidencia))
        return firma
    for nodo in ast.walk(asignacion):
        nombre = _nombre_cap(nodo)
        if nombre and nombre in constantes:
            firma[constantes[nombre]] = ("verificado", None)
    return firma


def _primitivas(fuente, constantes):
    """{cap: (firma, ...)} del puerto; sin tabla, solo nombres (bootstrap)."""
    tablas = {n.targets[0].id: n.value for n in ast.parse(fuente).body
              if isinstance(n, ast.Assign) and len(n.targets) == 1
              and isinstance(n.targets[0], ast.Name) and isinstance(n.value, ast.Dict)
              and n.targets[0].id in ("PRIMITIVAS", "_PRIMITIVA_CAPACIDAD")}
    if "PRIMITIVAS" in tablas:
        d = tablas["PRIMITIVAS"]
        return {constantes[_nombre_cap(k)]: tuple(_literal(f) for f in v.elts)
                for k, v in zip(d.keys, d.values)
                if isinstance(v, (ast.Tuple, ast.List)) and _nombre_cap(k) in constantes}
    salida, d = {}, tablas.get("_PRIMITIVA_CAPACIDAD")
    if d is not None:
        for k, v in zip(d.keys, d.values):
            if _literal(k) and _nombre_cap(v) in constantes:
                salida.setdefault(constantes[_nombre_cap(v)], []).append(_literal(k))
    return {c: tuple(fs) for c, fs in salida.items()}


def exigir_capacidades_nuevas(base_source, head_source, adapter_sources,
                              base_adapter_sources=None):
    """Compuerta D-41: toda capacidad AGREGADA o MODIFICADA queda completa.
    Compara constantes del puerto, firma de los adapters y primitivas; las
    brechas iguales en base y head no bloquean, un `pendiente` afectado sí.
    """
    base_v, head_v = _constantes_de(base_source), _constantes_de(head_source)
    nuevas = _conocidas_de(head_source) - _conocidas_de(base_source)
    modificadas = {v for k, v in head_v.items()
                   if k in base_v and base_v[k] != v}
    base_adapter_sources = base_adapter_sources or {}
    for adapter in set(adapter_sources) | set(base_adapter_sources):
        antes = _firma_adapter(base_adapter_sources.get(adapter, ""), base_v)
        despues = _firma_adapter(adapter_sources.get(adapter, ""), head_v)
        modificadas |= {valor for valor in despues
                        if valor in nuevas or antes.get(valor) != despues[valor]}
    # Una primitiva agregada, quitada o con firma cambiada modifica su
    # capacidad aunque la declaración del adapter no haya cambiado.
    bp, hp = _primitivas(base_source, base_v), _primitivas(head_source, head_v)
    con_firmas = "PRIMITIVAS" in base_source and "PRIMITIVAS" in head_source
    for cap in set(bp) | set(hp):
        if cap not in bp or cap not in hp or (
                bp[cap] != hp[cap] if con_firmas else
                {f.split("(")[0] for f in bp[cap]} != {f.split("(")[0] for f in hp[cap]}):
            modificadas.add(cap)
    afectadas = nuevas | modificadas
    if not afectadas:
        return
    faltantes = [(a, [v for v in sorted(afectadas)
                      if _firma_adapter(f, head_v).get(v, (None,))[0]
                      not in ("verificado", "no-soporta")])
                 for a, f in sorted(adapter_sources.items())]
    if any(vs for _a, vs in faltantes):
        raise ValueError("capacidades nuevas o modificadas sin declarar completa: "
                         + "; ".join(f"{a}: {', '.join(vs)}" for a, vs in faltantes if vs))

def sesion_actual(dir_adapters=None):
    """(harness, id) de la sesión que corre este proceso, o None.

    Pregunta a cada adapter por SU sesión (cada uno lee lo que su harness
    expone); el puerto no nombra harnesses ni variables: solo toma la
    primera respuesta válida. Sin sesión reconocible devuelve None.
    """
    if dir_adapters is None:
        dir_adapters = os.path.normpath(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "adapters"))
    for nombre in adaptadores(dir_adapters):
        try:
            mod = cargar(dir_adapters, nombre)
        except Exception:
            continue
        fn = getattr(mod, "sesion_actual", None)
        if not callable(fn):
            continue
        try:
            actual = fn()
        except Exception:
            continue
        if actual is None:
            continue
        if (not isinstance(actual, (tuple, list)) or len(actual) != 2
                or not all(isinstance(x, str) and x for x in actual)):
            continue
        return (actual[0], actual[1])
    return None


def _tabla_procesos(correr=None):
    """{pid: (ppid, comando)} con `ps`; `correr` es doble para los candados."""
    if correr is None:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                           capture_output=True, text=True)
        lineas = (r.stdout or "").splitlines()
    else:
        lineas = correr()
    tabla = {}
    for ln in lineas or []:
        partes = ln.split(None, 2)
        if len(partes) != 3:
            continue
        try:
            pid, ppid = int(partes[0]), int(partes[1])
        except ValueError:
            continue
        tabla[pid] = (ppid, partes[2])
    return tabla


def _base_ejecutable(comando):
    """Base del ejecutable del comando (sin ruta, caja ni `.exe`), en minusculas."""
    trozos = (comando or "").split()
    if not trozos:
        return ""
    base = trozos[0].replace("\\", "/").rsplit("/", 1)[-1].lower()
    if base.endswith(".exe"):
        base = base[:-4]
    return base


def proceso_por_ejecutable(ejecutables, tabla=None, yo=None, correr=None):
    """Pid del ejecutable que corre al llamador, o None; sube por los ancestros.
    `tabla` y `yo` son dobles para candados; con `ps` roto falla cerrado. El
    puerto no nombra ejecutables: los recibe como dato.
    """
    propios = frozenset(ejecutables or ())
    if yo is None:
        yo = os.getpid()
    if tabla is None:
        try:
            tabla = _tabla_procesos(correr=correr)
        except Exception:
            return None
    elif isinstance(tabla, (list, tuple)):
        tabla = _tabla_procesos(correr=lambda: tabla)
    pid = yo
    vistos = set()
    while isinstance(pid, int) and not isinstance(pid, bool) and pid > 1 \
            and pid not in vistos:
        vistos.add(pid)
        try:
            entrada = tabla.get(pid)
        except AttributeError:
            return None
        if not isinstance(entrada, (list, tuple)) or len(entrada) != 2:
            return None
        ppid, comando = entrada
        if _base_ejecutable(comando) in propios:
            return pid
        if isinstance(ppid, bool) or not isinstance(ppid, int) \
                or ppid <= 1 or ppid == pid:
            return None
        pid = ppid
    return None


def proceso_sesion(dir_adapters=None, harness=None):
    """Pid del harness que corre este proceso, o None; sin `harness` pregunta
    a cada adapter por SU proceso, con él solo al de esa identidad. El puerto
    no nombra ejecutables: toma el primer pid válido, o None.
    """
    if dir_adapters is None:
        dir_adapters = os.path.normpath(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "adapters"))
    nombres = [harness] if harness else adaptadores(dir_adapters)
    for nombre in nombres:
        try:
            mod = cargar(dir_adapters, nombre)
        except Exception:
            continue
        fn = getattr(mod, "proceso_sesion", None)
        if not callable(fn):
            continue
        try:
            pid = fn()
        except Exception:
            continue
        if pid is None:
            continue
        if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 1:
            continue
        return pid
    return None


def inicio_proceso(pid, correr=None):
    """Hora de arranque del pid (`ps -o lstart=` en zona C), o None.

    Solo lectura: distingue un pid reciclado sin tocar nada. `correr`
    es un doble para los candados (por defecto, `subprocess.run`).
    """
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 1:
        return None
    if correr is None:
        def correr(cmd, env):
            return subprocess.run(cmd, capture_output=True, text=True, env=env)
    try:
        r = correr(["ps", "-p", str(pid), "-o", "lstart="],
                   dict(os.environ, LC_ALL="C"))
    except Exception:
        return None
    if getattr(r, "returncode", 1) not in (0, 1):
        return None
    texto = (getattr(r, "stdout", "") or "").strip()
    return texto or None


def _concesion_viva(concedido) -> bool:
    """Dueño vivo: pid valido con la misma hora de arranque observada hoy."""
    if not isinstance(concedido, dict):
        return False
    pid, inicio = concedido.get("pid"), concedido.get("inicio")
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 1:
        return False
    if not isinstance(inicio, str) or not inicio:
        return False
    return inicio_proceso(pid) == inicio


def _error_sesion_distinta(root: str, buzon: str, actual):
    """ValueError único para identidad distinta de la registrada."""
    h_reg, id_reg = _registrada(root, buzon)
    registrada = f"{h_reg} {id_reg}" if h_reg else id_reg
    return ValueError(
        f"la sesión {actual[0]} {actual[1]} no es la registrada "
        f"({registrada}) para el buzón {buzon}: "
        f"solo el dueño cambia el registro; no se firmó")


def _tomar_concesion(root: str, buzon: str, actual):
    """Firma la concesión por proceso de una identidad ya verificada.

    Llamar bajo el candado del registro y con la identidad verificada:
    toma la concesión libre o muerta, rechaza ante dueño vivo ajeno sin
    escribir, y firma ante dueño propio. Devuelve el par verificado.
    """
    import pm_sessions
    registros = pm_sessions.registry(root)
    entrada = registros.get(buzon)
    concedido = entrada.get("proceso") if isinstance(entrada, dict) else None
    mio = proceso_sesion(harness=actual[0])
    if mio is None:
        h_reg, id_reg = _registrada(root, buzon)
        registrada = f"{h_reg} {id_reg}" if h_reg else id_reg
        raise ValueError(
            f"sin proceso reconocible para firmar como {buzon}: este proceso "
            f"no expone el pid de su concesion; la registrada es {registrada}; "
            f"solo el dueño cambia el registro; no se firmó")
    mi_inicio = inicio_proceso(mio)
    if not mi_inicio:
        raise ValueError(
            f"proceso {mio} sin hora de arranque observable para firmar "
            f"como {buzon}: solo el dueño cambia el registro; no se firmó")
    if (isinstance(concedido, dict) and concedido.get("pid") == mio
            and concedido.get("inicio") == mi_inicio):
        return actual
    if _concesion_viva(concedido):
        raise ValueError(
            f"la sesión {actual[0]} {actual[1]} del buzón {buzon} ya la "
            f"firma el proceso {concedido['pid']}: "
            f"solo el dueño cambia el registro; no se firmó")
    if not isinstance(entrada, dict):
        entrada = {"harness": actual[0], "id": actual[1]}
        registros[buzon] = entrada
    entrada["proceso"] = {"pid": mio, "inicio": mi_inicio}
    pm_sessions.save(root, registros)
    return actual


def _buzon_registrado(root: str, buzon: str) -> bool:
    """¿El registro único conoce alguna sesión para este buzón?"""
    import pm_sessions
    entry = pm_sessions.registry(root).get(buzon)
    if isinstance(entry, str):
        return bool(entry)
    if isinstance(entry, dict):
        return bool(entry.get("id"))
    return False


def _registrada(root: str, buzon: str):
    """(harness, id) guardados para el buzón.

    Harness None cuando el registro legado no lo anota (texto plano o
    dict sin harness). Llamar solo donde ya se verificó que hay registro.
    """
    import pm_sessions
    entry = pm_sessions.registry(root).get(buzon)
    if isinstance(entry, dict):
        return (entry.get("harness"), entry.get("id"))
    return (None, entry if isinstance(entry, str) and entry else None)


def sesion_registrada(root: str, buzon: str):
    """(harness, id) que firma por `buzon`, verificado contra el registro único.

    Falla cerrado si el buzón tiene registro y la sesión del proceso es otra
    o no se reconoce (nombra la registrada; el llamador no escribe). Sin
    registro, None (legado). Con identidad verificada rige la concesión por
    proceso `{pid, inicio}` (la hora distingue pid reciclado): dueño vivo
    ajeno rechaza; dueño propio o muerto firma. Bajo candado.
    """
    import pm_sessions
    actual = sesion_actual()
    if actual is None:
        if _buzon_registrado(root, buzon):
            h_reg, id_reg = _registrada(root, buzon)
            registrada = f"{h_reg} {id_reg}" if h_reg else id_reg
            raise ValueError(
                f"sin sesión reconocible para firmar como {buzon}: este proceso "
                f"no expone id de sesión; la registrada es {registrada}; "
                f"solo el dueño cambia el registro; no se firmó")
        return None
    if pm_sessions.sesion(root, buzon, actual[0]) != actual[1]:
        if not _buzon_registrado(root, buzon):
            return None
        raise _error_sesion_distinta(root, buzon, actual)
    if not _buzon_registrado(root, buzon):
        return None
    with pm_sessions.locked(root):
        if pm_sessions.sesion(root, buzon, actual[0]) != actual[1]:
            if not _buzon_registrado(root, buzon):
                return None
            raise _error_sesion_distinta(root, buzon, actual)
        if not _buzon_registrado(root, buzon):
            return None
        return _tomar_concesion(root, buzon, actual)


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

# F2: la evidencia por capacidad vive en su modulo (frontera R5: harness.py esta
# en el tope de 1000 lineas y el encargo no autoriza subir deuda).
from harness_evidencia import (  # noqa: E402
    ruta_evidencia, leer_evidencia, escribir_evidencia, estados_por_evidencia,
    matriz_efectiva, version_actual, verificar, verificar_si_cambio)
