"""Puerto Codex: las primitivas de vigilancia contra el CLI (paso 3).

El nucleo (`scripts/vigilar.py`) decide la politica; este adapter solo la
ejecuta leyendo la cola y el historial de Codex y entregando por
`codex queue --thread <id> --message <txt> --resume`. Ante la duda cuenta
libre (fallar-abierto): la cola nativa nunca interfiere el turno en curso,
igual que el driver.

Capacidades honestas: basica + historial. Sin `interrumpir` (sin API),
sin `preguntas` (sin API de forms), sin `borrar` ni `archivar` (los hilos
los gestiona Codex) y sin `lanzar`/`instalar_guard` (pasos 4-5): todo eso
falla como no soportado y el nucleo lo dice en el log.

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
import subprocess
import sys
import uuid

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

CAPACIDADES = puerto.matriz(
    {puerto.INTERRUMPIR: "PARIDAD-CODEX", puerto.PREGUNTAS: "PARIDAD-CODEX",
     puerto.BORRAR: "PARIDAD-CODEX", puerto.GUARD: "GUARD-CODEX",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "scripts/tests/test_harness_contrato.py::ContratoParametrizadoTest (codex, dobles)")
# MCP-HUERFANOS: `liberar` no aplica a este harness (los hilos los gestiona
# Codex y nada relanza procesos al terminar; la regla por cwd del núcleo cubre
# el retiro). `matriz` no tiene grafía para `no-soporta`, así que se declara
# aquí con su motivo (D-41: verificado o no-soporta, nunca pendiente).
CAPACIDADES[puerto.LIBERAR] = {"estado": "no-soporta",
                               "motivo": "sin estado que relance procesos: la regla por cwd retira"}
BINARIO_HUMO = "codex"
MODELO_POR_DEFECTO = "gpt-6-luna"
NOMBRE = "codex"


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


def _tabla_procesos(correr=None):
    """{pid: (ppid, comando)} con `ps`; `correr` es doble para los tests."""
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


def _es_propio(comando):
    """El comando nace del ejecutable de este harness (sin ruta ni caja)."""
    trozos = (comando or "").split()
    if not trozos:
        return False
    base = trozos[0].replace("\\", "/").rsplit("/", 1)[-1].lower()
    if base.endswith(".exe"):
        base = base[:-4]
    return base in _EJECUTABLES


def proceso_sesion(tabla=None, yo=None, correr=None):
    """Pid del proceso de este harness que corre al llamador, o None.

    Sube por los ancestros hasta el ejecutable de este harness; sin
    proceso reconocible devuelve None. `tabla` ({pid: (ppid, comando)}
    o líneas de `ps`) e `yo` son dobles para los tests.
    """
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
        if _es_propio(comando):
            return pid
        if isinstance(ppid, bool) or not isinstance(ppid, int) \
                or ppid <= 1 or ppid == pid:
            return None
        pid = ppid
    return None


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


class Codex(puerto.Harness):
    """Ejecuta el contrato contra la cola y el historial de Codex."""

    CAPACIDADES = frozenset(k for k, v in CAPACIDADES.items() if v["estado"] == "verificado")

    def __init__(self, root: str, capacidades=None, home=None, correr=None):
        super().__init__(root, capacidades)
        self._home = home
        self._correr = correr

    # -- internas -------------------------------------------------------
    def _casa(self) -> str:
        return self._home or os.environ.get("CODEX_HOME") or os.path.expanduser("~/.codex")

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
            db = sqlite3.connect(
                f"file:{os.path.join(self._casa(), 'thread_history_1.sqlite')}?mode=ro",
                uri=True)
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
