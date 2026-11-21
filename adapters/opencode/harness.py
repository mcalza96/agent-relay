"""Puerto opencode: las primitivas de vigilancia contra la base real (paso 3).

El nucleo (`scripts/vigilar.py`) decide la politica; este adapter solo la
ejecuta contra la base de opencode y su CLI. Sin `lanzar` ni
`instalar_guard` (pasos 4-5): no estan en `CAPACIDADES` y fallan como no
soportados.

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
import importlib.util as _ilu
import os
import shutil
import sqlite3
import subprocess
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402
import archivo_sesiones  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

CAPACIDADES = frozenset({puerto.BASICA, puerto.HISTORIAL, puerto.INTERRUMPIR,
                         puerto.PREGUNTAS, puerto.BORRAR})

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


class Opencode(puerto.Harness):
    """Ejecuta el contrato contra la base y el CLI de opencode."""

    CAPACIDADES = CAPACIDADES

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
            return db.execute("select id, parent_id, title, directory, time_archived,"
                              " time_busy, time_idle from session_v2 where id = ?",
                              (sid,)).fetchone()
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
        w = _wake()
        db = self._db()
        try:
            filas = db.execute("select id, parent_id, title, directory from session_v2"
                               " where time_archived is null").fetchall()
            buzones: dict = {}
            for pm in sorted(inbox.mailboxes(root)):
                if not pm_sessions.managed(pm):
                    continue
                try:
                    for sid in w.find_all_sessions(db, root, pm):
                        buzones.setdefault(sid, pm)
                except Exception:
                    continue
            lanzar = set(wake_nucleo._load_log_sids(root))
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
                    try:
                        buzon = buzones.get(sid) or w._resolve_pm(db, root, sid, titulo, padre)
                    except Exception:
                        buzon = "PO"
                    ticket = (wake_nucleo._ticket_from_title(titulo)
                              or w._ticket_from_prompt(db, sid))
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
        db = self._db()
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
        if fila is None or fila[4] is not None:
            return {"estado": "muerta", "desde": _iso((fila[5] if fila else None)
                                                     or (fila[6] if fila else None))}
        marca = max(fila[5] or 0, fila[6] or 0)
        return {"estado": "ocupada" if self._ocupada(fila) else "inactiva",
                "desde": _iso(marca)}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        fila = self._viva(sid)
        if self._ocupada(fila):
            raise puerto.SesionOcupada(f"sesion ocupada {sid!r}: el turno no se interfiere")
        self._api("session.prompt", sid, {"text": texto, "delivery": "queue"})
        return True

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
