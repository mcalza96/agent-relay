"""Puerto Codex: las primitivas de vigilancia contra el CLI (paso 3).

El nucleo (`scripts/vigilar.py`) decide la politica; este adapter solo la
ejecuta leyendo la cola y el historial de Codex y entregando por
`codex queue --thread <id> --message <txt> --resume`. Ante la duda cuenta
libre (fallar-abierto): la cola nativa nunca interfiere el turno en curso,
igual que el driver.

Capacidades honestas: basica + historial + archivo + lanzar. `interrumpir`
y `preguntas` quedan `no-soporta` (M-1825: `codex exec` por turno, sin
app-server persistente); `guard` sigue pendiente de GUARD-CODEX.

`crear` acepta dobles (`home`, `correr`): los unitarios nunca tocan el CLI
real (solo leen sqlite y globs del home falso).
"""
from __future__ import annotations

import datetime
import glob
import importlib.util as _ilu
import json
import os
import re
import sqlite3
import sys
import time
import uuid

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

MATRIZ = puerto.matriz(
    {puerto.GUARD: "GUARD-CODEX",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "scripts/tests/test_harness_contrato.py::ContratoParametrizadoTest (codex, dobles)")
# ARCHIVO-CODEX: archivar traduce el rollout al dato neutral y delega la
# escritura al núcleo; se verifica con dobles, sin CLI ni red.
MATRIZ[puerto.BORRAR] = puerto.estado_verificado(
    puerto.FECHA_EVIDENCIA, "scripts/tests/test_archivo_cobertura.py (codex, dobles)")
# Decisión del dueño 2026-11-25 (M-1825): `codex exec` corre por turno, sin
# app-server persistente; interrumpir un turno y leer preguntas pendientes
# requieren ese cliente. Un cliente app-server persistente va en ticket aparte.
_MOTIVO_SIN_APP_SERVER = (
    "el adapter codex usa codex exec por turno, sin app-server persistente; "
    "interrumpir un turno y leer preguntas pendientes requieren ese cliente")
MATRIZ[puerto.INTERRUMPIR] = {"estado": "no-soporta", "motivo": _MOTIVO_SIN_APP_SERVER}
MATRIZ[puerto.PREGUNTAS] = {"estado": "no-soporta", "motivo": _MOTIVO_SIN_APP_SERVER}
# Lo que el rollout de Codex no entrega de forma fiable: el núcleo lo completa
# con 0/None, nunca lo inventa. `usage` sí trae razonamiento y caché cuando el
# evento `token_count` está presente, pero no en todos los rollouts.
AUSENTES = (
    "gen_ai.usage.reasoning.output_tokens",
    "gen_ai.usage.cache_read.input_tokens",
    "espera_primer_token_s",
)
# MCP-HUERFANOS: `liberar` no aplica a este harness (los hilos los gestiona
# Codex y nada relanza procesos al terminar; la regla por cwd del núcleo cubre
# el retiro). `matriz` no tiene grafía para `no-soporta`, así que se declara
# aquí con su motivo (D-41: verificado o no-soporta, nunca pendiente).
MATRIZ[puerto.LIBERAR] = {"estado": "no-soporta",
                          "motivo": "sin estado que relance procesos: la regla por cwd retira"}
# F2 (nit PR 207): MATRIZ son estados, CAPACIDADES es la pertenencia; el
# puerto no reasigna ninguno de los dos al cargar.
CAPACIDADES = puerto.verificadas(MATRIZ)
# El núcleo se carga por ruta: el adapter no importa módulos de `scripts/`.
def _archivo():
    ruta = os.path.normpath(os.path.join(
        os.path.dirname(os.path.abspath(__file__)), '../../scripts/archivo_sesiones.py'))
    spec = _ilu.spec_from_file_location("nucleo_archivo_codex", ruta)
    mod = _ilu.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


BINARIO_HUMO = "codex"
# FRONTERA-UNICA: literales propios de este harness que R2 veta en el núcleo.
MARCAS = ("codex exec",)
MODELO_POR_DEFECTO = "gpt-6-luna"
NOMBRE = "codex"

# LECTURA-ACOTADA: un solo punto de apertura de las bases de codex (solo lectura
# y plazo duro de 60 s). Al vencer, SQLite lanza `OperationalError: interrupted`
# y el vigilante salta ese hilo en lugar de colgarse.
PLAZO_DB_S = 60
PASO_DB = 100_000


def _db(ruta: str) -> sqlite3.Connection:
    """La única apertura de una base de codex: modo ro + plazo de 60 s."""
    db = sqlite3.connect(f"file:{ruta}?mode=ro", uri=True)
    # perf_counter, no monotonic: hay tests que parchean `time.monotonic`.
    inicio = time.perf_counter()

    def _progreso():
        return 1 if time.perf_counter() - inicio > PLAZO_DB_S else 0

    db.set_progress_handler(_progreso, PASO_DB)
    return db


def sandbox_flags() -> list[str]:
    """Flags de sandbox compartidos por lanzar y despertar."""
    return ["--dangerously-bypass-approvals-and-sandbox"]

_WAKE = None


def _wake():
    """El driver codex (reuso, sin duplicar su lectura del home)."""
    global _WAKE
    if _WAKE is None:
        ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wake.py")
        spec = _ilu.spec_from_file_location("puerto_codex_wake", ruta)
        mod = _ilu.module_from_spec(spec)
        sys.modules["puerto_codex_wake"] = mod
        spec.loader.exec_module(mod)
        _WAKE = mod
    return _WAKE


def crear(root: str, capacidades=None, home=None, correr=None):
    return Codex(root, capacidades, home=home, correr=correr)


def sesion_actual():
    """(harness, id) de la sesión que corre este proceso, o None.

    Lee lo que este harness expone; sin sesión reconocible, None.
    """
    sid = (os.environ.get("CODEX_THREAD_ID") or "").strip()
    return (NOMBRE, sid) if sid else None


_EJECUTABLES = frozenset({"codex"})


def proceso_sesion(**kw):
    return puerto.proceso_por_ejecutable(_EJECUTABLES, **kw)


def conectar_ancla(repo: str, comando: str, escribir=None) -> bool:
    """Conecta SessionStart usando la fusión común del puerto."""
    return puerto.conectar_ancla_archivo(repo, ".codex/hooks.json", comando, escribir)


def _session_id(linea: str) -> str | None:
    try:
        evento = json.loads(linea)
    except ValueError:
        return None
    if isinstance(evento, dict) and evento.get("type") == "thread.started":
        sid = evento.get("thread_id")
        return sid if isinstance(sid, str) and sid else None
    return None


def _iso(valor) -> str:
    if not valor:
        return ""
    try:
        if isinstance(valor, str):
            return valor
        return datetime.datetime.fromtimestamp(valor, tz=datetime.timezone.utc).isoformat(
            timespec="seconds")
    except (OverflowError, OSError, ValueError):
        return ""


def _fecha_reanudacion(texto: str):
    """Parsea la hora de reanudación que escribe ESTE proveedor, o None."""
    limpio = re.sub(r"(\d+)(st|nd|rd|th)\b", r"\1", (texto or "").strip(), flags=re.I)
    limpio = limpio.rstrip(" .,")
    for fmt in ("%b %d, %Y %I:%M %p", "%B %d, %Y %I:%M %p",
                "%b %d, %Y %H:%M", "%B %d, %Y %H:%M"):
        try:
            return datetime.datetime.strptime(limpio, fmt).astimezone()
        except ValueError:
            continue
    try:
        iso = datetime.datetime.fromisoformat(limpio)
    except ValueError:
        return None
    return iso if iso.tzinfo else iso.astimezone()


def _ms(valor) -> int | None:
    """Timestamp del rollout (ISO o epoch) a ms desde época."""
    if isinstance(valor, (int, float)) and not isinstance(valor, bool):
        return int(valor * 1000) if valor < 1e11 else int(valor)
    if not isinstance(valor, str) or not valor.strip():
        return None
    try:
        dt = datetime.datetime.fromisoformat(valor.strip().replace("Z", "+00:00"))
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=datetime.timezone.utc)
    return int(dt.timestamp() * 1000)


def _lineas_rollout(path: str) -> list[str]:
    """Lee un rollout `.jsonl` o `.jsonl.zst` (stdlib 3.14, sin CLI)."""
    if path.endswith(".zst"):
        from compression import zstd  # verificado en runtime: Python 3.14.9
        with zstd.open(path, "rb") as f:
            return f.read().decode("utf-8", "replace").splitlines()
    with open(path, encoding="utf-8") as f:
        return f.read().splitlines()


def _texto_rollout(contenido) -> str:
    """Texto de un `content` de Codex (strings o partes input/output_text)."""
    if isinstance(contenido, str):
        return contenido
    if not isinstance(contenido, list):
        return ""
    partes = []
    for c in contenido:
        if (isinstance(c, dict) and c.get("type") in ("input_text", "output_text", "text")
                and isinstance(c.get("text"), str)):
            partes.append(c["text"])
    return "\n".join(partes)


def _tokens_rollout(info) -> dict | None:
    """`payload.info` de `token_count` a tokens del dato neutral."""
    if not isinstance(info, dict):
        return None
    uso = info.get("last_token_usage")
    if not isinstance(uso, dict):
        uso = info.get("total_token_usage")
    if not isinstance(uso, dict):
        return None
    return {"input": uso.get("input_tokens"), "output": uso.get("output_tokens"),
            "reasoning": uso.get("reasoning_output_tokens"),
            "cache": {"read": uso.get("cached_input_tokens")}}


def _entero(v):
    """int sin bool, o None (un token ausente nunca es cero)."""
    return v if isinstance(v, int) and not isinstance(v, bool) else None


def _firma(path: str):
    """Identidad del rollout para la caché de muestras (ruta, tamaño, mtime)."""
    st = os.stat(path)
    return (path, st.st_size, st.st_mtime_ns)


# PULSO-TOKENS: el fondo muestrea cada 10 min. La firma de los rollouts evita
# releerlos si no cambiaron; se guarda la forma traducida, no el archivo crudo.
_CACHE_TOKENS: dict = {}


def _detalle_tokens_codex(paths: list[str]) -> dict:
    """Último `total_token_usage` y modelo de los rollouts (solo lectura).

    Codex acumula en cada evento `token_count`: vale el último, no la suma.
    El modelo viene del `turn_context` más reciente. Sin evento observable
    los totales son None, nunca ceros.
    """
    try:
        firma = tuple(_firma(p) for p in paths)
    except OSError:
        raise KeyError("rollout sin firma") from None
    if firma in _CACHE_TOKENS:
        d = _CACHE_TOKENS[firma]
        return {**d, "totales": dict(d["totales"]) if d["totales"] else None}
    totales = None
    modelo = None
    for path in paths:
        for linea in _lineas_rollout(path):
            try:
                e = json.loads(linea)
            except ValueError:
                continue
            if not isinstance(e, dict):
                continue
            p = e.get("payload") if isinstance(e.get("payload"), dict) else {}
            if e.get("type") == "turn_context" and isinstance(p.get("model"), str):
                modelo = p["model"]
            elif e.get("type") == "event_msg" and p.get("type") == "token_count":
                info = p.get("info") if isinstance(p.get("info"), dict) else {}
                uso = info.get("total_token_usage")
                if isinstance(uso, dict):
                    totales = {"entrada": _entero(uso.get("input_tokens")),
                               "cache": _entero(uso.get("cached_input_tokens")),
                               "salida": _entero(uso.get("output_tokens")),
                               "razonamiento": _entero(uso.get("reasoning_output_tokens"))}
    detalle = {"totales": totales, "modelo": modelo,
               "turnos": [], "compactaciones": 0}
    if len(_CACHE_TOKENS) >= 256:
        _CACHE_TOKENS.clear()
    _CACHE_TOKENS[firma] = detalle
    return {**detalle, "totales": dict(detalle["totales"]) if detalle["totales"] else None}


class Codex(puerto.Harness):
    """Ejecuta el contrato contra la cola y el historial de Codex."""

    CAPACIDADES = CAPACIDADES

    def __init__(self, root: str, capacidades=None, home=None, correr=None):
        super().__init__(root, capacidades)
        self._home = home
        self._correr = correr

    # -- internas -------------------------------------------------------
    def _casa(self) -> str:
        return self._home or os.environ.get("CODEX_HOME") or os.path.expanduser("~/.codex")

    def _db(self) -> sqlite3.Connection:
        """El historial del hilo, por la única apertura con plazo del adapter."""
        return _db(os.path.join(self._casa(), "thread_history_1.sqlite"))

    def _registrados(self) -> dict:
        """{sid: buzon} registrados para este harness."""
        out = {}
        for buzon, entry in pm_sessions.registry(self._root).items():
            if not isinstance(entry, dict) or entry.get("harness", "opencode") != "codex":
                continue
            if entry.get("id"):
                out[entry["id"]] = buzon
        return out

    def _nombre_hilo(self, sid: str) -> str:
        """Titulo del hilo desde el indice de sesiones, o ""."""
        try:
            with open(os.path.join(self._casa(), "session_index.jsonl"),
                      encoding="utf-8") as f:
                for line in f:
                    try:
                        e = json.loads(line)
                    except ValueError:
                        continue
                    if isinstance(e, dict) and e.get("id") == sid:
                        return e.get("updated_at") or ""
        except OSError:
            pass
        return ""

    def _datos_archivo(self, sid: str) -> dict:
        """Traduce el rollout del hilo al dato neutral del núcleo.

        Sin rollout legible se entrega la sesión mínima con lo que sí está en
        el índice y en `thread_history_1.sqlite`; lo que no hay queda en None.
        """
        casa = self._casa()
        ses = {"id": sid, "parent_id": None, "titulo": None, "directorio": None,
               "time_created": None, "time_updated": None, "model": None,
               "tokens_input": None, "tokens_output": None,
               "tokens_reasoning": None, "tokens_cache_read": None}
        mensajes: list = []
        crudos: list = []
        for path in sorted(_wake()._rollouts(casa, sid)):
            for linea in _lineas_rollout(path):
                try:
                    e = json.loads(linea)
                except ValueError:
                    continue
                if isinstance(e, dict):
                    crudos.append(e)
        # Las salidas de herramienta van después de la llamada: se indexan
        # primero para no perderlas al traducir cada `function_call`.
        salidas: dict = {}
        for e in crudos:
            if e.get("type") == "response_item":
                p = e.get("payload") if isinstance(e.get("payload"), dict) else {}
                if p.get("type") == "function_call_output" and isinstance(p.get("call_id"), str):
                    salidas[p["call_id"]] = _texto_rollout(p.get("output"))
        modelo = None
        tokens = None
        for e in crudos:
            tipo = e.get("type")
            p = e.get("payload") if isinstance(e.get("payload"), dict) else {}
            ts = _ms(e.get("timestamp") or p.get("timestamp"))
            if ts is not None:
                if ses["time_created"] is None:
                    ses["time_created"] = ts
                ses["time_updated"] = ts
            if tipo in ("session_meta", "turn_context") and isinstance(p.get("cwd"), str):
                ses["directorio"] = p["cwd"]
            if tipo == "turn_context" and isinstance(p.get("model"), str):
                modelo = p["model"]
            elif tipo == "event_msg":
                subtipo = p.get("type")
                if subtipo == "user_message":
                    mensajes.append({"tipo": "user", "data": {
                        "text": _texto_rollout(p.get("message")),
                        "time": {"created": ts}}})
                elif subtipo == "token_count":
                    encontrados = _tokens_rollout(p.get("info"))
                    if encontrados is not None:
                        tokens = encontrados
                elif "compact" in str(subtipo).lower():
                    mensajes.append({"tipo": "compaction", "data": p})
            elif tipo == "response_item":
                subtipo = p.get("type")
                if subtipo == "message":
                    partes = []
                    contenido = p.get("content")
                    if isinstance(contenido, list):
                        for c in contenido:
                            if (isinstance(c, dict) and c.get("type") in
                                    ("input_text", "output_text", "text")
                                    and isinstance(c.get("text"), str)):
                                partes.append({"type": "text", "text": c["text"]})
                    if isinstance(p.get("model"), str):
                        modelo = p["model"]
                    datos = {"content": partes, "time": {"created": ts}}
                    if modelo:
                        datos["model"] = modelo
                    mensajes.append({"tipo": "assistant" if p.get("role") == "assistant"
                                     else "user", "data": datos})
                elif subtipo == "function_call":
                    try:
                        entrada = json.loads(p.get("arguments") or "{}")
                    except (TypeError, ValueError):
                        entrada = {}
                    salida = salidas.get(p.get("call_id"), "")
                    datos = {"content": [{"type": "tool",
                                          "name": p.get("name") or "?",
                                          "state": {
                                              "input": entrada if isinstance(entrada, dict) else {},
                                              "metadata": {},
                                              "content": ([{"type": "text", "text": salida}]
                                                          if salida else [])},
                                          "time": {"created": ts, "completed": ts}}],
                             "time": {"created": ts}}
                    if modelo:
                        datos["model"] = modelo
                    mensajes.append({"tipo": "assistant", "data": datos})
        if tokens is not None:
            ses["tokens_input"] = tokens["input"]
            ses["tokens_output"] = tokens["output"]
            ses["tokens_reasoning"] = tokens["reasoning"]
            ses["tokens_cache_read"] = tokens["cache"]["read"]
            # Un solo mensaje lleva el uso acumulado: el núcleo lo suma, no
            # debe contar el mismo `token_count` una vez por mensaje.
            for m in reversed(mensajes):
                if m["tipo"] == "assistant":
                    m["data"]["tokens"] = tokens
                    break
        if ses["titulo"] is None or ses["time_created"] is None:
            try:
                with open(os.path.join(casa, "session_index.jsonl"), encoding="utf-8") as f:
                    for line in f:
                        try:
                            e = json.loads(line)
                        except ValueError:
                            continue
                        if isinstance(e, dict) and e.get("id") == sid:
                            if ses["titulo"] is None and isinstance(e.get("thread_name"), str):
                                ses["titulo"] = e["thread_name"]
                            if ses["time_created"] is None:
                                ses["time_created"] = _ms(e.get("updated_at"))
                            break
            except OSError:
                pass
        if ses["time_created"] is None:
            try:
                db = _db(os.path.join(casa, "thread_history_1.sqlite"))
                try:
                    fila = db.execute(
                        "select min(started_at), max(completed_at) from thread_turns"
                        " where thread_id = ?", (sid,)).fetchone()
                finally:
                    db.close()
                if fila:
                    ses["time_created"] = _ms(fila[0])
                    if fila[1] is not None:
                        ses["time_updated"] = _ms(fila[1])
            except sqlite3.Error:
                pass
        ses["model"] = modelo
        return {"id": sid, "sesion": ses, "mensajes": mensajes,
                "hijas": [], "padres": []}

    # -- cuota ----------------------------------------------------------
    def cuota_agotada(self, salida: str, ahora=None):
        """Hora de reanudación si ESTE proveedor dice que se le acabó la cuota.

        El texto vive solo aquí: el núcleo recibe un datetime o None.
        """
        texto = salida or ""
        if "usage limit" not in texto.lower():
            return None
        ahora = ahora or datetime.datetime.now().astimezone()
        aviso = re.search(r"try again at\s+([^\n\r]+)", texto, re.I)
        if aviso:
            fecha = _fecha_reanudacion(aviso.group(1))
            if fecha is not None:
                return fecha
        # Sin hora en el mensaje: umbral único del proyecto.
        return ahora + datetime.timedelta(minutes=umbrales.cuota_reanudar)

    # -- basica ---------------------------------------------------------
    def sesiones(self, root: str) -> list:
        self._pide("sesiones", root)
        return [{"id": sid, "rol": "pm", "buzon": buzon, "ticket": None,
                 "padre": None, "directorio": ""}
                for sid, buzon in sorted(self._registrados().items())]

    def encontrar(self, root: str, buzon: str):
        self._pide("encontrar", root)
        try:
            return pm_sessions.sesion(root, inbox.plain(buzon), "codex")
        except (OSError, ValueError):
            return None

    def estado(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.BASICA, "estado")
        if sid not in self._registrados():
            try:
                uuid.UUID(sid)
            except (AttributeError, TypeError, ValueError):
                raise KeyError(f"sesion desconocida {sid!r}") from None
        casa = self._casa()
        ocupada = bool(_wake().sesion_ocupada(sid, home=casa,
                                             frescura_s=umbrales.POR_DEFECTO[
                                                 "codex_ocupada_frescura_s"]))
        desde = ""
        patron = os.path.join(casa, "sessions", "*", "*", "*",
                              f"rollout-*-{sid}.jsonl.zst")
        try:
            mtimes = [os.path.getmtime(p) for p in glob.glob(patron)]
            if mtimes:
                desde = _iso(max(mtimes))
        except OSError:
            pass
        return {"estado": "ocupada" if ocupada else "inactiva", "desde": desde}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        registrados = self._registrados()
        if wake_nucleo.saltar_cuota(self._root, registrados.get(sid, ""), NOMBRE) is not None:
            return False  # pausado: no se invoca el binario de este harness
        if sid not in registrados:
            raise KeyError(f"sesion desconocida {sid!r}")
        try:
            casa = self._casa()
            if bool(_wake().sesion_ocupada(sid, home=casa)):
                raise puerto.SesionOcupada(f"sesion ocupada {sid!r}: el turno no se interfiere")
            buzon = registrados[sid]
            return bool(_wake().entregar_aviso(self._root, buzon, sid, texto,
                                               runner=self._correr))
        except Exception as e:
            reanudar = self.cuota_agotada(str(e))
            if reanudar is not None:
                wake_nucleo.atender_cuota(self._root, NOMBRE, reanudar)
                return False
            raise

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """Cupo de Codex: regla común del puerto sobre el estado del hilo."""
        return puerto.vivas_por_estado(self, root, entradas)

    # -- historial ------------------------------------------------------
    def ultimo_turno(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "ultimo_turno")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        vacio: dict = {"prompt": "", "herramientas": [], "shell": [], "cuando": ""}
        try:
            db = self._db()
        except sqlite3.Error:
            return vacio
        try:
            try:
                filas = db.execute("select status, started_at, completed_at from thread_turns"
                                   " where thread_id = ? order by rowid desc limit 1",
                                   (sid,)).fetchall()
            except sqlite3.Error:
                return vacio
            if not filas:
                return dict(vacio, cuando=_iso(self._nombre_hilo(sid)))
            status, inicio, fin = filas[0]
            herramientas = ([{"tool": "turno", "inicio": _iso(inicio or fin)}]
                            if status == "inProgress" else [])
            cuando = _iso(fin or inicio) or _iso(self._nombre_hilo(sid))
            return {"prompt": "", "herramientas": herramientas, "shell": [],
                    "cuando": cuando}
        finally:
            try:
                db.close()
            except Exception:
                pass

    # -- historial ------------------------------------------------------
    def detalle_sesion(self, sid: str) -> dict:
        """Totales y modelo del rollout de Codex (PULSO-TOKENS, solo lectura).

        Acepta cualquier UUID: el PO Codex aún no está en `pm_sessions` y el
        registro se hace por `wake.py --pm` en el checkout principal, no aquí.
        """
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "detalle_sesion")
        paths = sorted(_wake()._rollouts(self._casa(), sid))
        if not paths:
            raise KeyError(f"sesion sin rollout {sid!r}")
        return _detalle_tokens_codex(paths)

    # -- archivo y borrado ----------------------------------------------
    def archivar(self, sid: str, destino: str) -> str:
        puerto.exigir(self._capacidades, puerto.BORRAR, "archivar")
        if sid not in self._registrados():
            try:
                uuid.UUID(sid)
            except (AttributeError, TypeError, ValueError):
                raise KeyError(f"sesion desconocida {sid!r}") from None
        raiz = os.path.dirname(os.path.abspath(destino))
        _archivo().archivar(self._datos_archivo(sid), raiz, sid)
        os.makedirs(destino, exist_ok=True)
        return destino

    def borrar(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BORRAR, "borrar")
        if sid not in self._registrados():
            try:
                uuid.UUID(sid)
            except (AttributeError, TypeError, ValueError):
                return False
        borrados = False
        for path in _wake()._rollouts(self._casa(), sid):
            try:
                os.remove(path)
                borrados = True
            except OSError:
                pass
        return borrados

    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = pedido.get("binario") or _wake().codex_bin()
        if not binario:
            raise FileNotFoundError("no hay binario codex (PATH, CODEX_BIN o el bundle de la app)")
        cmd = [binario, "exec", "--json", "-m", pedido.get("modelo") or MODELO_POR_DEFECTO,
               "-C", pedido["directorio"], *sandbox_flags()]
        pedido.setdefault("harness", NOMBRE)
        pedido["cuota_agotada"] = self.cuota_agotada
        return puerto.lanzar_proceso(pedido, cmd, _session_id)

    # -- guard ------------------------------------------------------------
    def instalar_guard(self, repo: str, reglas=None):
        """Declara el guard ausente en este adapter: no instala nada.

        `codex exec` corre por turno (M-1825), sin app-server persistente y sin
        confianza de hook registrada por el dueño: enganchar un PreToolUse aquí
        sería fingir protección. La cubre el hook global de git de
        `decisiones/control-git-2026-11-20.md` (pre-push y `--no-verify`); la
        matriz GUARD sigue `pendiente GUARD-CODEX` hasta que el dueño autorice
        promoverla, que es otro ticket con sus propios candados.
        """
        raise puerto.NoSoportado(
            "codex: guard ausente (codex exec por turno, sin app-server persistente "
            "ni hook confiable); lo cubre el hook global de git de "
            "decisiones/control-git-2026-11-20.md")
