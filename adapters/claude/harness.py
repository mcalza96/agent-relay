"""Puerto Claude Code: las primitivas de vigilancia contra el CLI.

El nucleo (`scripts/vigilar.py`) decide la politica; este adapter solo la
ejecuta leyendo el transcript del CLI y mandando comandos al CLI
(`claude stop`, `claude agents --json`, `claude rm`, `claude --bg`).
Solo sesiones CLI: una sesion de app no se despierta ni se informa como
viva (el driver ya se negaba ante ellas).

Capacidades verificadas contra Claude Code 2.1.330 (PARIDAD-CLAUDE):
basica, historial, interrumpir (`stop`), preguntas (`agents --json`;
cancelar no soportado: `stop` corta la sesion), borrar (`rm` + copia del
transcript) y lanzar (`--bg`).
`instalar_guard` queda `pendiente GUARD-PUERTO`: lo cubre otro ticket.
Las demas brechas son `pendiente HARNESS-MATRIZ-F2`.

La muerte la informa el adapter: registrada sin transcript es `muerta`
(solo el adapter sabe si queda algo que reanudar).

`crear` acepta dobles (`proyectos`, `correr`, `ocupada_fn`, `binario`):
los unitarios nunca tocan el CLI real ni `pgrep`.
"""
from __future__ import annotations

import datetime
import glob
import gzip
import importlib.util as _ilu
import json
import os
import shutil
import subprocess
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402

CAPACIDADES = puerto.matriz(
    {puerto.GUARD: "GUARD-PUERTO",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "claude 2.1.330: stop/agents --json/rm/--bg; "
    "scripts/tests/test_puerto_adapters.py::ClaudePuertoTest (dobles)")
BINARIO_HUMO = "claude"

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


def crear(root: str, capacidades=None, proyectos=None, correr=None, ocupada_fn=None,
          binario=None):
    return Claude(root, capacidades, proyectos=proyectos, correr=correr,
                  ocupada_fn=ocupada_fn, binario=binario)


def conectar_ancla(repo: str, comando: str, escribir=None) -> bool:
    """Engancha `comando` a SessionStart en `.claude/settings.json` del repo.

    SessionStart corre al arrancar y tras compactar. El comando llega dado:
    este adapter no conoce el ancla ni fija ninguna identidad. Otros hooks
    del archivo se conservan; el doble `escribir` evita tocar disco en tests.
    """
    ruta = os.path.join(repo, ".claude", "settings.json")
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
    sesion = hooks.setdefault("SessionStart", [])
    if not isinstance(sesion, list):
        sesion = hooks["SessionStart"] = []
    ya = any(isinstance(e, dict) and any(
        isinstance(h, dict) and h.get("command") == comando
        for h in (e.get("hooks") or [])) for e in sesion)
    if not ya:
        sesion.append({"hooks": [{"type": "command", "command": comando}]})
    texto = json.dumps(datos, ensure_ascii=False, indent=2) + "\n"
    try:
        with open(ruta, encoding="utf-8") as f:
            if f.read() == texto:
                return True
    except OSError:
        pass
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


class Claude(puerto.Harness):
    """Ejecuta el contrato contra transcripts y CLI de Claude Code."""

    CAPACIDADES = frozenset(k for k, v in CAPACIDADES.items() if v["estado"] == "verificado")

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
        os.makedirs(destino, exist_ok=True)
        with open(path, "rb") as origen, gzip.open(
                os.path.join(destino, sid + ".jsonl.gz"), "wb") as copia:
            shutil.copyfileobj(origen, copia)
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
