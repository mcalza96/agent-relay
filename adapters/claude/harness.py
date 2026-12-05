"""Puerto Claude Code: transcript + stop/agents/rm/--bg; solo CLI, con dobles."""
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

MATRIZ = puerto.matriz(
    {puerto.ENTORNO: "HARNESS-MATRIZ-F2",
     puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2", puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2",
     puerto.CUOTA: "HARNESS-MATRIZ-F2", puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "claude 2.1.330: stop/agents --json/rm/--bg; scripts/tests/unit/sweep/test_puerto_adapters.py::ClaudePuertoTest (dobles)")
# MCP-HUERFANOS: sin proceso que relanzar; la regla por cwd del núcleo retira.
MATRIZ[puerto.LIBERAR] = {"estado": "no-soporta",
                          "motivo": "sin estado que relance procesos: la regla por cwd retira"}
MATRIZ[puerto.COMPACTAR] = {"estado": "no-soporta",
                            "motivo": "Claude Code autocompacta solo; sin API de compactación a pedido"}
CAPACIDADES = puerto.verificadas(MATRIZ)

BINARIO_HUMO = "claude"
# FRONTERA-UNICA: literales propios (R2 los veta en el núcleo); sin razonamiento.
MARCAS = ("claude --resume",)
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


# GUARD-PUERTO: reglas en adapters/lib/shell_guard.js; el dev las lleva por `--settings`.
# La traducción del payload y las entradas del hook viven en hook.js de este adapter.
_MARCA_HOOK_STATUS = "status-solo-statuspy"
_MARCA_HOOK_GUARD = "guard-puerto"
_MATCHER = "Edit|Write|MultiEdit|Bash"
_HOOK_URI = json.dumps(Path(os.path.normpath(os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "hook.js"))).as_uri())


def _comando_hook(marca: str, entrada: str, detalle: str) -> str:
    """El node llama a la entrada del adapter con el payload por stdin."""
    js = (f'// {marca} ({detalle}): enforceStatusSoloStatuspy sobre '
          f'eventoDesdeClaude / hookClaudeGuard (shell_guard.js)\n'
          f'const g = await import({_HOOK_URI}); g.default.{entrada}();')
    return "node --input-type=module -e " + shlex.quote(js)


def crear(root: str, capacidades=None, contexto=None, proyectos=None, correr=None,
          ocupada_fn=None, binario=None):
    return Claude(root, capacidades, contexto=contexto, proyectos=proyectos,
                  correr=correr, ocupada_fn=ocupada_fn, binario=binario)


VARIABLES_SESION = ("CLAUDE_CODE_SESSION_ID",)
def sesion_actual():
    sid = (os.environ.get(VARIABLES_SESION[0]) or "").strip()
    return ("claude", sid) if sid else None


_EJECUTABLES = frozenset({"claude"})


def proceso_sesion(**kw):
    return puerto.proceso_por_ejecutable(_EJECUTABLES, **kw)


def conectar_ancla(repo: str, comando: str, escribir=None) -> bool:
    """SessionStart + plugin `buzon-relay`, sin perder nada de lo ajeno.

    El ancla se fusiona en el chokepoint del puerto; aquí solo se captura su
    texto para agregar marketplace, plugin y el argv en una sola escritura.
    No toca `~/.claude/settings.json` ni resuelve rutas para el plugin.
    """
    ruta = os.path.join(repo, ".claude", "settings.json")
    capturado: dict = {}
    if not puerto.conectar_ancla_archivo(
            repo, ".claude/settings.json", comando,
            lambda d, t: capturado.setdefault("texto", t)):
        return False
    try:
        texto = capturado["texto"]
    except KeyError:
        try:
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            texto = "{}"
    datos = json.loads(texto)
    raiz = os.path.normpath(os.path.join(os.path.dirname(__file__), "..", ".."))
    argv = shlex.split(comando)
    if argv[-1:] == ["ancla"]:
        argv.pop()
    for clave, valor in (
        ("extraKnownMarketplaces", {"agent-relay": {
            "source": {"source": "directory", "path": raiz}}}),
        ("enabledPlugins", {"buzon-relay@agent-relay": True}),
        ("env", {"AGENT_RELAY_RELAY": json.dumps(argv)}),
    ):
        sub = datos.get(clave)
        if not isinstance(sub, dict):
            sub = datos[clave] = {}
        sub.update(valor)
    nuevo = json.dumps(datos, ensure_ascii=False, indent=2) + "\n"
    if nuevo != texto:
        try:
            (escribir or (lambda d, t: Path(d).write_text(t, encoding="utf-8")))(ruta, nuevo)
        except OSError:
            return False
    return True


def _session_id(linea: str) -> str | None:  # sid de una línea JSON del CLI (o del doble)
    try:
        e = json.loads(linea)
    except ValueError:
        return None
    return next((e[k] for k in ("session_id", "sessionId", "sessionID") if isinstance(e.get(k), str) and e[k]),
                None) if isinstance(e, dict) else None


def _iso(ts, divisor=1) -> str:
    """Segundos desde época; `divisor=1000` para el reloj en ms del CLI."""
    if not ts:
        return ""
    try:
        if isinstance(ts, str):
            return ts
        return datetime.datetime.fromtimestamp(
            ts / divisor, tz=datetime.timezone.utc).isoformat(timespec="seconds")
    except (OverflowError, OSError, ValueError, TypeError):
        return ""


_iso_ms = lambda ms: _iso(ms, 1000)


def _esperando(agente: dict) -> bool:
    """Un agente con entrada pendiente es una pregunta abierta (2.1.330)."""
    return (agente.get("status") == "waiting"
            or agente.get("state") == "blocked"
            or "input needed" in (agente.get("waitingFor") or "").lower())


def _paso_cwd(directorio, e):
    return e["cwd"] if isinstance(e, dict) and e.get("cwd") else directorio


def _paso_turno(estado: dict, e) -> dict:
    """Pliega una entrada del transcript en el estado que devuelve `ultimo_turno`.

    Misma regla que el barrido inverso de antes: el último prompt de usuario
    (tool_results no abren turno; un usuario con texto propio fija el prompt),
    las herramientas del último `assistant` y el sello de la última entrada.
    """
    if not isinstance(e, dict):
        return estado
    herramientas: list = []
    shell: list = []
    prompt, fijo = estado["prompt"], estado["fijo"]
    if not fijo and e.get("type") == "user":
        msg = e.get("message") or {}
        contenido = msg.get("content") if isinstance(msg, dict) else None
        if isinstance(contenido, str):
            prompt = contenido
        elif not (isinstance(contenido, list) and contenido and all(
                isinstance(c, dict) and c.get("type") == "tool_result"
                for c in contenido)):
            fijo = True  # el usuario tomó la palabra: lo anterior ya no cuenta
    if e.get("type") == "assistant":
        msg = e.get("message") or {}
        contenido = msg.get("content") if isinstance(msg, dict) else []
        partes = contenido if isinstance(contenido, list) else []
        if any(isinstance(c, dict) and c.get("type") == "tool_use" for c in partes):
            for c in partes:
                if not (isinstance(c, dict) and c.get("type") == "tool_use"):
                    continue
                nombre = c.get("name") or "desconocida"
                herramientas.append({"tool": nombre, "inicio": _iso(e.get("timestamp"))})
                entrada = c.get("input") if isinstance(c.get("input"), dict) else None
                if nombre == "Bash" and entrada and entrada.get("command"):
                    shell.append(entrada["command"])
    return {"prompt": prompt, "fijo": fijo, "herramientas": herramientas,
            "shell": shell, "cuando": _iso(e.get("timestamp")), "visto": True}


def _entradas(path: str):
    with open(path, encoding="utf-8") as f:
        for line in f:
            try:
                yield json.loads(line)
            except ValueError:
                pass


def _texto(e) -> str:
    msg = e.get("message") or {}
    c = msg.get("content") if isinstance(msg, dict) else None
    if isinstance(c, str):
        return c
    return "".join(x.get("text", "") for x in c if isinstance(x, dict)
                   and x.get("type") == "text") if isinstance(c, list) else ""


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
    return int((dt if dt.tzinfo else dt.replace(
        tzinfo=datetime.timezone.utc)).timestamp() * 1000)


def _tokens(usage) -> dict | None:
    """`message.usage` de Claude a la forma que entiende el núcleo."""
    if not isinstance(usage, dict):
        return None
    t = {"input": usage.get("input_tokens"), "output": usage.get("output_tokens"),
         "reasoning": None, "cache": {"read": usage.get("cache_read_input_tokens")}}
    return None if (t["input"] is None and t["output"] is None
                    and t["cache"]["read"] is None) else t


# PULSO-TOKENS: cache por firma del transcript; el fondo muestrea cada 10 min.
_CACHE_TOKENS: dict = {}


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
        texto = ("".join(p.get("text", "") for p in contenido if isinstance(p, dict)
                         and isinstance(p.get("text"), str)) if isinstance(contenido, list)
                 else contenido if isinstance(contenido, str) else "")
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
            ses["time_created"] = ses["time_created"] or creado
            ses["time_updated"] = creado
        if ses["directorio"] is None and isinstance(e.get("cwd"), str):
            ses["directorio"] = e["cwd"]
        if e.get("type") == "summary" and ses["titulo"] is None:
            titulo = e.get("summary") or e.get("title")
            ses["titulo"] = titulo if isinstance(titulo, str) and titulo else None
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
        partes = ([p for c in contenido if (p := _parte_claude(c, creado)) is not None]
                  if isinstance(contenido, list)
                  else [{"type": "text", "text": contenido}] if isinstance(contenido, str) else [])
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

    def __init__(self, root: str, capacidades=None, contexto=None, proyectos=None,
                 correr=None, ocupada_fn=None, binario=None):
        super().__init__(root, capacidades)
        self._ctx = contexto if contexto is not None else puerto.contexto(root)
        self._proyectos = proyectos
        self._correr = correr
        self._ocupada_fn = ocupada_fn
        self._binario = binario

    def _bin_cli(self) -> str:
        return self._binario or shutil.which("claude") or _wake()._claude()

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

    def _agentes(self) -> list:  # `claude agents --json`: sesiones interactivas y bg
        try:
            datos = json.loads(getattr(self._cli(["agents", "--json"]), "stdout", "") or "[]")
        except ValueError:
            return []
        return datos if isinstance(datos, list) else []

    def _id_corto(self, sid: str) -> str:  # el id de `stop`/`rm` (8 chars) desde el sessionId
        return next((a["id"] for a in self._agentes() if a.get("sessionId") == sid and a.get("id")), sid)

    def _viva(self, sid: str) -> str:
        """Transcript de una sesion CLI viva; si no, SesionMuerta."""
        if sid not in self._registrados():
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        path = self._transcript(sid)
        if path is None or _wake()._es_de_app(sid, path):
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        return path

    def _registrados(self) -> dict:  # {sid: buzon} registrados para este harness
        out = {}
        for buzon, entry in self._ctx["registro"].registry(self._root).items():
            if not isinstance(entry, dict) or entry.get("harness", "opencode") != "claude":
                continue
            if entry.get("id"):
                out[entry["id"]] = buzon
        return out

    def _transcript(self, sid: str) -> str | None:
        base = self._proyectos or _wake()._dir_proyectos()
        hits = glob.glob(os.path.join(base, "*", sid + ".jsonl"))
        return hits[0] if hits else None

    def _ocupada(self, sid: str) -> bool:
        if self._ocupada_fn is not None:
            return bool(self._ocupada_fn(sid))
        return bool(_wake()._sesion_ocupada(sid))

    def sesiones(self, root: str) -> list:
        self._pide("sesiones", root)
        out = []
        for sid, buzon in sorted(self._registrados().items()):
            path = self._transcript(sid)
            if path is None:
                continue  # sin transcript no hay prueba de sesion CLI
            try:  # TRANSCRIPT-INCREMENTAL: solo las lineas nuevas desde la ultima vez
                directorio = _wake()._plegar(path, "cwd", _paso_cwd, "")
            except OSError:
                directorio = ""
            out.append({"id": sid, "rol": "pm", "buzon": buzon, "ticket": None,
                        "padre": None, "directorio": directorio})
        return out

    def encontrar(self, root: str, buzon: str):
        self._pide("encontrar", root)
        try:
            sid = self._ctx["registro"].sesion(
                root, self._ctx["plano"](buzon), "claude")
        except (OSError, ValueError):
            return None
        return sid if sid and self._transcript(sid) is not None else None

    def estado(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.BASICA, "estado")
        path, pm = self._transcript(sid), sid in self._registrados()
        if path is None and not pm:  # un dev no se registra: basta su transcript (DEV-CLAUDE-SID)
            raise KeyError(f"sesion desconocida {sid!r}")
        if path is None:
            return {"estado": "muerta", "desde": ""}
        ocupada = self._ocupada(sid) if pm else next((a.get("status") or a.get("state") for a in self._agentes()
                                                      if a.get("sessionId") == sid), None) not in (None, "idle", "done", "stopped")
        out = {"estado": "ocupada" if ocupada else "inactiva", "desde": _iso(os.path.getmtime(path)) if os.path.exists(path) else ""}
        return out if not _wake()._es_de_app(sid, path) else {**out, "despertable": False}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        path = self._transcript(sid)
        if path is None:
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        if self._ocupada(sid):
            raise puerto.SesionOcupada(f"sesion ocupada {sid!r}: el turno no se interfiere")
        buzon = self._registrados()[sid]
        w = _wake()
        parches = []
        if self._proyectos is not None:
            parches.append(("_dir_proyectos", w._dir_proyectos))
            w._dir_proyectos = lambda: self._proyectos
        if self._ocupada_fn is not None:
            parches.append(("_sesion_ocupada", w._sesion_ocupada))
            w._sesion_ocupada = lambda sid_, **kw: bool(self._ocupada_fn(sid_))
        try:
            ok = w._entregar_aviso(self._root, buzon, sid, texto,
                                   correr=self._correr,
                                   registrar=self._ctx["registrar"])
        finally:
            for nombre, anterior in reversed(parches):
                setattr(w, nombre, anterior)
        return bool(ok)

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """Cupo de Claude: regla común del puerto sobre el transcript."""
        return puerto.vivas_por_estado(self, root, entradas)

    def ultimo_turno(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "ultimo_turno")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        vacio: dict = {"prompt": "", "herramientas": [], "shell": [], "cuando": ""}
        path = self._transcript(sid)
        if path is None:
            return vacio
        try:
            # TRANSCRIPT-INCREMENTAL: el check de la pasada preguntaba el turno
            # de cada PM y `ultimo_turno` releía el transcript entero. Reusa el
            # mismo pliegue (inodo + offset) que `sesiones` y el panel.
            estado = _wake()._plegar(path, "turno", _paso_turno,
                                     {"prompt": "", "fijo": False,
                                      "herramientas": [], "shell": [],
                                      "cuando": "", "visto": False})
        except OSError:
            return vacio
        if not estado["visto"]:
            return vacio
        cuando = estado["cuando"]
        if not cuando:
            try:
                cuando = _iso(os.path.getmtime(path))
            except OSError:
                cuando = ""
        return {"prompt": estado["prompt"], "herramientas": estado["herramientas"],
                "shell": estado["shell"], "cuando": cuando}

    def detalle_sesion(self, sid: str) -> dict:
        """Totales y modelo del transcript (PULSO-TOKENS, solo lectura)."""
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "detalle_sesion")
        if sid not in self._registrados():
            raise KeyError(f"sesion desconocida {sid!r}")
        path = self._transcript(sid)
        if path is None:
            raise KeyError(f"sesion sin transcript {sid!r}")
        if (k := (path, os.stat(path).st_size, os.stat(path).st_mtime_ns)) in _CACHE_TOKENS:
            return _CACHE_TOKENS[k]
        t = [0, 0, 0]
        modelo = None
        for e in _entradas(path):
            if not isinstance(e, dict) or e.get("type") != "assistant":
                continue
            msg = e.get("message") if isinstance(e.get("message"), dict) else {}
            modelo = msg.get("model") or modelo
            u = msg.get("usage") if isinstance(msg.get("usage"), dict) else {}
            t[0] += (u.get("input_tokens") or 0) + (u.get("cache_creation_input_tokens") or 0)
            t[1] += u.get("cache_read_input_tokens") or 0
            t[2] += u.get("output_tokens") or 0
        totales = dict(zip(("entrada", "cache", "salida"), t), razonamiento=None) if any(t) else None
        d = {"totales": totales, "modelo": modelo, "turnos": [], "compactaciones": 0}
        if len(_CACHE_TOKENS) >= 256:
            _CACHE_TOKENS.clear()
        _CACHE_TOKENS[k] = d
        return d

    def interrumpir(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.INTERRUMPIR, "interrumpir")
        self._viva(sid)
        if not self._ocupada(sid):
            return False
        self._cli(["stop", self._id_corto(sid)])
        return True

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

    def archivar(self, sid: str, destino: str) -> str:
        puerto.exigir(self._capacidades, puerto.BORRAR, "archivar")
        path = self._transcript(sid)
        if path is None:
            raise KeyError(f"sesion desconocida {sid!r}")
        raiz = os.path.dirname(os.path.abspath(destino))
        self._ctx["archivo"].archivar(_datos_archivo(path, sid), raiz, sid)
        os.makedirs(destino, exist_ok=True)
        return destino

    def borrar(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BORRAR, "borrar")
        if sid not in self._registrados():
            return False
        self._cli(["rm", self._id_corto(sid)])
        return True

    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = pedido.get("binario") or self._bin_cli()
        hook = {"type": "command", "command": _comando_hook(_MARCA_HOOK_GUARD, "guard", "reglas compartidas")}
        cmd = [binario, "--bg", "-n", pedido["titulo"], "--settings", json.dumps(  # DEV-CLAUDE-GUARD
            {"env": {"AGENT_RELAY_BUZON": pedido["buzon"]},  # su buzón, no el del settings.local del repo
             "hooks": {"PreToolUse": [{"matcher": _MATCHER, "hooks": [hook]}]}})]
        if pedido.get("modelo"):  # `modelo_claude` del proyecto (DEV-CLAUDE-MODELO)
            cmd += ["--model", pedido["modelo"]]
        def _leer(l):  # DEV-CLAUDE-SID: `claude --bg` imprime `claude logs <id corto>`, no JSON
            c = l.split("claude logs ")[1].split()[0] if "claude logs " in l else None
            return _session_id(l) or (next((a.get("sessionId") for a in self._agentes() if a.get("id") == c), None) if c else None)
        return puerto.lanzar_proceso(pedido, cmd, _leer)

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
            entradas.append({"matcher": _MATCHER,
                             "hooks": [{"type": "command", "command": comando}]})
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump(datos, f, indent=2, ensure_ascii=False)
            f.write("\n")
        return ruta

    def instalar_guard(self, repo: str, reglas=None):
        """Instala STATUS con su marca, o el guard completo con la de GUARD."""
        if reglas == [_MARCA_HOOK_STATUS]:
            entrada, detalle, marca = "estado", _MARCA_HOOK_STATUS, _MARCA_HOOK_STATUS
        elif reglas in (None, [_MARCA_HOOK_GUARD]):
            puerto.exigir(self._capacidades, puerto.GUARD, "instalar_guard")
            entrada, detalle, marca = "guard", "reglas compartidas", _MARCA_HOOK_GUARD
        else:
            raise ValueError(f"reglas desconocidas para el guard de claude: {reglas!r}")
        return self._instalar_hook(repo, marca, _comando_hook(marca, entrada, detalle))
