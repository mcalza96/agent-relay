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
import zipfile
import zipimport
from datetime import datetime, timezone
from procesos import _tabla_procesos, _base_ejecutable, proceso_por_ejecutable  # noqa: F401
# RUST-93B5-RESTO: route and discovery live in the port (lowered to the
# layer-0 module by CORTE-CAPAS-CORE; that module goes away with its last
# importer in RUST-93B2-HUBS). One definition per name here.
_PARTES = os.path.abspath(__file__).split(os.sep)
_ZIPAPP = next((os.sep.join(_PARTES[:i + 1]) for i, p in enumerate(_PARTES)
                if p.endswith(".pyz")), None)
_CARPETA_ADAPTERS = "adap" + "ters"  # R1: el literal solo vive en el puerto
NOMBRE_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def dir_adapters() -> str:
    """Adapters folder of this checkout (or of the zipapp)."""
    return os.path.join(_ZIPAPP or os.sep.join(_PARTES[:-2]), _CARPETA_ADAPTERS)


# Nombre con el que lo consumía el puerto y sus llamadores.
_dir_adapters = dir_adapters


def adaptadores(carpeta: str) -> list:
    """Nombres con `harness.py`, ordenados; también dentro del zipapp."""
    prefijo = _CARPETA_ADAPTERS + "/"
    if _ZIPAPP:
        with zipfile.ZipFile(_ZIPAPP) as z:
            n = [x.split("/")[1] for x in z.namelist()
                 if x.startswith(prefijo) and x.count("/") == 2 and x.endswith("harness.py")]
        return sorted({x for x in n if NOMBRE_RE.match(x)})
    try:
        entradas = sorted(os.listdir(carpeta))
    except OSError:
        return []
    return [n for n in entradas if NOMBRE_RE.match(n)
            and os.path.isfile(os.path.join(carpeta, n, "harness.py"))]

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
COMPACTAR = "compactar"

# CAZA-BUGS-MUSE: perfil de LANZAMIENTO, no capacidad nueva. Un adapter solo lo
# ofrece si declara `PERFILES`; si no, `lanzar` falla cerrado con `NoSoportado`.
# No entra en CONOCIDAS: no redefine ninguna primitiva ni toca la matriz.
SOLO_LECTURA = "solo_lectura"

CONOCIDAS = frozenset({BASICA, HISTORIAL, INTERRUMPIR, PREGUNTAS, BORRAR, LANZAR, LIBERAR, GUARD,
                       ENTORNO, PERMISOS_RESUME, MODELO_POR_ROL, CUOTA, ANCLA_COMPACTACION, COMPACTAR})
TODAS = frozenset(CONOCIDAS)

# F1 (dueño 2026-11-22 16:5x): capacidad sin prueba real de ESA capacidad queda pendiente de HARNESS-MATRIZ-F2 (nombre literal).
TICKET_F2 = "HARNESS-MATRIZ-F2"
FECHA_EVIDENCIA = "2026-11-22"
# Raiz neutral para instalar el adapter en el candado estructural: `crear`
# solo guarda el path, no toca disco.
_RAIZ_CANDADO = os.path.abspath(os.sep)


def contexto(root=None) -> dict:
    """Registro, numeros, archivo y cuota que el puerto entrega en crear(root).

    CORTE-CAPAS-FONDO R3 (M-2281, Alcance 3): `harness → wake_loop` sigue en
    `capas.txt`. El adapter carga SOLO `harness` (candado FRONTERA-CERO-PUERTO)
    y necesita el paquete completo que arma `wake_loop`, incluido el propio
    módulo `nucleo`. Invertirlo exige cambiar ese contrato. Las acciones del
    puerto vuelven a llamarse directamente (deuda 22).
    """
    import wakeup.wake_loop as wake_nucleo
    return wake_nucleo.contexto(root)


# F2: la evidencia del humo vive en la GESTION, nunca en el codigo. Una fila por
# (fecha, harness, version, capacidad, resultado, salida); sin fila `ok` para la
# version actual la capacidad no es `verificado`.
RUTA_EVIDENCIA = "harness-verificacion.jsonl"
HUMO_CAPACIDADES = (LANZAR, BASICA, HISTORIAL, INTERRUMPIR, BORRAR)
FRASE_HUMO = "responde ok"
RESULTADO_OK = "ok"
RESULTADO_FALLO = "fallo"

# Candado: `verificado` exige evidencia concreta y re-ejecutable, nunca frase
# comodín; estas son las que el ticket prohíbe y rompen el contrato.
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
    """Matriz total: `verificado` exige evidencia; `estados` (F2) la sustituye con la leída de `.sesiones/`."""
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
    # Candado estructural (M-603): `verificado` exige sobrescribir CADA primitiva
    # de esa capacidad; heredarla de Harness es el `verificado` falso que F1 veta.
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

# ADAPTERS-EQUILIBRIO (D-41): cada primitiva pertenece a una capacidad y lleva su
# firma; cambiarla obliga a redeclararla (compuerta y test, sin copia).
PRIMITIVAS = {
    BASICA: ("sesiones(root)", "encontrar(root, buzon)", "estado(sid)", "enviar(sid, texto)", "activas(root, entradas)"),
    HISTORIAL: ("ultimo_turno(sid)",),
    INTERRUMPIR: ("interrumpir(sid)",),
    PREGUNTAS: ("preguntas(sid)", "cancelar_pregunta(sid, qid)"),
    BORRAR: ("archivar(sid, destino)", "borrar(sid)"),
    LANZAR: ("lanzar(pedido)",),
    LIBERAR: ("liberar(sid, directorio)",),
    GUARD: ("instalar_guard(repo)",),
    ANCLA_COMPACTACION: ("compacto_desde(sid, ts)",),
    COMPACTAR: ("contexto(sid)", "compactar(sid)"),
    ENTORNO: (), PERMISOS_RESUME: (), MODELO_POR_ROL: (), CUOTA: (),
}
# Vista inversa para el contrato; el literal mantiene `compacto_desde` en la blanca de `frontera`.
_PRIMITIVA_CAPACIDAD = {"compacto_desde": ANCLA_COMPACTACION}
_PRIMITIVA_CAPACIDAD.update({f.split("(")[0]: c for c, fs in PRIMITIVAS.items() for f in fs})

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
    """Base del contrato: cada primitiva exige su capacidad; `root` es el buzon y `capacidades` permite adapters parciales en tests."""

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

    def perfiles(self) -> frozenset:
        """Perfiles de lanzamiento que este harness declara de verdad (CAZA-BUGS-MUSE)."""
        return frozenset(getattr(type(self), "PERFILES", ()))

    def verificar_perfil(self, pedido: dict) -> None:
        """Perfil pedido sin declaración => NoSoportado, antes de abrir nada."""
        perfil = pedido.get("perfil")
        if perfil is not None and perfil not in self.perfiles():
            raise NoSoportado(f"perfil {perfil!r} no soportado por este harness")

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

    # -- relevo de sesion --------------------------------------------------
    def renovar(self, root: str, pm: str, actual: str, *, repo: str) -> str | None:
        """Renueva la sesión de `pm` por la CLI pública de este adapter (M-2330).

        El puerto resuelve su propio `wake.py` y lee el id nuevo del último
        token de stdout; el núcleo no arma rutas ni nombra harnesses (R1).
        Sin CLI, error o salida vacía devuelve None (fail-closed en la decisión).
        """
        nombre = type(self).__module__.removeprefix("puerto_")
        wake = os.path.join(_dir_adapters(), nombre, "wake.py")
        if not os.path.isfile(wake):
            return None
        resultado = subprocess.run(
            [sys.executable, wake, "--pm", root, pm, "--repo", repo,
             "--reemplazar", actual],
            capture_output=True, text=True, timeout=30)
        if resultado.returncode:
            return None
        lineas = [linea for linea in resultado.stdout.splitlines() if linea.strip()]
        return lineas[-1].split()[-1] if lineas else None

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
        """`(job, ultima_ms)` si hay trabajo sin cierre; la base no observa ninguno."""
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
        self.verificar_perfil(pedido)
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
        """Hora de reanudación si `salida` es aviso de cuota; la base no reconoce ninguno."""
        return None

    # -- guard ------------------------------------------------------------
    def instalar_guard(self, repo: str):
        """Engancha las reglas al harness. Devuelve como quedo instalado."""
        exigir(self._capacidades, GUARD, "instalar_guard")
        raise NoSoportado("instalar_guard")

    # COMPACTAR: la base fija la forma; solo el adapter que la declara la ejecuta.
    def _sin_compactar(self, primitiva):
        exigir(self._capacidades, COMPACTAR, primitiva)
        raise NoSoportado(primitiva)
    def contexto(self, sid: str) -> int | None: return self._sin_compactar("contexto")
    def compactar(self, sid: str) -> bool: return self._sin_compactar("compactar")

    # HARNESS-FRESCO: capacidad opcional; un adapter sin servicio no la declara.
    def servicio(self, tabla=None): return None
    def reiniciar_servicio(self, ejecutar=None): return False


def vivas_por_estado(h, root: str, entradas: list[dict]) -> list[dict]:
    """Cupo del puerto: solo `ocupada` consume; inobservable cuenta (falla cerrado). La regla vive aquí."""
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


def env_cache(directorio):
    """`[resources.cache]` env from the relay binary; {} when unavailable.

    The binary resolves, expands and creates: no logic here (fail-open).
    """
    import shutil
    try:
        relay = shutil.which("relay")
        if not relay or not directorio:
            return {}
        out = subprocess.run([relay, "config", "env-cache", "--json", directorio],
                             stdout=subprocess.PIPE, text=True, timeout=60)
        env = json.loads(out.stdout or "{}").get("env") if out.returncode == 0 else None
        return env if isinstance(env, dict) else {}
    except Exception:
        return {}


def lanzar_proceso(pedido: dict, cmd: list, leer_sid) -> str:
    """Cuerpo común de `lanzar`: `ejecutar(cmd, prompt, directorio, al_ver, leer)`
    corre el CLI, suelta el turno al primer id y `al_observar(sid)` es el recibo.
    """
    vistos = []

    def al_ver(sid):
        vistos.append(sid)
        pedido["al_observar"](sid)

    extra = env_cache(pedido.get("directorio"))
    if extra:
        cmd = ["env"] + ["%s=%s" % (k, v) for k, v in extra.items()] + cmd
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


if _ZIPAPP:  # los adapters cargan hermanos por ruta; ese archivo vive en el .pyz
    _spec_archivo = importlib.util.spec_from_file_location

    def _spec_zip(n, p, *a, **kw):
        if not str(p).startswith(_ZIPAPP + os.sep): return _spec_archivo(n, p, *a, **kw)
        r = os.path.relpath(p, _ZIPAPP).replace(os.sep, "/")
        return importlib.util.spec_from_loader(r[:-3] if r.endswith(".py") else r,
                                               zipimport.zipimporter(_ZIPAPP))

    importlib.util.spec_from_file_location = _spec_zip


def _spec_adapter(d, n):
    """Única primitiva de carga del puerto, en checkout o en el zipapp."""
    ruta = os.path.normpath(os.path.join(d, n, "harness.py"))
    if _ZIPAPP:
        m = _CARPETA_ADAPTERS + "/" + n + "/harness"  # sin ".py" para zipimport
        try: zipimport.zipimporter(_ZIPAPP).get_filename(m)
        except ImportError as exc: raise LookupError(f"sin puerto para {n!r} ({ruta})") from exc
        return importlib.util.spec_from_loader(m, zipimport.zipimporter(_ZIPAPP))
    if not os.path.isfile(ruta): raise LookupError(f"sin puerto para {n!r} ({ruta})")
    return importlib.util.spec_from_file_location("puerto_" + n.replace("-", "_"), ruta)


def cargar(dir_adapters: str, nombre: str):
    """Carga `adapters/<nombre>/harness.py` por ruta (sin importar `adapters`).

    El nombre viene de los datos (registro, CLI), nunca de un literal en el
    nucleo. Valida forma, `CAPACIDADES` (subconjunto de las conocidas) y
    `crear(root, capacidades=None)`.
    """
    if not NOMBRE_RE.match(nombre or ""):
        raise ValueError(f"harness invalido {nombre!r}")
    spec = _spec_adapter(dir_adapters, nombre)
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


def puertos() -> list:
    """Adapters reales cargados, en orden de registro.

    RUST-31: el descubrimiento vive en el puerto, no en quien lo usa.
    Ante el error de un puerto se sigue, como hacía el llamador.
    """
    base = _dir_adapters()
    cargados = []
    for nombre in registrados(base):
        try:
            cargados.append(cargar(base, nombre))
        except Exception:
            continue
    return cargados


def modulo_adapter(nombre: str, archivo: str = "wake.py"):
    """Load `adapters/<nombre>/<archivo>` by path without importing `adapters`.

    `nombre` comes from data (registry, CLI, config), never from a literal
    in governed code. The route lives here in the port, so callers stay
    free of adapter paths (FRONTERA R1).
    """
    if not NOMBRE_RE.match(nombre or ""):
        raise ValueError(f"harness invalido {nombre!r}")
    if not NOMBRE_RE.match((archivo or "").replace(".py", "").replace("_", "-")):
        raise ValueError(f"archivo invalido {archivo!r}")
    ruta = os.path.join(_dir_adapters(), nombre, archivo)
    if not os.path.isfile(ruta):
        raise LookupError(f"sin modulo {nombre}/{archivo} ({ruta})")
    spec = importlib.util.spec_from_file_location("adapter_driver", ruta)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def driver_wake(nombre: str | None = None):
    """Wake driver of `nombre`; default is the configured dev harness.

    The name is resolved from data (config/registry), so governed callers
    never spell a harness (FRONTERA R2).
    """
    return modulo_adapter(nombre or propio())


def conectar_ancla_archivo(repo: str, relativo: str, comando: str, escribir=None) -> bool:
    """Fusiona SessionStart conservando TODOS los hooks ajenos y el JSON existente.

    El hook de buzón de este repo (`inbox.py hook` con `AGENT_RELAY_BUZON=`)
    es ajeno: quitarlo al conectar el ancla dejaba al PO/PM sin buzón.
    """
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
    """Despacha al adapter elegido (o a todos): False ante ausencia o error.

    El puerto no sabe qué imprime el comando ni qué buzón lo ejecutará.
    """
    if dir_adapters is None: dir_adapters = _dir_adapters()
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
                              base_adapter_sources=None, renombres=None):
    """Compuerta D-41: toda capacidad AGREGADA o MODIFICADA queda completa.
    Compara constantes del puerto, firma de los adapters y primitivas; las
    brechas iguales en base y head no bloquean, un `pendiente` afectado sí.
    `renombres` ({nuevo: viejo}) reusa la firma base del viejo para el nuevo.
    """
    base_v, head_v = _constantes_de(base_source), _constantes_de(head_source)
    nuevas = _conocidas_de(head_source) - _conocidas_de(base_source)
    modificadas = {v for k, v in head_v.items() if k in base_v and base_v[k] != v}
    base_adapter_sources = base_adapter_sources or {}
    renombres = {n: v for n, v in (renombres or {}).items()
                 if n in adapter_sources and n not in base_adapter_sources
                 and v in base_adapter_sources and v not in adapter_sources}
    firmas = {a: _firma_adapter(f, head_v) for a, f in adapter_sources.items()}
    for adapter in (set(firmas) | set(base_adapter_sources)) - set(renombres.values()):
        antes = _firma_adapter(base_adapter_sources.get(renombres.get(adapter, adapter), ""), base_v)
        modificadas |= {v for v in firmas.get(adapter, ()) if antes.get(v) != firmas[adapter][v]}
    # Una primitiva agregada, quitada o con firma cambiada modifica su
    # capacidad aunque la declaración del adapter no haya cambiado.
    bp, hp = _primitivas(base_source, base_v), _primitivas(head_source, head_v)
    if "PRIMITIVAS" not in base_source or "PRIMITIVAS" not in head_source:
        bp = {c: {f.split("(")[0] for f in fs} for c, fs in bp.items()}
        hp = {c: {f.split("(")[0] for f in fs} for c, fs in hp.items()}
    modificadas |= {c for c in set(bp) | set(hp)
                    if c not in bp or c not in hp or bp[c] != hp[c]}
    afectadas = nuevas | modificadas
    faltantes = [f"{a}: {', '.join(vs)}" for a in sorted(firmas)
                 if (vs := [v for v in sorted(afectadas)
                            if firmas[a].get(v, (None,))[0]
                            not in ("verificado", "no-soporta")])]
    if faltantes:
        raise ValueError("capacidades nuevas o modificadas sin declarar completa: "
                         + "; ".join(faltantes))

def sesion_actual(dir_adapters=None):
    """(harness, id) de la sesión que corre este proceso, o None.

    Pregunta a cada adapter por SU sesión y confirma por ancestro que este
    proceso corre realmente bajo ese harness. Sin confirmación, salta al
    siguiente; sin ninguna, devuelve None (fail-closed). El puerto no nombra
    harnesses ni variables.
    """
    if dir_adapters is None: dir_adapters = _dir_adapters()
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
        # Una variable de entorno heredada no acredita identidad: manda el
        # ancestro. Sin proceso_sesion en el adapter, tampoco confirma.
        if proceso_sesion(dir_adapters, harness=nombre) is None:
            continue
        return (actual[0], actual[1])
    return None


IDENTIDAD_RELAY = ("AGENT_RELAY_BUZON", "PM_LINE", "AGENT_RELAY_SESION")


def entorno_sin_sesiones(propio=None, env=None, dir_adapters=None) -> dict:
    """Copia de `env` sin las VARIABLES_SESION de los adapters salvo `propio`.

    El núcleo no nombra variables: se las pregunta a cada adapter. Un adapter
    que no carga se registra y sigue. Con `propio=None` las quita todas.
    IDENTIDAD-NO-SE-HEREDA: la identidad del relay (IDENTIDAD_RELAY) se quita
    siempre: un hijo (servicio, dev, drenador) nunca hereda el buzón ni la
    sesión declarada de quien lo lanzó (2026-11-29: el servicio reiniciado
    desde el PO dejó a cada PM como PO; M-2934: dos sesiones con la misma
    `AGENT_RELAY_SESION` heredada se rechazaban con el mismo hash). Quien
    declara su sesión la fija por llamada (plugin, tests), no por herencia.
    """
    if dir_adapters is None: dir_adapters = _dir_adapters()
    if env is None: env = os.environ
    variables = set(IDENTIDAD_RELAY)
    for nombre in adaptadores(dir_adapters):
        if nombre == propio:
            continue  # el harness propio hereda su identidad, no la ajena
        try:
            mod = cargar(dir_adapters, nombre)
        except Exception:
            continue
        vars_ = getattr(mod, "VARIABLES_SESION", ())
        if isinstance(vars_, (tuple, list)):
            variables.update(v for v in vars_ if isinstance(v, str) and v)
    return {k: v for k, v in env.items() if k not in variables}


def proceso_sesion(dir_adapters=None, harness=None):
    """Pid del harness que corre este proceso, o None; sin `harness` pregunta
    a cada adapter por SU proceso, con él solo al de esa identidad. El puerto
    no nombra ejecutables: toma el primer pid válido, o None.
    """
    if dir_adapters is None: dir_adapters = _dir_adapters()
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
    import wakeup.sessions as pm_sessions  # R3 (M-2281): acción directa; arista en capas.txt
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
    import wakeup.sessions as pm_sessions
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
    import wakeup.sessions as pm_sessions
    entry = pm_sessions.registry(root).get(buzon)
    if isinstance(entry, dict):
        return (entry.get("harness"), entry.get("id"))
    return (None, entry if isinstance(entry, str) and entry else None)


def sesion_registrada(root: str, buzon: str):
    """(harness, id) verificado contra el registro único, bajo candado.

    Falla cerrado ante identidad distinta; sin registro, None. Con identidad
    verificada rige la concesión `{pid, inicio}` (dueño vivo ajeno rechaza).
    """
    import wakeup.sessions as pm_sessions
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
    base = _dir_adapters()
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

# RUST-91A-LANZADOR: the request's port, moved from `launcher/launch.py`
# (the launcher itself is the Rust `relay lanzar`).
def _harness_de(rol: str, proyecto: str) -> tuple[str | None, str | None]:
    """(harness, modelo) of `rol` from the binary; ValueError on broken config."""
    from core import rust_puente as puente
    respuesta = puente.llamar("config", {"op": "roles.valores",
                                         "proyecto": os.path.abspath(proyecto),
                                         "roles": [rol]})
    if respuesta.get("error"):
        raise ValueError(respuesta.get("mensaje") or respuesta["error"])
    return ((respuesta.get("harness") or {}).get(rol),
            (respuesta.get("modelo") or {}).get(rol))


def propio(project: str | None = None) -> str:
    """Default harness: declared by the config; fail closed without one."""
    from core import paths as _paths
    repo = str(_paths.REPO)
    for base in (os.path.abspath(project or repo), os.path.abspath(repo)):
        nombre, _ = _harness_de("dev", base)
        if nombre:
            return nombre
    raise ValueError("default dev harness not declared in the project config")


def dev_config(project: str | None = None) -> tuple[str, str | None]:
    """Harness/model of the dev role: the request wins; else the config's."""
    from core import paths as _paths
    base = os.path.abspath(project) if project is not None else str(_paths.REPO)
    harness_dev, modelo = _harness_de("dev", base)
    return harness_dev or propio(project), modelo


def puerto_del_pedido(pedido: dict, root: str, **opciones):
    """Adapter of the request's harness, or LookupError if it cannot launch."""
    import inspect
    nombre = pedido.get("harness") or dev_config(pedido.get("project") or root)[0]
    mod = cargar(_dir_adapters(), nombre)
    if LANZAR not in mod.CAPACIDADES:
        raise LookupError(f"{nombre}: its port does not declare the lanzar capacity")
    try:
        firmantes = inspect.signature(mod.crear).parameters
        extra = any(p.kind == inspect.Parameter.VAR_KEYWORD for p in firmantes.values())
        kw = {k: v for k, v in opciones.items() if k in firmantes or extra}
    except (TypeError, ValueError):
        kw = {}
    return mod.crear(root, **kw)


def puerto_de_sesion(root: str, entry: dict | None = None, db_path: str | None = None):
    """Session port of the request; public path of the motor and the sweep."""
    pedido = dict(entry or {})
    pedido.setdefault("harness", propio(entry.get("project") if entry else None))
    return puerto_del_pedido(pedido, root, db_path=db_path)


# F2: la evidencia por capacidad vive en su modulo (frontera R5: harness.py esta
# en el tope de 1000 lineas y el encargo no autoriza subir deuda).
from harness_evidencia import (  # noqa: E402
    ruta_evidencia, leer_evidencia, escribir_evidencia, estados_por_evidencia,
    matriz_efectiva, version_actual, verificar, verificar_si_cambio)
