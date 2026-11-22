"""Puerto Claude Code: las primitivas de vigilancia contra el CLI (paso 3).

El nucleo (`scripts/vigilar.py`) decide la politica; este adapter solo la
ejecuta leyendo el transcript del CLI y entregando por `claude --resume`.
Solo sesiones CLI: una sesion de app no se despierta ni se informa como
viva (el driver ya se negaba ante ellas).

Capacidades honestas: basica + historial. Sin `interrumpir` (el CLI no lo
expone), sin `preguntas` (sin API de forms), sin `borrar` ni `archivar`
(borrar transcripts rompe el CLI) y sin `lanzar`/`instalar_guard` (pasos
4-5): todo eso falla como no soportado y el nucleo lo dice en el log.

La muerte la informa el adapter: registrada sin transcript es `muerta`
(solo el adapter sabe si queda algo que reanudar).

`crear` acepta dobles (`proyectos`, `correr`, `ocupada_fn`): los unitarios
nunca tocan el CLI real ni `pgrep`.
"""
from __future__ import annotations

import datetime
import glob
import importlib.util as _ilu
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402

CAPACIDADES = puerto.matriz(
    {puerto.INTERRUMPIR: "PARIDAD-CLAUDE", puerto.PREGUNTAS: "PARIDAD-CLAUDE",
     puerto.BORRAR: "PARIDAD-CLAUDE", puerto.LANZAR: "PARIDAD-CLAUDE",
     puerto.GUARD: "GUARD-PUERTO",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "scripts/tests/test_harness_contrato.py::ContratoParametrizadoTest (claude, dobles)")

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


def crear(root: str, capacidades=None, proyectos=None, correr=None, ocupada_fn=None):
    return Claude(root, capacidades, proyectos=proyectos, correr=correr,
                  ocupada_fn=ocupada_fn)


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
                 ocupada_fn=None):
        super().__init__(root, capacidades)
        self._proyectos = proyectos
        self._correr = correr
        self._ocupada_fn = ocupada_fn

    # -- internas -------------------------------------------------------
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
        """Cupo de Claude: lo dice el estado de la sesion CLI (transcript).
        Ante un id que no se puede observar, cuenta el pedido."""
        self._pide("activas", root)
        vivos = []
        for entry in entradas:
            sid = entry.get("session")
            try:
                estado = self.estado(sid)["estado"]
            except Exception:
                vivos.append(entry)
                continue
            if estado != "inactiva":
                vivos.append(entry)
        return vivos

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
