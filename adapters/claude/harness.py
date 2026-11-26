"""Puerto Claude Code: primitivas de vigilancia contra el CLI.

Lee el transcript y manda comandos (`claude stop`, `agents --json`, `rm`, `--bg`).
Solo sesiones CLI: una de app no se despierta ni se informa como viva.
Capacidades PARIDAD-CLAUDE verificadas; guard pendiente. `crear` acepta dobles.
"""
from __future__ import annotations

import datetime
import glob
import importlib.util as _ilu
import json
import os
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402

MATRIZ = puerto.matriz(
    {puerto.GUARD: "GUARD-PUERTO",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "claude 2.1.330: stop/agents --json/rm/--bg; "
    "scripts/tests/test_puerto_adapters.py::ClaudePuertoTest (dobles)")
# MCP-HUERFANOS: `liberar` no aplica a este harness (las sesiones viven en
# transcripts y nada relanza procesos al terminar; la regla por cwd del núcleo
# cubre el retiro). `matriz` no tiene grafía para `no-soporta`, así que se
# declara aquí con su motivo (D-41: verificado o no-soporta, nunca pendiente).
MATRIZ[puerto.LIBERAR] = {"estado": "no-soporta",
                          "motivo": "sin estado que relance procesos: la regla por cwd retira"}
CAPACIDADES = puerto.verificadas(MATRIZ)
# El núcleo se carga por ruta: el adapter no importa módulos de `scripts/`.
def _archivo():
    ruta = os.path.normpath(os.path.join(
        os.path.dirname(os.path.abspath(__file__)), '../../scripts/archivo_sesiones.py'))
    spec = _ilu.spec_from_file_location("nucleo_archivo_claude", ruta)
    mod = _ilu.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


BINARIO_HUMO = "claude"
# FRONTERA-UNICA: literales propios de este harness que R2 veta en el núcleo.
MARCAS = ("claude --resume",)
# Lo que el transcript de Claude no entrega: el núcleo lo deja en 0/None sin
# inventarlo. `usage` trae input/output y a veces caché, nunca razonamiento ni
# el instante del primer token.
AUSENTES = (
    "gen_ai.usage.reasoning.output_tokens",
    "gen_ai.usage.cache_read.input_tokens",
    "espera_primer_token_s",
)

_WAKE = None


def _wake():
    """El driver claude (reuso, sin duplicar su lectura del transcript)."""
    global _WAKE
    if _WAKE is None:
        ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wake.py")
        spec = _ilu.spec_from_file_location("puerto_claude_wake", ruta)
        mod = _ilu.module_from_spec(spec)
        sys.modules["puerto_claude_wake"] = mod
        spec.loader.exec_module(mod)
        _WAKE = mod
    return _WAKE


# GUARD-PUERTO: reglas y entrada del hook viven en adapters/lib/shell_guard.js;
# aquí solo se elige cuál invocar. GUARD sigue pendiente en la matriz: promoverla
# exige tocar candados fuera de los Files de este ticket.
_MARCA_HOOK_STATUS = "status-solo-statuspy"
_MARCA_HOOK_GUARD = "guard-puerto"
_HOOK_URI = json.dumps(Path(os.path.normpath(os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "lib", "shell_guard.js"))).as_uri())


def _comando_hook(marca: str, entrada: str, detalle: str) -> str:
    """El node llama a la entrada compartida con el payload por stdin."""
    js = (f'// {marca} ({detalle}): enforceStatusSoloStatuspy sobre '
          f'eventoDesdeClaude (shell_guard.js)\n'
          f'const g = await import({_HOOK_URI}); g.{entrada}();')
    return "node --input-type=module -e " + shlex.quote(js)


def crear(root: str, capacidades=None, proyectos=None, correr=None, ocupada_fn=None,
          binario=None):
    return Claude(root, capacidades, proyectos=proyectos, correr=correr,
                  ocupada_fn=ocupada_fn, binario=binario)


def sesion_actual():
    """(harness, id) de la sesión que corre este proceso, o None."""
    sid = (os.environ.get("CLAUDE_CODE_SESSION_ID") or "").strip()
    return ("claude", sid) if sid else None


_EJECUTABLES = frozenset({"claude"})


def proceso_sesion(**kw):
    return puerto.proceso_por_ejecutable(_EJECUTABLES, **kw)


def conectar_ancla(repo: str, comando: str, escribir=None) -> bool:
    """Conecta SessionStart usando la fusión común del puerto."""
    return puerto.conectar_ancla_archivo(repo, ".claude/settings.json", comando, escribir)


def _session_id(linea: str) -> str | None:
    """Saca el sid de una linea del stream de `claude --bg` (o del doble)."""
    try:
        evento = json.loads(linea)
    except ValueError:
        return None
    if not isinstance(evento, dict):
        return None
    for clave in ("session_id", "sessionId", "sessionID"):
        sid = evento.get(clave)
        if isinstance(sid, str) and sid:
            return sid
    return None


def _iso(ts) -> str:
    if not ts:
        return ""
    try:
        if isinstance(ts, str):
            return ts
        return datetime.datetime.fromtimestamp(ts, tz=datetime.timezone.utc).isoformat(
            timespec="seconds")
    except (OverflowError, OSError, ValueError):
        return ""


def _iso_ms(ms) -> str:
    """`claude agents --json` da el reloj en milisegundos."""
    if not ms:
        return ""
    try:
        return datetime.datetime.fromtimestamp(ms / 1000, tz=datetime.timezone.utc).isoformat(
            timespec="seconds")
    except (OverflowError, OSError, ValueError):
        return ""


def _esperando(agente: dict) -> bool:
    """Un agente con entrada pendiente es una pregunta abierta (2.1.330)."""
    return (agente.get("status") == "waiting"
            or agente.get("state") == "blocked"
            or "input needed" in (agente.get("waitingFor") or "").lower())


def _entradas(path: str):
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                yield json.loads(line)
            except ValueError:
                continue


def _texto(e) -> str:
    msg = e.get("message") or {}
    contenido = msg.get("content") if isinstance(msg, dict) else None
    if isinstance(contenido, str):
        return contenido
    if isinstance(contenido, list):
        return "".join(c.get("text", "") for c in contenido
                       if isinstance(c, dict) and c.get("type") == "text")
    return ""


def _ms(ts) -> int | None:
    """Timestamp ISO del transcript a ms desde época."""
    if isinstance(ts, (int, float)) and not isinstance(ts, bool):
        return int(ts * 1000) if ts < 1e11 else int(ts)
    if not isinstance(ts, str) or not ts.strip():
        return None
    try:
        dt = datetime.datetime.fromisoformat(ts.strip().replace("Z", "+00:00"))
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=datetime.timezone.utc)
    return int(dt.timestamp() * 1000)


def _tokens(usage) -> dict | None:
    """`message.usage` de Claude a la forma que entiende el núcleo."""
    if not isinstance(usage, dict):
        return None
    toks = {"input": usage.get("input_tokens"),
            "output": usage.get("output_tokens"), "reasoning": None,
            "cache": {"read": usage.get("cache_read_input_tokens")}}
    if all(toks[k] is None for k in ("input", "output")) \
            and toks["cache"]["read"] is None:
        return None
    return toks


def _entero(v):
    """int sin bool, o None (un token ausente nunca es cero)."""
    return v if isinstance(v, int) and not isinstance(v, bool) else None


def _firma(path: str):
    """Identidad del archivo para la caché de muestras (ruta, tamaño, mtime)."""
    st = os.stat(path)
    return (path, st.st_size, st.st_mtime_ns)


# PULSO-TOKENS: el fondo muestrea cada 10 min. La firma del archivo evita
# releer un transcript que no cambió entre muestras; se recuerda la forma ya
# traducida, no el archivo crudo. Tope pequeño: son PM/PO, no devs.
_CACHE_TOKENS: dict = {}


def _detalle_tokens_claude(path: str) -> dict:
    """Totales acumulados y modelo de un transcript (solo lectura).

    Cada mensaje `assistant` trae su `usage` por llamada: se suman para llegar
    al total de la sesión. `entrada` incluye la creación de caché (otro costo
    de entrada); `cache` es solo la lectura de caché, igual que en opencode.
    Sin `usage` observable los totales son None, nunca ceros.
    """
    try:
        firma = _firma(path)
    except OSError:
        raise KeyError(f"transcript sin firma {path!r}") from None
    if firma in _CACHE_TOKENS:
        d = _CACHE_TOKENS[firma]
        return {**d, "totales": dict(d["totales"]) if d["totales"] else None}
    entrada = cache = salida = 0
    modelo = None
    visto = False
    with open(path, encoding="utf-8") as f:
        for linea in f:
            try:
                e = json.loads(linea)
            except ValueError:
                continue
            if not isinstance(e, dict) or e.get("type") != "assistant":
                continue
            msg = e.get("message") if isinstance(e.get("message"), dict) else {}
            if isinstance(msg.get("model"), str) and msg["model"]:
                modelo = msg["model"]
            toks = _tokens(msg.get("usage"))
            if toks is None:
                continue
            visto = True
            creacion = _entero((msg["usage"]).get("cache_creation_input_tokens"))
            entrada += (_entero(toks["input"]) or 0) + (creacion or 0)
            cache += _entero(toks["cache"]["read"]) or 0
            salida += _entero(toks["output"]) or 0
    detalle = {"totales": ({"entrada": entrada, "cache": cache, "salida": salida,
                            "razonamiento": None} if visto else None),
               "modelo": modelo, "turnos": [], "compactaciones": 0}
    if len(_CACHE_TOKENS) >= 256:
        _CACHE_TOKENS.clear()
    _CACHE_TOKENS[firma] = detalle
    return {**detalle, "totales": dict(detalle["totales"]) if detalle["totales"] else None}


def _parte_claude(c, creado) -> dict | None:
    """Una parte de `message.content` a una parte del dato neutral."""
    if not isinstance(c, dict):
        return None
    tipo = c.get("type")
    if tipo == "text":
        return {"type": "text", "text": c.get("text") or ""}
    if tipo == "tool_use":
        entrada = c.get("input") if isinstance(c.get("input"), dict) else {}
        # Claude no fecha cada herramienta: el turno es su única marca temporal.
        return {"type": "tool", "name": c.get("name") or "?",
                "state": {"input": entrada, "metadata": {}, "content": []},
                "time": {"created": creado, "completed": creado}}
    if tipo == "tool_result":
        contenido = c.get("content")
        if isinstance(contenido, list):
            texto = "".join(p.get("text", "") for p in contenido
                            if isinstance(p, dict) and isinstance(p.get("text"), str))
        else:
            texto = contenido if isinstance(contenido, str) else ""
        return {"type": "text", "text": texto}
    return None


def _datos_archivo(path: str, sid: str) -> dict:
    """Traduce el transcript `.jsonl` de Claude al dato neutral del núcleo."""
    ses = {"id": sid, "parent_id": None, "titulo": None, "directorio": None,
           "time_created": None, "time_updated": None, "model": None,
           "tokens_input": None, "tokens_output": None,
           "tokens_reasoning": None, "tokens_cache_read": None}
    mensajes: list = []
    modelo = None
    for e in _entradas(path):
        creado = _ms(e.get("timestamp"))
        if creado is not None:
            if ses["time_created"] is None:
                ses["time_created"] = creado
            ses["time_updated"] = creado
        if ses["directorio"] is None and isinstance(e.get("cwd"), str):
            ses["directorio"] = e["cwd"]
        if e.get("type") == "summary" and ses["titulo"] is None:
            titulo = e.get("summary") or e.get("title")
            if isinstance(titulo, str) and titulo:
                ses["titulo"] = titulo
        tipo = e.get("type")
        if tipo not in ("user", "assistant"):
            continue
        msg = e.get("message") if isinstance(e.get("message"), dict) else {}
        contenido = msg.get("content")
        if tipo == "user":
            if isinstance(contenido, str):
                texto = contenido
            elif isinstance(contenido, list):
                textos = []
                for c in contenido:
                    p = _parte_claude(c, creado)
                    if p and p.get("type") == "text" and p.get("text"):
                        textos.append(p["text"])
                texto = "\n".join(textos)
            else:
                texto = ""
            mensajes.append({"tipo": "user",
                             "data": {"text": texto, "time": {"created": creado}}})
            continue
        partes = []
        if isinstance(contenido, list):
            for c in contenido:
                p = _parte_claude(c, creado)
                if p is not None:
                    partes.append(p)
        elif isinstance(contenido, str):
            partes.append({"type": "text", "text": contenido})
        m = msg.get("model")
        if isinstance(m, str) and m:
            modelo = m
        datos = {"content": partes, "time": {"created": creado}}
        if modelo:
            datos["model"] = modelo
        toks = _tokens(msg.get("usage"))
        if toks is not None:
            datos["tokens"] = toks
            ses["tokens_input"] = toks["input"]
            ses["tokens_output"] = toks["output"]
            ses["tokens_cache_read"] = toks["cache"]["read"]
        mensajes.append({"tipo": "assistant", "data": datos})
    ses["model"] = modelo
    return {"id": sid, "sesion": ses, "mensajes": mensajes,
            "hijas": [], "padres": []}


class Claude(puerto.Harness):
    """Ejecuta el contrato contra transcripts y CLI de Claude Code."""

    CAPACIDADES = CAPACIDADES

    def __init__(self, root: str, capacidades=None, proyectos=None, correr=None,
                 ocupada_fn=None, binario=None):
        super().__init__(root, capacidades)
        self._proyectos = proyectos
        self._correr = correr
        self._ocupada_fn = ocupada_fn
        self._binario = binario

    # -- internas -------------------------------------------------------
    def _bin_cli(self) -> str:
        return self._binario or shutil.which("claude") or _wake().claude()

    def _cli(self, argumentos: list):
        """Corre un subcomando del CLI. `correr` es el doble de los tests."""
        cmd = [self._bin_cli(), *argumentos]
        if self._correr is not None:
            r = self._correr(cmd)
        else:
            r = subprocess.run(cmd, stdin=subprocess.DEVNULL,
                               capture_output=True, text=True)
        if getattr(r, "returncode", 0) != 0:
            salida = (getattr(r, "stderr", "") or getattr(r, "stdout", "")
                      or f"exit {r.returncode}")
            raise RuntimeError(str(salida).strip())
        return r

    def _agentes(self) -> list:
        """`claude agents --json`: estado real de sesiones interactivas y bg."""
        try:
            datos = json.loads(getattr(self._cli(["agents", "--json"]), "stdout", "") or "[]")
        except ValueError:
            return []
        return datos if isinstance(datos, list) else []

    def _id_corto(self, sid: str) -> str:
        """El id que `stop`/`rm` entienden (8 chars) desde el sessionId completo."""
        for agente in self._agentes():
            if agente.get("sessionId") == sid and agente.get("id"):
                return agente["id"]
        return sid

    def _viva(self, sid: str) -> str:
        """Transcript de una sesion CLI viva; si no, SesionMuerta."""
        if sid not in self._registrados():
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        path = self._transcript(sid)
        if path is None or _wake().es_de_app(sid, path):
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        return path

    def _registrados(self) -> dict:
        """{sid: buzon} registrados para este harness."""
        out = {}
        for buzon, entry in pm_sessions.registry(self._root).items():
            if not isinstance(entry, dict) or entry.get("harness", "opencode") != "claude":
                continue
            if entry.get("id"):
                out[entry["id"]] = buzon
        return out

    def _transcript(self, sid: str) -> str | None:
        base = self._proyectos or _wake().dir_proyectos()
        hits = glob.glob(os.path.join(base, "*", sid + ".jsonl"))
        return hits[0] if hits else None

    def _ocupada(self, sid: str) -> bool:
        if self._ocupada_fn is not None:
            return bool(self._ocupada_fn(sid))
        return bool(_wake().sesion_ocupada(sid))

    # -- basica ---------------------------------------------------------
    def sesiones(self, root: str) -> list:
        self._pide("sesiones", root)
        out = []
        for sid, buzon in sorted(self._registrados().items()):
            path = self._transcript(sid)
            if path is None:
                continue  # sin transcript no hay prueba de sesion CLI
            directorio = ""
            try:
                for e in _entradas(path):
                    if isinstance(e, dict) and e.get("cwd"):
                        directorio = e["cwd"]
            except OSError:
                pass
            out.append({"id": sid, "rol": "pm", "buzon": buzon, "ticket": None,
                        "padre": None, "directorio": directorio})
        return out

    def encontrar(self, root: str, buzon: str):
        self._pide("encontrar", root)
        try:
            sid = pm_sessions.sesion(root, inbox.plain(buzon), "claude")
        except (OSError, ValueError):
            return None
        if not sid or self._transcript(sid) is None:
            return None
        return sid

    def estado(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.BASICA, "estado")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        path = self._transcript(sid)
        if path is None or _wake().es_de_app(sid, path):
            return {"estado": "muerta", "desde": ""}
        desde = _iso(os.path.getmtime(path)) if os.path.exists(path) else ""
        return {"estado": "ocupada" if self._ocupada(sid) else "inactiva",
                "desde": desde}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        path = self._transcript(sid)
        if path is None or _wake().es_de_app(sid, path):
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        if self._ocupada(sid):
            raise puerto.SesionOcupada(f"sesion ocupada {sid!r}: el turno no se interfiere")
        buzon = self._registrados()[sid]
        w = _wake()
        parches = []
        if self._proyectos is not None:
            parches.append(("dir_proyectos", w.dir_proyectos))
            w.dir_proyectos = lambda: self._proyectos
        if self._ocupada_fn is not None:
            parches.append(("sesion_ocupada", w.sesion_ocupada))
            w.sesion_ocupada = lambda sid_, **kw: bool(self._ocupada_fn(sid_))
        try:
            ok = w.entregar_aviso(self._root, buzon, sid, texto, correr=self._correr)
        finally:
            for nombre, anterior in reversed(parches):
                setattr(w, nombre, anterior)
        return bool(ok)

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """Cupo de Claude: regla común del puerto sobre el transcript."""
        return puerto.vivas_por_estado(self, root, entradas)

    # -- historial ------------------------------------------------------
    def ultimo_turno(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "ultimo_turno")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        vacio: dict = {"prompt": "", "herramientas": [], "shell": [], "cuando": ""}
        path = self._transcript(sid)
        if path is None:
            return vacio
        try:
            entradas = [e for e in _entradas(path) if isinstance(e, dict)]
        except OSError:
            return vacio
        if not entradas:
            return vacio
        prompt = ""
        for e in reversed(entradas):
            if e.get("type") == "user":
                msg = e.get("message") or {}
                contenido = msg.get("content") if isinstance(msg, dict) else None
                if isinstance(contenido, str):
                    prompt = contenido
                    break
                if isinstance(contenido, list) and contenido and all(
                        isinstance(c, dict) and c.get("type") == "tool_result"
                        for c in contenido):
                    continue
                break
        herramientas: list = []
        shell: list = []
        ultimo = entradas[-1]
        if ultimo.get("type") == "assistant":
            msg = ultimo.get("message") or {}
            contenido = msg.get("content") if isinstance(msg, dict) else []
            partes = contenido if isinstance(contenido, list) else []
            if any(isinstance(c, dict) and c.get("type") == "tool_use" for c in partes):
                for c in partes:
                    if not (isinstance(c, dict) and c.get("type") == "tool_use"):
                        continue
                    nombre = c.get("name") or "desconocida"
                    herramientas.append({"tool": nombre,
                                         "inicio": _iso(ultimo.get("timestamp"))})
                    entrada = c.get("input") if isinstance(c.get("input"), dict) else None
                    if nombre == "Bash" and entrada and entrada.get("command"):
                        shell.append(entrada["command"])
        cuando = _iso(entradas[-1].get("timestamp"))
        if not cuando:
            try:
                cuando = _iso(os.path.getmtime(path))
            except OSError:
                cuando = ""
        return {"prompt": prompt, "herramientas": herramientas, "shell": shell,
                "cuando": cuando}

    # -- historial ------------------------------------------------------
    def detalle_sesion(self, sid: str) -> dict:
        """Totales y modelo del transcript de Claude (PULSO-TOKENS, solo lectura)."""
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "detalle_sesion")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        path = self._transcript(sid)
        if path is None:
            raise KeyError(f"sesion sin transcript {sid!r}")
        return _detalle_tokens_claude(path)

    # -- control de turno -----------------------------------------------
    def interrumpir(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.INTERRUMPIR, "interrumpir")
        self._viva(sid)
        if not self._ocupada(sid):
            return False
        self._cli(["stop", self._id_corto(sid)])
        return True

    # -- preguntas ------------------------------------------------------
    def preguntas(self, sid: str) -> list:
        puerto.exigir(self._capacidades, puerto.PREGUNTAS, "preguntas")
        self._viva(sid)
        return [{"id": a["id"], "texto": a.get("waitingFor") or "",
                 "desde": _iso_ms(a.get("startedAt"))}
                for a in self._agentes()
                if a.get("sessionId") == sid and a.get("id") and _esperando(a)]

    def cancelar_pregunta(self, sid: str, qid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.PREGUNTAS, "cancelar_pregunta")
        raise puerto.NoSoportado(
            "claude no puede cancelar una pregunta sola: stop <id> corta la sesion")

    # -- archivo y borrado ----------------------------------------------
    def archivar(self, sid: str, destino: str) -> str:
        puerto.exigir(self._capacidades, puerto.BORRAR, "archivar")
        path = self._transcript(sid)
        if path is None:
            raise KeyError(f"sesion desconocida {sid!r}")
        raiz = os.path.dirname(os.path.abspath(destino))
        _archivo().archivar(_datos_archivo(path, sid), raiz, sid)
        os.makedirs(destino, exist_ok=True)
        return destino

    def borrar(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BORRAR, "borrar")
        if sid not in self._registrados():
            return False
        self._cli(["rm", self._id_corto(sid)])
        return True

    # -- lanzamiento ----------------------------------------------------
    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = pedido.get("binario") or self._bin_cli()
        cmd = [binario, "--bg", "-n", pedido["titulo"]]
        return puerto.lanzar_proceso(pedido, cmd, _session_id)

    # -- guard ------------------------------------------------------------
    def _instalar_hook(self, repo: str, marca: str, comando: str) -> str:
        """Escribe un PreToolUse en `.claude/settings.json`, sin tocar ajenos."""
        ruta = os.path.join(repo, ".claude", "settings.json")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        datos = {}
        if os.path.exists(ruta):
            try:
                with open(ruta, encoding="utf-8") as f:
                    datos = json.load(f)
            except (OSError, ValueError):
                datos = {}
        if not isinstance(datos, dict):
            datos = {}
        hooks = datos.setdefault("hooks", {})
        if not isinstance(hooks, dict):
            hooks = datos["hooks"] = {}
        entradas = hooks.setdefault("PreToolUse", [])
        if not isinstance(entradas, list):
            entradas = hooks["PreToolUse"] = []
        if not any(marca in json.dumps(e) for e in entradas):
            entradas.append({"matcher": "Edit|Write|MultiEdit|Bash",
                             "hooks": [{"type": "command", "command": comando}]})
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump(datos, f, indent=2, ensure_ascii=False)
            f.write("\n")
        return ruta

    def instalar_guard(self, repo: str, reglas=None):
        """Instala STATUS con su marca, o el guard completo con la de GUARD."""
        if reglas == [_MARCA_HOOK_STATUS]:
            entrada, detalle, marca = "hookClaudeStatus", _MARCA_HOOK_STATUS, _MARCA_HOOK_STATUS
        elif reglas is None:
            puerto.exigir(self._capacidades, puerto.GUARD, "instalar_guard")
            entrada, detalle, marca = "hookClaudeGuard", "reglas compartidas", _MARCA_HOOK_GUARD
        elif reglas == [_MARCA_HOOK_GUARD]:
            entrada, detalle, marca = "hookClaudeGuard", "reglas compartidas", _MARCA_HOOK_GUARD
        else:
            raise ValueError(f"reglas desconocidas para el guard de claude: {reglas!r}")
        return self._instalar_hook(repo, marca, _comando_hook(marca, entrada, detalle))
