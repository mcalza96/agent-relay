"""Puerto opencode: las primitivas de vigilancia contra la base real (paso 3).

El nucleo (`scripts/vigilar.py`) decide la politica; este adapter solo la
ejecuta contra la base de opencode y su CLI. `lanzar` esta verificado;
`instalar_guard` queda `pendiente GUARD-PUERTO` (no se implementa aqui) y
falla como no soportado, igual que cualquier capacidad no verificada.

Lecturas abren la base en modo solo-lectura; las escrituras van por el CLI
(`session.prompt`, `session.interrupt`, `session.form.list`,
`session.form.cancel`, `session.delete`). `enviar` nunca interfiere un
turno en curso: ante ocupada levanta `SesionOcupada`. La muerte la informa
el adapter: sin fila (o archivada) es `muerta`.

`ultimo_turno` devuelve `{"prompt", "herramientas", "shell", "cuando"}`:
las herramientas son las que siguen en `running` en el ultimo mensaje
(con su inicio como `desde`), `shell` los comandos que corrio la sesion y
`cuando` la ultima actividad. `preguntas` trae solo forms de
`metadata.kind == question` (los que el barrido cancela); su `desde` es el
inicio del turno en curso, igual que antes (el form no trae reloj propio).

`crear` acepta dobles para los tests (`db_path`, `ejecutar`, `borrar_fn`):
los unitarios nunca tocan el CLI real.
"""
from __future__ import annotations

import datetime
import fcntl
import importlib.util as _ilu
import json
import os
import re
import shutil
import signal
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import gestion  # noqa: E402
import harness as puerto  # noqa: E402
import archivo_sesiones  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

CAPACIDADES = puerto.matriz(
    {puerto.GUARD: "GUARD-PUERTO",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "scripts/tests/test_harness_contrato.py::ContratoParametrizadoTest (opencode, dobles)")
# MCP-HUERFANOS: `liberar` verificado aparte (D-41: fuera del string
# compartido de matriz para no marcar como modificadas las demás capacidades).
CAPACIDADES[puerto.LIBERAR] = puerto.estado_verificado(
    puerto.FECHA_EVIDENCIA,
    "scripts/tests/test_mcp_huerfanos.py (opencode, dobles) + "
    "reporte MCP-HUERFANOS (runtime 2026-11-24)")
BINARIO_HUMO = "opencode"
NOMBRE = "opencode"

DB = os.environ.get("OPENCODE_DB", os.path.expanduser("~/.local/share/opencode/opencode.db"))

_WAKE = None


def _wake():
    """El driver opencode (reuso, sin duplicar su lectura de la base)."""
    global _WAKE
    if _WAKE is None:
        ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wake.py")
        spec = _ilu.spec_from_file_location("puerto_opencode_wake", ruta)
        mod = _ilu.module_from_spec(spec)
        sys.modules["puerto_opencode_wake"] = mod
        spec.loader.exec_module(mod)
        _WAKE = mod
    return _WAKE


def crear(root: str, capacidades=None, db_path=None, ejecutar=None, borrar_fn=None):
    return Opencode(root, capacidades, db_path=db_path, ejecutar=ejecutar,
                    borrar_fn=borrar_fn)


def sesion_actual():
    """(harness, id) de la sesión que corre este proceso, o None.

    Lee lo que este harness expone; sin sesión reconocible, None.
    """
    sid = (os.environ.get("OPENCODE_SESSION_ID") or "").strip()
    return (NOMBRE, sid) if sid else None


# En esta máquina el binario real es `opencode-real`: lo instala el
# wrapper del candado de modelo; `~/.opencode/bin/opencode` es un script
# que hace exec al real; el PO corre bajo `opencode-real serve`.
_EJECUTABLES = frozenset({"opencode", "opencode-real"})


def proceso_sesion(**kw):
    return puerto.proceso_por_ejecutable(_EJECUTABLES, **kw)


def conectar_ancla(repo: str, comando: str, **_) -> bool:
    """No se finge una conexión que el plugin no puede acreditar.

    El plugin de este harness solo tiene el hook `context` por turno: no expone
    un SessionStart ni un evento de compactación observable sin una sesión
    real. Sin esa prueba, devolver True sería una afirmación sin evidencia; se
    reporta False y el despertar común sigue anteponiendo el ancla al turno.
    El comando se recibe (no se descarta) y ningún adapter fija identidad.
    """
    return False


def propios_barrido(repo: str) -> tuple:
    """Pasos periódicos exclusivos de este harness, llamados por el núcleo.

    El despertar lo hace el núcleo una sola vez por buzón (`barrido.barrer`):
    aquí no entra `nudge-idle`/`wake.sweep`, que volvería a enviarlo. Solo reap
    y pty, lo propiamente opencode.
    """
    return (("reap", lambda: _wake().reap(repo)),
            ("pty", lambda: vigilar_pty(repo)))


def _session_id(linea: str) -> str | None:
    try:
        evento = json.loads(linea)
        sid = evento.get("sessionID") if isinstance(evento, dict) else None
        return sid if isinstance(sid, str) and sid.startswith("ses_") else None
    except ValueError:
        return None


def _bin() -> str:
    return shutil.which("opencode") or os.path.expanduser("~/.opencode/bin/opencode")


def _iso(ms) -> str:
    if ms is None:
        return ""
    try:
        return datetime.datetime.fromtimestamp(ms / 1000,
                                               tz=datetime.timezone.utc).isoformat(timespec="seconds")
    except (OverflowError, OSError, ValueError):
        return ""


def _entero(valor):
    """int sin bool, o None (los tokens ausentes no son cero)."""
    return valor if isinstance(valor, int) and not isinstance(valor, bool) else None


def _bytes_estado(state: dict) -> int:
    """Bytes de la salida de una tool (lo que el modelo vuelve a leer).

    Tablas nuevas: `output` (str). Espejo viejo: `content` ([{text}]).
    Nunca trae ambas con el mismo texto, así que se suman.
    """
    total = 0
    salida = state.get("output")
    if isinstance(salida, str):
        total += len(salida.encode("utf-8"))
    contenido = state.get("content")
    if isinstance(contenido, list):
        for c in contenido:
            if isinstance(c, dict) and isinstance(c.get("text"), str):
                total += len(c["text"].encode("utf-8"))
    return total


def _detalle_tool(tool: str, entrada) -> dict:
    """Lo mínimo para clasificar sin releer.

    `read` trae archivo y si va sin rango (una sola clave: `filePath`
    en las nuevas, `path` en el espejo viejo); `bash` trae el comando
    recortado (igual en ambas).
    """
    if tool == "read" and isinstance(entrada, dict):
        archivo = entrada.get("filePath", entrada.get("path"))
        return {"archivo": archivo,
                "sin_rango": set(entrada) in ({"filePath"}, {"path"})}
    if tool in ("bash", "shell") and isinstance(entrada, dict):
        cmd = entrada.get("command")
        return {"comando": str(cmd)[:200] if cmd else ""}
    return {}


def _fila_sesion(db, tabla: str, sid: str):
    """Fila dict de `session`/`session_v2`, o None (tabla ausente = None)."""
    try:
        row = db.execute(f"select * from {tabla} where id = ?", (sid,)).fetchone()
    except sqlite3.OperationalError:
        return None
    if row is None:
        return None
    return {d[0]: v for d, v in zip(db.execute(
        f"select * from {tabla} limit 0").description, row)}


def _mensajes(db, tabla: str, sid: str) -> list:
    """(id, creado, actualizado, data) ordenados, o [] sin tabla."""
    try:
        return db.execute(
            f"select id, time_created, time_updated, data from {tabla}"
            " where session_id = ? order by time_created, id",
            (sid,)).fetchall()
    except sqlite3.OperationalError:
        return []


def _herramienta_parte(parte: dict) -> dict:
    """Evento tool canónico desde una parte nueva o vieja."""
    state = parte.get("state") if isinstance(parte.get("state"), dict) else {}
    nombre = parte.get("tool") or parte.get("name") or ""
    return {"herramienta": nombre, "bytes": _bytes_estado(state),
            "detalle": _detalle_tool(nombre, state.get("input"))}


def _turno_base(k: int, creado, actualizado) -> dict:
    return {"k": k, "inicio_ms": creado, "fin_ms": actualizado,
            "contexto": None, "entrada": None, "cache": None,
            "salida": None, "razonamiento": None, "herramientas": []}


def _detalle_nuevo(db, sid: str, fila, mensajes: list) -> dict:
    """Turnos con tokens por mensaje (tablas nuevas) + totales de la fila."""
    try:
        partes = db.execute("select message_id, data from part"
                            " where session_id = ?", (sid,)).fetchall()
    except sqlite3.OperationalError:
        partes = []
    por_mensaje: dict[str, list] = {}
    for mid, data in partes:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if isinstance(d, dict) and d.get("type") == "tool":
            por_mensaje.setdefault(mid, []).append(d)
    turnos = []
    for mid, creado, actualizado, data in mensajes:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(d, dict) or d.get("role") != "assistant":
            continue
        t = _turno_base(len(turnos) + 1, creado, actualizado)
        tok = d.get("tokens") or {}
        cache = tok.get("cache") or {}
        t.update(contexto=_entero(tok.get("total")),
                 entrada=_entero(tok.get("input")),
                 cache=_entero(cache.get("read")),
                 salida=_entero(tok.get("output")),
                 razonamiento=_entero(tok.get("reasoning")),
                 herramientas=[_herramienta_parte(p)
                               for p in por_mensaje.get(mid, [])])
        turnos.append(t)
    compactaciones = 0
    for _, _, _, data in mensajes:
        try:
            d = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(d, dict) or d.get("role") != "user":
            continue
        s = d.get("summary") or {}
        if isinstance(s, dict) and s.get("title"):
            compactaciones += 1
    return {"turnos": turnos, "compactaciones": compactaciones,
            "totales": _totales_fila(fila)}


def _detalle_viejo(db, sid: str, fila) -> dict:
    """Espejo viejo: turnos y herramientas sin tokens por turno (None).

    Los bytes sí están (salida de cada parte) y los totales en la fila de
    `session_v2`; las compactaciones son filas `compaction`.
    """
    turnos = []
    try:
        filas = db.execute(
            "select time_created, time_updated, data from session_message"
            " where session_id = ? and type = 'assistant'"
            " order by time_created, id", (sid,)).fetchall()
    except sqlite3.OperationalError:
        filas = []
    for creado, actualizado, data in filas:
        try:
            datos = json.loads(data)
        except (ValueError, TypeError):
            continue
        if not isinstance(datos, dict):
            continue
        contenido = datos.get("content")
        if not isinstance(contenido, list):
            continue
        t = _turno_base(len(turnos) + 1, creado, actualizado)
        t["herramientas"] = [
            _herramienta_parte(p) for p in contenido
            if isinstance(p, dict) and p.get("type") == "tool"]
        turnos.append(t)
    try:
        compactaciones = db.execute(
            "select count(*) from session_message where session_id = ?"
            " and type = 'compaction'", (sid,)).fetchone()[0]
    except sqlite3.OperationalError:
        compactaciones = 0
    return {"turnos": turnos, "compactaciones": compactaciones,
            "totales": _totales_fila(fila)}


def _totales_fila(fila) -> dict | None:
    """Tokens del pedido desde la fila de la sesión, o None sin fila."""
    if not isinstance(fila, dict):
        return None
    return {"entrada": _entero(fila.get("tokens_input")),
            "cache": _entero(fila.get("tokens_cache_read")),
            "salida": _entero(fila.get("tokens_output")),
            "razonamiento": _entero(fila.get("tokens_reasoning"))}


def _relevos_acreditados(root: str) -> dict:
    """{id_viejo: buzon} de relevos anotados en `.wakes.log`.

    `pm_sessions.configure(..., replace=...)` deja `relevo <vieja> -> <nueva>`
    firmado por el buzon; el registro ya solo trae el id nuevo. Son IDs
    confiables (M-847): la pasada normal los incorpora sin leer historial.
    """
    out: dict = {}
    try:
        with open(wake_nucleo.log_path(root), encoding="utf-8") as f:
            for line in f:
                partes = line.split()
                # `<fecha> <hora> <tz> <pm> relevo <vieja> -> <nueva>`
                if (len(partes) >= 8 and pm_sessions.managed(partes[3])
                        and partes[4] == "relevo" and partes[6] == "->"):
                    out[partes[5]] = partes[3]
    except OSError:
        pass
    return out


class Opencode(puerto.Harness):
    """Ejecuta el contrato contra la base y el CLI de opencode."""

    CAPACIDADES = frozenset(k for k, v in CAPACIDADES.items() if v["estado"] == "verificado")

    # -- cuota ----------------------------------------------------------
    def cuota_agotada(self, salida: str, ahora=None):
        """Hora de reanudación si ESTE proveedor dice que se le acabó la cuota.

        Su mensaje no trae hora: se aplica el umbral único del proyecto.
        """
        if "usage limit reached" not in (salida or "").lower():
            return None
        ahora = ahora or datetime.datetime.now().astimezone()
        return ahora + datetime.timedelta(minutes=umbrales.cuota_reanudar)

    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = (pedido.get("binario") or shutil.which("opencode")
                   or os.path.expanduser("~/.opencode/bin/opencode"))
        cmd = [binario, "run", "--title", pedido["titulo"], "--format", "json"]
        pedido.setdefault("harness", NOMBRE)
        pedido["cuota_agotada"] = self.cuota_agotada
        return puerto.lanzar_proceso(pedido, cmd, _session_id)

    def __init__(self, root: str, capacidades=None, db_path=None, ejecutar=None,
                 borrar_fn=None):
        super().__init__(root, capacidades)
        self._db_path = db_path or DB
        self._ejecutar = ejecutar
        self._borrar_fn = borrar_fn

    # -- internas -------------------------------------------------------
    def _db(self):
        return sqlite3.connect(f"file:{self._db_path}?mode=ro", uri=True)

    def _api(self, operacion, sid=None, datos=None, params=None):
        if self._ejecutar is not None:
            return self._ejecutar(operacion, sid, datos, params)
        return pm_sessions.api(_bin(), operacion, sid, datos, params)

    def _fila(self, sid: str):
        db = self._db()
        try:
            try:
                return db.execute("select id, parent_id, title, directory, time_archived,"
                                  " time_busy, time_idle from session_v2 where id = ?",
                                  (sid,)).fetchone()
            except sqlite3.OperationalError as exc:
                raise KeyError(f"sesion no observada por el puerto: {exc}") from exc
        finally:
            try:
                db.close()
            except Exception:
                pass

    def _viva(self, sid: str):
        fila = self._fila(sid)
        if fila is None or fila[4] is not None:
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        return fila

    @staticmethod
    def _ocupada(fila) -> bool:
        return (fila[5] or 0) > (fila[6] or 0)

    def _tool_en_curso(self, sid: str):
        """(tool, inicio_ms) si el ultimo mensaje trae una tool en running."""
        db = self._db()
        try:
            row = db.execute("select time_created, data from session_message where session_id = ?"
                             " and type = 'assistant' order by time_created desc limit 1",
                             (sid,)).fetchone()
        except sqlite3.OperationalError:
            return None, None
        finally:
            try:
                db.close()
            except Exception:
                pass
        if not row:
            return None, None
        creado, data = row
        try:
            import json as _json
            contenido = _json.loads(data).get("content")
        except (ValueError, AttributeError):
            return None, None
        if not isinstance(contenido, list) or not contenido:
            return None, None
        ultimo = contenido[-1]
        if not (isinstance(ultimo, dict) and ultimo.get("type") == "tool"
                and isinstance(ultimo.get("state"), dict)
                and ultimo["state"].get("status") == "running"):
            return None, None
        tool = ultimo.get("tool") or ultimo.get("name")
        if not isinstance(tool, str) or not tool:
            entrada = ultimo["state"].get("input")
            cmd = entrada.get("command") if isinstance(entrada, dict) else None
            tool = str(cmd)[:60] if cmd else "desconocida"
        return tool, creado

    # -- basica ---------------------------------------------------------
    def sesiones(self, root: str) -> list:
        self._pide("sesiones", root)
        try:
            db = self._db()
        except sqlite3.OperationalError:
            return []
        try:
            registros_pm = pm_sessions.registry(root)
            pm_ids = {}
            for pm, e in registros_pm.items():
                if (not pm_sessions.managed(pm) or not isinstance(e, dict)
                        or e.get("harness", "opencode") != NOMBRE or e.get("creating")):
                    continue
                if e.get("id"):
                    pm_ids[str(e["id"])] = pm
                if e.get("replaces"):
                    pm_ids[str(e["replaces"])] = pm
            lanzamientos = {e.get("session"): e for e in inbox.launch_records(root)
                            if e.get("session") and e.get("harness", NOMBRE) == NOMBRE}
            vigentes_reg = {pm: e.get("id") for pm, e in registros_pm.items()
                            if isinstance(e, dict) and e.get("id")}
            for vieja, buzon in _relevos_acreditados(root).items():
                entrada = registros_pm.get(buzon)
                if (vigentes_reg.get(buzon) and vigentes_reg.get(buzon) != vieja
                        and isinstance(entrada, dict)
                        and entrada.get("harness", "opencode") == NOMBRE
                        and not entrada.get("creating")):
                    pm_ids.setdefault(vieja, buzon)
            ids = sorted(set(pm_ids) | set(lanzamientos))
            if not ids:
                return []
            marks = ",".join("?" for _ in ids)
            filas = db.execute("select id, parent_id, title, directory from session_v2"
                               " where time_archived is null and id in (" + marks + ")",
                               ids).fetchall()
            buzones: dict = {}
            buzones.update(pm_ids)
            lanzar = set(lanzamientos)
            out = []
            for sid, padre, titulo, directorio in sorted(filas):
                if padre is None:
                    if sid not in buzones:
                        continue  # no leyo ningun buzon: no es relay
                    rol, buzon = "pm", buzones[sid]
                    ticket = None
                else:
                    if sid not in lanzar:
                        continue  # sin registro de lanzamiento en este buzon: no es de aqui
                    rol = "dev"
                    buzon = buzones.get(sid) or lanzamientos.get(sid, {}).get("pm") or "PO"
                    ticket = (wake_nucleo._ticket_from_title(titulo)
                              or lanzamientos.get(sid, {}).get("ticket"))
                out.append({"id": sid, "rol": rol, "buzon": buzon, "ticket": ticket,
                            "padre": padre, "directorio": directorio})
            return out
        finally:
            try:
                db.close()
            except Exception:
                pass

    def encontrar(self, root: str, buzon: str):
        self._pide("encontrar", root)
        try:
            db = self._db()
        except sqlite3.OperationalError:
            return None
        try:
            return _wake().find_session(db, root, buzon)
        finally:
            try:
                db.close()
            except Exception:
                pass

    def estado(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.BASICA, "estado")
        fila = self._fila(sid)
        if fila is None:
            return {"estado": "muerta", "desde": ""}
        if fila[4] is not None:
            return {"estado": "muerta", "desde": _iso((fila[5] if fila else None)
                                                     or (fila[6] if fila else None))}
        marca = max(fila[5] or 0, fila[6] or 0)
        return {"estado": "ocupada" if self._ocupada(fila) else "inactiva",
                "desde": _iso(marca)}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        if wake_nucleo.saltar_cuota(self._root, "", NOMBRE) is not None:
            return False  # pausado: no se invoca el binario de este harness
        try:
            fila = self._viva(sid)
            if self._ocupada(fila):
                raise puerto.SesionOcupada(f"sesion ocupada {sid!r}: el turno no se interfiere")
            self._api("session.prompt", sid, {"text": texto, "delivery": "queue"})
            return True
        except Exception as e:
            reanudar = self.cuota_agotada(str(e))
            if reanudar is not None:
                wake_nucleo.atender_cuota(self._root, NOMBRE, reanudar)
                return False
            raise

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """Cupo de este harness: devuelve los pedidos con sesion ocupada (o
        todavia sin fila y no procesada). Sin base observable cuenta todos."""
        self._pide("activas", root)
        if not os.path.exists(self._db_path):
            return list(entradas)
        procesados = inbox.devs_procesados(root)
        db = self._db()
        vivos = []
        try:
            for entry in entradas:
                sid = entry.get("session")
                fila = db.execute("select time_busy, time_idle from session_v2 where id = ?",
                                  (sid,)).fetchone()
                if (fila and (fila[0] or 0) > (fila[1] or 0)) or (
                        fila is None and entry.get("title") and sid not in procesados):
                    vivos.append(entry)
        finally:
            try:
                db.close()
            except Exception:
                pass
        return vivos

    # -- historial ------------------------------------------------------
    def ultimo_turno(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "ultimo_turno")
        w = _wake()
        db = self._db()
        try:
            if db.execute("select 1 from session_v2 where id = ?",
                          (sid,)).fetchone() is None:
                raise KeyError(f"sesion desconocida {sid!r}")
            row = db.execute("select data from session_message where session_id = ?"
                             " and type = 'user' order by time_created desc limit 1",
                             (sid,)).fetchone()
            try:
                prompt = inbox.texto_usuario(row) if row else ""
            except Exception:
                prompt = wake_nucleo.prompt_text(row) if row else ""
            tool, inicio = self._tool_en_curso(sid)
            herramientas = [{"tool": tool, "inicio": _iso(inicio)}] if tool else []
            try:
                shell = [cmd for cmd, _ in w._shell_calls(db, sid)]
            except Exception:
                shell = []
            try:
                cuando = db.execute("select max(time_updated) from session_message"
                                    " where session_id = ?", (sid,)).fetchone()[0]
            except sqlite3.OperationalError:
                cuando = None
            if cuando is None:
                try:
                    cuando = db.execute("select max(time_created) from session_message"
                                        " where session_id = ?", (sid,)).fetchone()[0]
                except sqlite3.OperationalError:
                    cuando = None
            return {"prompt": prompt, "herramientas": herramientas, "shell": shell,
                    "cuando": _iso(cuando)}
        finally:
            try:
                db.close()
            except Exception:
                pass

    # -- historial ------------------------------------------------------
    def detalle_sesion(self, sid: str) -> dict:
        """Turnos, contexto, tokens y herramientas (DEV-TOKENS, solo lectura).

        Los devs lanzados por `run` escriben el espejo viejo (`session_v2` /
        `session_message`); las sesiones interactivas, las tablas nuevas
        (`session` / `message` / `part`). Se lee la que tenga mensajes del
        turno para este sid: cada mensaje `assistant` es un turno y cada
        parte `tool` trae herramienta, entrada y salida (los bytes salen de
        la salida, nunca del modelo). Los tokens del pedido salen de la fila
        de la sesión; el contexto por turno solo existe en las tablas nuevas
        (el espejo viejo no lo anota: esos turnos traen None, sin inventar).
        `compactaciones` = resúmenes titulados (nuevas) o filas `compaction`
        (viejas). Sesión ausente en ambas: KeyError (el que llama informa
        «sin datos»).
        """
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "detalle_sesion")
        db = self._db()
        try:
            nueva = _fila_sesion(db, "session", sid)
            vieja = _fila_sesion(db, "session_v2", sid)
            if nueva is None and vieja is None:
                raise KeyError(f"sesion no observada por el puerto: {sid!r}")
            mensajes = _mensajes(db, "message", sid)
            if mensajes:
                return _detalle_nuevo(db, sid, nueva, mensajes)
            return _detalle_viejo(db, sid, vieja)
        finally:
            try:
                db.close()
            except Exception:
                pass

    # -- historial ------------------------------------------------------
    def commits(self, sid: str) -> list:
        """SHAs de `git commit` en la salida del historial de la sesion.

        Reusa la lectura del driver opencode (una sola implementacion, sin
        duplicar su parseo de la base). Sin fila o sin commits: [].
        """
        w = _wake()
        db = self._db()
        try:
            if db.execute("select 1 from session_v2 where id = ?",
                          (sid,)).fetchone() is None:
                return []
            return w._commits_of(db, sid)
        except Exception:
            return []
        finally:
            try:
                db.close()
            except Exception:
                pass

    def trabajo_pendiente(self, sid: str):
        """(jobID, ultima actividad en ms) si la sesion lanzo un job en segundo
        plano sin su synthetic de cierre; None si no hay nada pendiente.

        Puntas (misma base, tabla session_message, campo data en JSON):
        lanzamiento: type='assistant', content[] con type='tool' y
        state.metadata.shellID; cierre: type='synthetic' con metadata.jobID.
        Sin cierre, un idle con outcome succeeded es una pausa esperando la
        suite, no un final (2026-11-18: 13 falsos «terminó sin commit» con
        suites en fondo; el guard empuja todo lo largo a segundo plano).
        """
        lanzados: dict[str, int] = {}
        cerrados: set[str] = set()
        ultima: dict[str, int] = {}
        db = self._db()
        try:
            try:
                rows = db.execute(
                    "select type, time_created, data from session_message where session_id = ?"
                    " and (data like '%shellID%' or data like '%jobID%')", (sid,)).fetchall()
            except sqlite3.OperationalError:
                return None
            for tipo, creado, data in rows:
                try:
                    d = json.loads(data)
                except (ValueError, TypeError):
                    continue
                if not isinstance(d, dict):
                    continue
                if tipo == "assistant":
                    content = d.get("content")
                    if not isinstance(content, list):
                        continue
                    for part in content:
                        if not isinstance(part, dict) or part.get("type") != "tool":
                            continue
                        state = part.get("state")
                        md = state.get("metadata") if isinstance(state, dict) else None
                        job = md.get("shellID") if isinstance(md, dict) else None
                        if isinstance(job, str) and job:
                            if job not in lanzados:
                                lanzados[job] = creado
                            ultima[job] = max(ultima.get(job, creado), creado)
                elif tipo == "synthetic":
                    md = d.get("metadata")
                    job = md.get("jobID") if isinstance(md, dict) else None
                    if isinstance(job, str) and job:
                        cerrados.add(job)
                        ultima[job] = max(ultima.get(job, creado), creado)
            for job, primero in lanzados.items():
                if job not in cerrados:
                    return job, ultima.get(job, primero)
            return None
        finally:
            try:
                db.close()
            except Exception:
                pass

    # -- control de turno -----------------------------------------------
    def interrumpir(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.INTERRUMPIR, "interrumpir")
        fila = self._viva(sid)
        if not self._ocupada(fila):
            return False
        self._api("session.interrupt", sid)
        return True

    # -- preguntas ------------------------------------------------------
    def preguntas(self, sid: str) -> list:
        puerto.exigir(self._capacidades, puerto.PREGUNTAS, "preguntas")
        self._viva(sid)
        try:
            forms = self._api("session.form.list", sid) or []
        except Exception as e:
            raise RuntimeError(f"listar forms falló {sid}: {e}") from e
        _, inicio = self._tool_en_curso(sid)
        out = []
        for form in forms:
            if not isinstance(form, dict):
                continue
            meta = form.get("metadata")
            if not (isinstance(meta, dict) and meta.get("kind") == "question"):
                continue
            fid = form.get("id")
            if not fid:
                continue
            out.append({"id": fid, "texto": form.get("title") or "",
                        "desde": _iso(inicio)})
        return out

    def cancelar_pregunta(self, sid: str, qid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.PREGUNTAS, "cancelar_pregunta")
        self._viva(sid)
        self._api("session.form.cancel", sid, params={"formID": qid})
        return True

    # -- archivo y borrado ----------------------------------------------
    def archivar(self, sid: str, destino: str) -> str:
        puerto.exigir(self._capacidades, puerto.BORRAR, "archivar")
        if self._fila(sid) is None:
            raise KeyError(f"sesion desconocida {sid!r}")
        gr = os.path.dirname(os.path.abspath(destino))
        db = self._db()
        try:
            archivo_sesiones.archivar(db, gr, sid)
        finally:
            try:
                db.close()
            except Exception:
                pass
        os.makedirs(destino, exist_ok=True)
        return destino

    def borrar(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BORRAR, "borrar")
        if self._fila(sid) is None:
            return False
        if self._borrar_fn is not None:
            self._borrar_fn(sid)
            return True
        r = subprocess.run([_bin(), "session", "delete", sid],
                           capture_output=True, text=True)
        if r.returncode != 0:
            raise RuntimeError(((r.stderr or r.stdout) or f"exit {r.returncode}").strip())
        return True

    def liberar(self, sid: str, directorio: str):
        """Libera el estado de la sesion para que no vuelva a levantar procesos.

        Via verificada en runtime (reporte MCP-HUERFANOS, 2026-11-24): la sesion
        se archiva (igual que el reap, el transcript queda en `.sesiones`) y se
        borra (`session delete`, rc=0). El par por cwd ya muerto no reaparece ni
        con la sesion viva ni borrada, y sin fila no hay actividad futura que lo
        relance. Best-effort por dentro y por fuera: el nucleo la llama dentro
        de su propio try.
        """
        puerto.exigir(self._capacidades, puerto.LIBERAR, "liberar")
        gr = os.path.dirname(os.path.abspath(self._root)) if os.path.basename(
            os.path.abspath(self._root)) == "inbox" else os.path.abspath(self._root)
        destino = os.path.join(gr, ".sesiones")
        try:
            self.archivar(sid, destino)
            archivado = f"archivado en {destino}"
        except KeyError:
            archivado = "sin fila que archivar"
        borrado = self.borrar(sid)
        return (f"liberado {sid} ({directorio or '?'}): {archivado}, "
                f"{'borrado (session delete)' if borrado else 'sin fila que borrar'}")


# -- maquina del harness (pty y plist launchd) -------------------------------
# Viven en el adapter opencode (decision estructura-scripts-2026-11-21,
# punto 2): el daemon opencode-pty y el PATH .opencode/bin son de este
# harness, no del nucleo. Movidos sin cambio de conducta desde
# scripts/wake_nucleo.py.

BARRIDO_INTERVALO_S = umbrales.barrido_intervalo_s

PTY_PATRON = "opencode-pty daemon"
PTY_TOPE_ZOMBIS = 800
PTY_TOPE_BLOQUEO = 1800
PTY_LOG = ".zombis-pty.log"
PTY_AVISO = ".zombis-pty-avisado"


def _pty_daemons(patron: str = PTY_PATRON, lineas=None,
                 yo: int | None = None) -> list[int]:
    """Pids cuyo comando contiene el patron. claude M-2 usa `pgrep -f`, pero
    verificado en runtime 2026-11-20: pgrep no ve al daemon desde un hijo
    suyo (excluye ancestros; el --reap tambien se corre a mano desde un
    shell pty), mientras `ps` lo ve desde cualquier contexto. Se excluye la
    propia cadena de ancestros (la proteccion que pgrep trae de fabrica):
    un shell que menciona al patron no es el daemon."""
    if lineas is None:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                           capture_output=True, text=True)
        lineas = r.stdout.splitlines()
    if yo is None:
        yo = os.getpid()
    ppid_de: dict[int, int] = {}
    candidatos: list[int] = []
    for ln in lineas:
        partes = ln.split(None, 2)
        if len(partes) != 3:
            continue
        try:
            pid, ppid = int(partes[0]), int(partes[1])
        except ValueError:
            continue
        ppid_de[pid] = ppid
        if patron in partes[2]:
            candidatos.append(pid)
    ancestros = set()
    p = yo
    while p in ppid_de and p not in ancestros:
        ancestros.add(p)
        p = ppid_de[p]
    return [pid for pid in candidatos if pid not in ancestros]

def _pty_hijos(pid: int, lineas=None) -> tuple[int, int]:
    """(zombis, vivos) hijos directos del daemon: STAT con Z vs sin Z, con
    `ps -A -o ppid=,stat=` (metodo exacto de claude M-2). Los nietos no
    cuentan. «Trabajo vivo» = vivos > 0: cualquier comando pty en curso."""
    if lineas is None:
        r = subprocess.run(["ps", "-A", "-o", "ppid=,stat="],
                           capture_output=True, text=True)
        lineas = r.stdout.splitlines()
    zombis = vivos = 0
    for ln in lineas:
        partes = ln.split()
        if len(partes) != 2:
            continue
        try:
            ppid = int(partes[0])
        except ValueError:
            continue
        if ppid != pid:
            continue
        if "Z" in partes[1]:
            zombis += 1
        else:
            vivos += 1
    return zombis, vivos

def _pty_muerto(pid: int) -> bool:
    """El daemon ya no corre: desaparecio o quedo zombi (un zombi no ejecuta
    nada y sus hijos ya fueron readoptados). Solo lectura."""
    r = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                       capture_output=True, text=True)
    estado = (r.stdout or "").strip()
    return not estado or "Z" in estado

def _pty_anotar(root: str, estado: str, pid: int, zombis: int, vivos: int) -> None:
    """Una linea en UTC por cambio de estado (claude M-1: sin el ruido de
    anotar cada chequeo)."""
    ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    with open(os.path.join(root, PTY_LOG), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(f"{ts} {estado} pid={pid} zombis={zombis} vivos={vivos}\n")

def _pty_ultimo_estado(root: str, pid: int) -> str | None:
    """Ultimo estado anotado para este pid, o None si nunca supero el umbral."""
    try:
        with open(os.path.join(root, PTY_LOG), encoding="utf-8") as f:
            lineas = f.readlines()
    except FileNotFoundError:
        return None
    marca = f"pid={pid}"
    for ln in reversed(lineas):
        partes = ln.split()
        if len(partes) >= 2 and marca in partes[2:]:
            return partes[1]
    return None

def _pty_terminar(pid: int) -> bool:
    """SIGTERM y espera; SIGKILL si sigue vivo (claude usa solo TERM; el KILL
    es respaldo para garantizar que los zombis se recogen). True si el
    daemon ya no corre por accion nuestra. Solo toca el pid dado."""
    if _pty_muerto(pid):
        return False  # murio solo: no lo reiniciamos nosotros
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return True
    except (PermissionError, OSError):
        return False
    fin = time.monotonic() + 5.0
    while time.monotonic() < fin:
        if _pty_muerto(pid):
            return True
        time.sleep(0.2)
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        return True
    except (PermissionError, OSError):
        return False
    fin = time.monotonic() + 5.0
    while time.monotonic() < fin:
        if _pty_muerto(pid):
            return True
        time.sleep(0.2)
    return False

def _pty_avisar_po(root: str, pid: int, texto: str, en_seco: bool) -> str:
    """Un solo [bloqueo] al PO por pid (marca con el pid: un daemon nuevo
    rearma el aviso). En seco solo lo anuncia."""
    marca = os.path.join(root, PTY_AVISO)
    try:
        with open(marca, encoding="utf-8") as f:
            avisado = f.read().strip()
    except FileNotFoundError:
        avisado = ""
    if avisado == str(pid):
        return ""
    if en_seco:
        return f"pty {pid}: bloquearia al PO ({texto})"
    inbox.send(root, "PO", "vigilante", f"[bloqueo] pty {pid}: {texto}. "
               "El daemon no se puede reiniciar solo: revisa la maquina.")
    with open(marca, "w", encoding="utf-8") as f:
        f.write(str(pid) + "\n")
    return f"pty {pid}: [bloqueo] al PO ({texto})"

def vigilar_pty(repo: str, en_seco: bool = False, descubrir=None, contar=None,
                dormir=None, espera_s: float = 5.0,
                tope_espera_s: float = 45.0,
                tope_zombis: int = PTY_TOPE_ZOMBIS,
                tope_bloqueo: int = PTY_TOPE_BLOQUEO) -> list[str]:
    """Reinicia el daemon opencode-pty solo sin trabajo vivo (regla claude
    M-1/M-2). Por cada daemon con >=800 zombis: sin hijos vivos lo termina
    (los zombis se recogen al morir el padre); con vivos espera la ventana
    (cada 5 s, acotado a tope_espera_s para no trabar el --reap) y si no
    llega no lo toca; a >=1800 con vivos, un [bloqueo] al PO. Solo anota
    cambios de estado en .zombis-pty.log (UTC). En seco no mata, no anota
    ni avisa."""
    root = gestion.inbox_root(repo)
    if descubrir is None:
        descubrir = _pty_daemons
    if contar is None:
        contar = _pty_hijos
    if dormir is None:
        dormir = time.sleep
    lines: list[str] = []
    for pid in descubrir():
        zombis, vivos = contar(pid)
        if zombis < tope_zombis:
            continue
        if vivos > 0:
            if not en_seco and tope_espera_s > 0:
                fin = time.monotonic() + tope_espera_s
                while vivos > 0 and time.monotonic() < fin:
                    dormir(espera_s)
                    zombis, vivos = contar(pid)
            if vivos > 0:
                if _pty_ultimo_estado(root, pid) != "espera":
                    if not en_seco:
                        _pty_anotar(root, "espera", pid, zombis, vivos)
                    lines.append(f"pty {pid}: {zombis} zombis pero {vivos} vivos,"
                                 " sin reinicio (espera)")
                if zombis >= tope_bloqueo:
                    aviso = _pty_avisar_po(
                        root, pid, f"{zombis} zombis con {vivos} vivos", en_seco)
                    if aviso:
                        lines.append(aviso)
                continue
        if en_seco:
            lines.append(f"pty {pid}: reiniciaria ({zombis} zombis, sin trabajo vivo)")
            continue
        if _pty_terminar(pid):
            _pty_anotar(root, "reinicio", pid, zombis, vivos)
            lines.append(f"pty {pid}: reiniciado ({zombis} zombis, sin trabajo vivo)")
        elif _pty_muerto(pid):
            _pty_anotar(root, "externo", pid, zombis, vivos)
            lines.append(f"pty {pid}: murio solo, nada que reiniciar")
        else:
            _pty_anotar(root, "fallo", pid, zombis, vivos)
            lines.append(f"pty {pid}: no murio con TERM/KILL")
            aviso = _pty_avisar_po(root, pid, "no muere con TERM/KILL", en_seco)
            if aviso:
                lines.append(aviso)
    return lines

def etiqueta_barrido(repo: str) -> str:
    """Etiqueta launchd del job de barrido de un proyecto (alcance 3).

    Igual forma que el job operativo (`cl.jitdata.<repo>.sweep`): el nombre
    del repo saneado, sin espacios que rompan `launchctl`.
    """
    nombre = re.sub(r"[^A-Za-z0-9_.-]", "-", os.path.basename(os.path.abspath(repo)))
    return f"cl.jitdata.{nombre}.sweep"

def texto_plist_barrido(repo: str, wake_py: str | None = None,
                        python: str | None = None, casa: str | None = None) -> str:
    """Texto del plist launchd que corre el barrido del núcleo cada 120 s.

    Puro (sin escribir ni cargar nada): `instala_barrido` lo deja en
    ~/Library/LaunchAgents para que `relay init` lo deje instalado.
    `casa` es doble para los candados (por defecto, la casa actual).
    """
    repo = os.path.abspath(repo)
    nombre = os.path.basename(repo)
    wake_py = wake_py or os.path.abspath(
        os.path.join(os.path.dirname(__file__), "../../scripts/barrido.py"))
    python = python or sys.executable
    casa = casa or os.path.expanduser(str(Path.home()))
    etiqueta = etiqueta_barrido(repo)
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
\t<key>EnvironmentVariables</key>
\t<dict>
\t\t<key>PATH</key>
\t\t<string>{casa}/.opencode/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
\t</dict>
\t<key>Label</key>
\t<string>{etiqueta}</string>
\t<key>ProgramArguments</key>
\t<array>
\t\t<string>{python}</string>
\t\t<string>{wake_py}</string>
\t\t<string>{repo}</string>
\t</array>
\t<key>RunAtLoad</key>
\t<true/>
\t<key>StandardErrorPath</key>
\t<string>{casa}/Library/Logs/{nombre}-sweep.log</string>
\t<key>StandardOutPath</key>
\t<string>{casa}/Library/Logs/{nombre}-sweep.log</string>
\t<key>StartInterval</key>
\t<integer>{BARRIDO_INTERVALO_S}</integer>
\t<key>WorkingDirectory</key>
\t<string>{repo}</string>
</dict>
</plist>
"""

def instala_barrido(repo: str, agentes: str | None = None,
                     ejecuta=None) -> str:
    """Deja el job de barrido del proyecto instalado (alcance 3: `relay init`).

    Escribe el plist y lo carga con launchd. `agentes` y `ejecuta` son dobles
    para los candados (por defecto, ~/Library/LaunchAgents y launchctl real).
    Devuelve la ruta del plist.
    """
    if ejecuta is None:
        def ejecuta(argv):
            subprocess.run(argv, check=True)
    if agentes is None:
        agentes = os.path.expanduser("~/Library/LaunchAgents")
    os.makedirs(agentes, exist_ok=True)
    destino = os.path.join(agentes, etiqueta_barrido(repo) + ".plist")
    with open(destino, "w", encoding="utf-8") as f:
        f.write(texto_plist_barrido(repo))
    try:
        # El job puede venir ya cargado: el load sobre un job cargado falla.
        # Descargar primero deja la instalación idempotente (instalar dos
        # veces no rompe); si no estaba cargado, la descarga falla y se sigue.
        ejecuta(["launchctl", "unload", "-w", destino])
    except Exception:
        pass
    ejecuta(["launchctl", "load", "-w", destino])
    return destino
