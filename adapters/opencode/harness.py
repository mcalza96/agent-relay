"""Puerto opencode: primitivas de vigilancia contra su base y CLI.

`instalar_guard` queda `pendiente GUARD-PUERTO`; lecturas en solo-lectura,
escrituras por CLI (`session.prompt`, `session.interrupt`, `session.form.*`,
`session.delete`). `crear` acepta dobles (`db_path`, `ejecutar`, `borrar_fn`).
"""
from __future__ import annotations

import datetime
import fcntl
import glob
import importlib.util as _ilu
import json
import os
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402  (único módulo de scripts/ permitido)

# FRONTERA-CERO-OPENCODE: los modulos neutrales llegan por el puerto.
_EXTRA = None


def _ctx() -> dict:
    global _EXTRA
    if _EXTRA is None:
        _EXTRA = puerto.contexto(None)["numeros"]["_extra"]
    return _EXTRA


def _gestion(): return _ctx()["gestion"]
def _buzon(): return _ctx()["inbox"]
def _registro(): return _ctx()["pm_sessions"]
def _proyectos(): return _ctx()["proyectos"]
def _roles(): return _ctx()["roles"]
def _umbrales(): return _ctx()["umbrales"]
def _nucleo(): return _ctx()["nucleo"]  # noqa: E402

MATRIZ = puerto.matriz(
    {puerto.GUARD: "GUARD-PUERTO",
     puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "scripts/tests/test_harness_contrato.py::ContratoParametrizadoTest (opencode, dobles)")
# MCP-HUERFANOS: `liberar` verificado aparte (D-41: fuera del string
# compartido de matriz para no marcar como modificadas las demás capacidades).
MATRIZ[puerto.LIBERAR] = puerto.estado_verificado(
    puerto.FECHA_EVIDENCIA,
    "scripts/tests/test_mcp_huerfanos.py (opencode, dobles) + "
    "reporte MCP-HUERFANOS (runtime 2026-11-24)")
CAPACIDADES = puerto.verificadas(MATRIZ)
# El núcleo se carga por ruta: el adapter no importa módulos de `scripts/`.
def _archivo():
    ruta = os.path.normpath(os.path.join(
        os.path.dirname(os.path.abspath(__file__)), '../../scripts/archivo_sesiones.py'))
    spec = _ilu.spec_from_file_location("nucleo_archivo_opencode", ruta)
    mod = _ilu.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod

BINARIO_HUMO = "opencode"
NOMBRE = BINARIO_HUMO
# FRONTERA-UNICA: literales propios de este harness que R2 veta en el núcleo.
MARCAS = ("session_v2", "opencode.db", "opencode run")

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

_LANZAR = None


def _lanzar():
    """Las tres lecturas propias del lanzador, por ruta; nunca inyecta en el núcleo."""
    global _LANZAR
    if _LANZAR is None:
        ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "lanzar.py")
        spec = _ilu.spec_from_file_location("puerto_opencode_lanzar", ruta)
        mod = _ilu.module_from_spec(spec)
        sys.modules[spec.name] = mod
        spec.loader.exec_module(mod)
        _LANZAR = mod
    return _LANZAR

def crear(root: str, capacidades=None, contexto=None, db_path=None, ejecutar=None,
          borrar_fn=None):
    return Opencode(root, capacidades, contexto=contexto, db_path=db_path,
                    ejecutar=ejecutar, borrar_fn=borrar_fn)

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

def _propios_barrido(repo: str) -> tuple:
    """Pasos periódicos exclusivos de este harness, llamados por el núcleo.

    El despertar lo hace el núcleo una sola vez por buzón (`barrido.barrer`):
    aquí no entra `nudge-idle`/`wake.sweep`, que volvería a enviarlo. Solo reap
    y pty, lo propiamente opencode.
    """
    return (("reap", lambda: _wake()._reap(repo)),
            ("pty", lambda: _vigilar_pty(repo)))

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

# DEV-TOKENS (R5): la traducción de la base vive en `detalle_sesion.py`
# (módulo propio); acá solo se importa por ruta y se delega (D-42).
_detalle_spec = _ilu.spec_from_file_location(
    "opencode_detalle_sesion",
    os.path.join(os.path.dirname(os.path.abspath(__file__)), "detalle_sesion.py"))
_detalle_mod = _ilu.module_from_spec(_detalle_spec)
_detalle_spec.loader.exec_module(_detalle_mod)
# HARNESS-FRESCO: capacidad opcional de servicio de vida larga. `tabla`,
# `ejecutar` y `binario` son dobles para los candados (sin procesos reales).
def _servicio_vivo(tabla=None):
    """(pid, archivos) del `serve --service` vivo, o None."""
    if isinstance(tabla, dict):
        t = tabla
    else:
        lineas = (tabla if tabla is not None else subprocess.run(
            ["ps", "-A", "-o", "pid=,ppid=,command="], capture_output=True, text=True).stdout.splitlines())
        t = {}
        for ln in lineas:
            p = ln.split(None, 2)
            if len(p) == 3:
                try:
                    t[int(p[0])] = (int(p[1]), p[2])
                except ValueError:
                    pass
    pid = next((p for p, (_, cmd) in sorted(t.items())
                if puerto._base_ejecutable(cmd) in _EJECUTABLES
                and "serve" in cmd.split() and "--service" in cmd.split()), None)
    if pid is None:
        return None
    base = os.path.dirname(os.path.abspath(__file__))
    archivos = [os.path.join(base, "inbox.js")]
    archivos += sorted(glob.glob(os.path.join(os.path.dirname(base), "lib", "*.js")))
    return (pid, [a for a in archivos if os.path.isfile(a)])


def _servicio_reiniciar(ejecutar=None, binario=None):
    """`opencode service restart`; un solo reinicio."""
    cmd = [binario or _bin(), "service", "restart"]
    if ejecutar is None:
        r = subprocess.run(cmd, capture_output=True, text=True)
        rc, salida = r.returncode, (r.stderr or r.stdout or "")
    else:
        rc, salida = ejecutar(cmd)
    if rc != 0:
        raise RuntimeError((salida or f"exit {rc}").strip())
    return True


servicio = _servicio_vivo
reiniciar_servicio = _servicio_reiniciar

def _relevos_acreditados(root: str) -> dict:
    """{id_viejo: buzon} de relevos anotados en `.wakes.log`.

    `pm_sessions.configure(..., replace=...)` deja `relevo <vieja> -> <nueva>`
    firmado por el buzon; el registro ya solo trae el id nuevo. Son IDs
    confiables (M-847): la pasada normal los incorpora sin leer historial.
    """
    out: dict = {}
    try:
        with open(_nucleo().log_path(root), encoding="utf-8") as f:
            for line in f:
                partes = line.split()
                # `<fecha> <hora> <tz> <pm> relevo <vieja> -> <nueva>`
                if (len(partes) >= 8 and _registro().managed(partes[3])
                        and partes[4] == "relevo" and partes[6] == "->"):
                    out[partes[5]] = partes[3]
    except OSError:
        pass
    return out

class Opencode(puerto.Harness):
    """Ejecuta el contrato contra la base y el CLI de opencode."""

    CAPACIDADES = CAPACIDADES

    # -- cuota ----------------------------------------------------------
    def cuota_agotada(self, salida: str, ahora=None):
        """Hora de reanudación si ESTE proveedor dice que se le acabó la cuota.

        Su mensaje no trae hora: se aplica el umbral único del proyecto.
        """
        if "usage limit reached" not in (salida or "").lower():
            return None
        ahora = ahora or datetime.datetime.now().astimezone()
        return ahora + datetime.timedelta(minutes=_umbrales().cuota_reanudar)

    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        binario = (pedido.get("binario") or shutil.which("opencode")
                   or os.path.expanduser("~/.opencode/bin/opencode"))
        cmd = [binario, "run", "--title", pedido["titulo"], "--format", "json"]
        pedido.setdefault("harness", NOMBRE)
        pedido["cuota_agotada"] = self.cuota_agotada
        return puerto.lanzar_proceso(pedido, cmd, _session_id)

    def __init__(self, root: str, capacidades=None, contexto=None, db_path=None,
                 ejecutar=None, borrar_fn=None):
        super().__init__(root, capacidades)
        if contexto is not None:
            globals()["_EXTRA"] = contexto["numeros"]["_extra"]
        self._db_path = db_path or DB
        self._ejecutar = ejecutar
        self._borrar_fn = borrar_fn

    # -- internas -------------------------------------------------------
    def _db(self):
        # LECTURA-ACOTADA: la única apertura (solo lectura, plazo de 60 s) vive
        # en el driver; el puerto no abre otra conexión.
        return _wake()._db(self._db_path)

    # -- lecturas del lanzador (antes inyectadas en el núcleo) ------------
    def _is_session_failed(self, sid: str, db_path: str | None = None):
        return _lanzar()._is_session_failed(sid, db_path or self._db_path)

    def _fallback_session_id(self, db_path: str | None, entry: dict):
        return _lanzar()._fallback_session_id(db_path, entry)

    def _reconcile_claims(self, root: str, db_path: str | None = None) -> None:
        _lanzar()._reconcile_claims(root, db_path or self._db_path)

    def _api(self, operacion, sid=None, datos=None, params=None):
        if self._ejecutar is not None:
            return self._ejecutar(operacion, sid, datos, params)
        try:
            return _registro().api(_bin(), operacion, sid, datos, params)
        except KeyError as exc:
            # M-2445: `session.interrupt` responde éxito sin el campo `data`.
            # Es un éxito, no un error: devolver None conserva la semántica
            # (`interrumpir` solo necesita que la llamada no haya fallado).
            if operacion == "session.interrupt" and exc.args == ("data",):
                return None
            raise

    def _humo_interrumpir(self, sid, api=None, estado=None, turno=None):
        """M-2445: api sin KeyError('data') y runtime idle/interrupted."""
        try:
            (api or self._api)("session.interrupt", sid)
            ok = True
        except KeyError as exc:
            if exc.args != ("data",):
                raise
            ok = False
        e = (estado or self.estado)(sid)
        r = (turno or self.ultimo_turno)(sid)
        return {"api_sin_keyerror": ok,
                "idle_interrumpida": e["estado"] == "inactiva"
                and r.get("outcome") == "interrupted"}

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
            registros_pm = _registro().registry(root)
            pm_ids = {}
            for pm, e in registros_pm.items():
                if (not _registro().managed(pm) or not isinstance(e, dict)
                        or e.get("harness", "opencode") != NOMBRE or e.get("creating")):
                    continue
                if e.get("id"):
                    pm_ids[str(e["id"])] = pm
                if e.get("replaces"):
                    pm_ids[str(e["replaces"])] = pm
            lanzamientos = {e.get("session"): e for e in _buzon().launch_records(root)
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
                    buzon = buzones.get(sid) or lanzamientos.get(sid, {}).get("pm") or _roles().po(root)
                    ticket = (_nucleo()._ticket_from_title(titulo)
                              or lanzamientos.get(sid, {}).get("ticket"))
                out.append({"id": sid, "rol": rol, "buzon": buzon, "ticket": ticket,
                            "padre": padre, "directorio": directorio, "titulo": titulo})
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
            return _wake()._find_session(db, root, buzon)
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
        if _nucleo().saltar_cuota(self._root, "", NOMBRE) is not None:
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
                _nucleo().atender_cuota(self._root, NOMBRE, reanudar)
                return False
            raise

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """Cupo de este harness: devuelve los pedidos con sesion ocupada (o
        todavia sin fila y no procesada). Sin base observable cuenta todos."""
        self._pide("activas", root)
        if not os.path.exists(self._db_path):
            return list(entradas)
        procesados = _buzon().devs_procesados(root)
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
                prompt = _buzon().texto_usuario(row) if row else ""
            except Exception:
                prompt = _nucleo().prompt_text(row) if row else ""
            primero = db.execute("select data from session_message where session_id = ?"
                                 " and type = 'user' order by time_created limit 1",
                                 (sid,)).fetchone()
            try:
                primer_prompt = _buzon().texto_usuario(primero) if primero else prompt
            except Exception:
                primer_prompt = prompt
            firmantes = list(w._signers(db, sid))
            try:
                directorio = db.execute(
                    "select directory from session_v2 where id = ?", (sid,)).fetchone()[0]
            except (TypeError, sqlite3.OperationalError):
                directorio = ""
            idle = db.execute("select data from session_message where session_id = ?"
                              " and type = 'idle' order by time_created desc limit 1",
                              (sid,)).fetchone()
            try:
                outcome = json.loads(idle[0]).get("outcome") if idle else None
            except (ValueError, TypeError):
                outcome = None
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
                    "cuando": _iso(cuando), "primer_prompt": primer_prompt,
                    "firmantes": firmantes, "directorio": directorio, "outcome": outcome}
        finally:
            try:
                db.close()
            except Exception:
                pass

    # -- historial ------------------------------------------------------
    def detalle_sesion(self, sid: str) -> dict:
        """Turnos, contexto, tokens y herramientas (DEV-TOKENS, solo lectura)."""
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "detalle_sesion")
        db = self._db()
        try:
            return _detalle_mod._detalle(db, sid)
        except KeyError:  # liberada: se lee su archivo en <gestión>/.sesiones/<mes>/
            gr = os.path.dirname(os.path.abspath(self._root))
            for ruta in sorted(glob.glob(os.path.join(gr, ".sesiones", "*", sid + ".jsonl.gz"))):
                return _detalle_mod._detalle(_detalle_mod._db_archivada(ruta), sid)
            raise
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
        """(jobID, ultima actividad en ms) de un job sin synthetic de cierre.

        Puntas: `shellID` en una tool assistant y `jobID` en un synthetic.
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

    def compacto_desde(self, sid: str, ts) -> bool | None:
        """Si la sesión compactó después de `ts` (ms desde época).

        Lo que el driver hacía en `_foco_pendiente` para la compactación:
        max(time_created) de type 'compaction' para el sid. Sin tabla o sin
        base observable: None (el núcleo lo trata como "no aplica", igual
        que un puerto sin la pregunta).
        """
        try:
            marca = float(ts or 0)
        except (TypeError, ValueError):
            return None
        try:
            db = self._db()
        except Exception:
            return None
        try:
            try:
                row = db.execute("select max(time_created) from session_message"
                                 " where session_id = ? and type = 'compaction'",
                                 (sid,)).fetchone()
            except sqlite3.OperationalError:
                return None
        finally:
            try:
                db.close()
            except Exception:
                pass
        if not row or row[0] is None:
            return False
        try:
            return float(row[0]) > marca
        except (TypeError, ValueError):
            return None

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

    def _datos_archivo(self, db, sid: str) -> dict:
        """Traduce la base a datos neutrales: el núcleo escribe los archivos."""
        return _detalle_mod._datos_archivo(
            db, sid, _archivo().datos_desde_tablas)

    # -- archivo y borrado ----------------------------------------------
    def archivar(self, sid: str, destino: str) -> str:
        puerto.exigir(self._capacidades, puerto.BORRAR, "archivar")
        gr = os.path.dirname(os.path.abspath(destino))
        db = self._db()
        try:
            datos = self._datos_archivo(db, sid)
        finally:
            try:
                db.close()
            except Exception:
                pass
        _archivo().archivar(datos, gr, sid)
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

    def barrido_instalado(self, repo: str) -> bool:
        """Si el job único de la máquina está cargado para el repo registrado."""
        return _proyectos().ETIQUETA_FONDO in set(_proyectos().jobs_cargados())

# -- maquina del harness (pty y plist launchd) -------------------------------
# Viven en el adapter opencode (decision estructura-scripts-2026-11-21,
# punto 2): el daemon opencode-pty y el PATH .opencode/bin son de este
# harness, no del nucleo. Movidos sin cambio de conducta desde
# scripts/wake_nucleo.py.


PTY_PATRON = "opencode-pty daemon"
PTY_TOPE_ZOMBIS = 800
PTY_TOPE_BLOQUEO = 1800
PTY_LOG = ".zombis-pty.log"
PTY_AVISO = ".zombis-pty-avisado"

def _pty_daemons(patron: str = PTY_PATRON, lineas=None,
                 yo: int | None = None) -> list[int]:
    """Pids con el patron en `ps` (verificado: `pgrep -f` no ve al daemon
    desde un hijo); se excluye la propia cadena de ancestros."""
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
    """(zombis, vivos) hijos directos del daemon por STAT; los nietos no cuentan."""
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
    """El daemon murio (desaparecio o zombi); solo lectura."""
    r = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                       capture_output=True, text=True)
    estado = (r.stdout or "").strip()
    return not estado or "Z" in estado

def _pty_anotar(root: str, estado: str, pid: int, zombis: int, vivos: int) -> None:
    """Una linea en UTC por cambio de estado (no cada chequeo)."""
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
    _buzon().send(root, _roles().po(root), "vigilante", f"[bloqueo] pty {pid}: {texto}. "
               "El daemon no se puede reiniciar solo: revisa la maquina.")
    with open(marca, "w", encoding="utf-8") as f:
        f.write(str(pid) + "\n")
    return f"pty {pid}: [bloqueo] al PO ({texto})"

def _vigilar_pty(repo: str, en_seco: bool = False, descubrir=None, contar=None,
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
    root = _gestion().inbox_root(repo)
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

def _instala_barrido(repo: str, agentes: str | None = None,
                     ejecuta=None) -> str:
    """Registra el repo para el fondo único; dobles: `agentes`, `ejecuta`."""
    return _proyectos().instalar_para(repo, agentes=agentes, ejecuta=ejecuta)
