#!/usr/bin/env python3
"""PULSE: single metrics contract of the swarm, per window (1h, today).

Bridge (RUST-81): same public API, no derivation. Gathering (log cursors,
mailbox, receipts, gate queue, ports, git) stays here; every decision over
the drained rows runs in the `relay pulso` binary
(`relay-observe::pulso`) through `core/rust_puente.py::llamar`.
"""
from __future__ import annotations
from core import main as refmain
import copy
import datetime
import glob
import json
import os
import re
import subprocess
import launcher.background_cost as fondo_cost
import core.signatures as firmas
from core import rust_puente as _puente
import core.records as registros
import core.thresholds as umbrales
from core import receipt_contract as contrato
from messaging import store as estado_mod
from core.paths import queue_dir  # single queue path lives in core
# --- Gate classification (single point; used to live across observe/dream) ---
# Real reds: the gate truly failed. `cache` (never ran), `ok-incremental`
# (passed by reuse) and `rojo-sin-fix` (that flow measures coverage, not the
# gate) do not count, nor do rows without a result.
_ROJOS_REALES = frozenset({"rojo", "error", "excepcion", "tope"})
_NO_ROJO = frozenset({"ok", "cache", "ok-incremental"})
def _es_rojo_real(fila: dict) -> bool:
    """True gate failure (single point: table, summary and gauges)."""
    if not isinstance(fila, dict):
        return False
    if fila.get("etapa") == "rojo-sin-fix":
        return False
    resultado = fila.get("resultado")
    if resultado in _NO_ROJO or resultado is None:
        return False
    return resultado in _ROJOS_REALES or isinstance(resultado, str)

def _corridas_gate(filas: list[dict]) -> list[dict]:
    return [f for f in filas
            if isinstance(f, dict)
            and (f.get("etapa") or "fusionado") == "fusionado"]

def _rojo_sin_fix_estado(fila: dict) -> str | None:
    if not isinstance(fila, dict) or fila.get("etapa") != "rojo-sin-fix" or fila.get("cache"):  # ROJO-UNA-VEZ: `cache` is a repeated query, not an evaluation
        return None
    resultado = fila.get("resultado")
    if resultado == "rojo":
        return "detecta"
    if resultado == "ok":
        return "no-detecta"
    return "tope"

# --- Return causes (no `cause` field exists in the rows) ---
# One return per delivery. `rojo-infra` is gate cost, never dev cost: it goes
# on its own GATE row and never enters `devueltas` nor first pass.
CAUSA_DEV = "rojo-dev"
CAUSA_INFRA = "rojo-infra"
CAUSAS = (CAUSA_DEV, "sin-rojo", CAUSA_INFRA, "reemplazada")
CAUSAS_FLUJO = (CAUSA_DEV, "sin-rojo")
CAUSAS_GATE = (CAUSA_INFRA,)
CLASES_GATE = ("completa", "incremental", "cache")
_MOTIVOS_INFRA = ("sin-conteo", "conteo-ambiguo", "tope", "error")
_FALLO_RE = re.compile(r"^(?:FAIL|ERROR):\s*")

def _tests_fallidos(fila: dict) -> frozenset:
    """Failed tests, normalized: without the runner FAIL/ERROR prefix."""
    fallos = fila.get("fallos")
    if not isinstance(fallos, (list, tuple)):
        return frozenset()
    sal = set()
    for fallo in fallos:
        if isinstance(fallo, str):
            nombre = _FALLO_RE.sub("", fallo.strip())
            if nombre:
                sal.add(nombre)
    return frozenset(sal)

def _motivo_infra(fila: dict) -> bool:
    motivo = fila.get("motivo")
    return isinstance(motivo, str) and any(m in motivo for m in _MOTIVOS_INFRA)

def _es_infra(fila: dict, t, rojos=()) -> bool:
    tests = _tests_fallidos(fila)
    if not tests or _motivo_infra(fila):
        return True
    if t is None:
        return False
    ticket = fila.get("ticket") or fila.get("id")
    return any(otro != ticket and abs(t - momento) <= umbrales.rojo_infra_ventana_s
               and tests & otros_tests
               for momento, otro, otros_tests in rojos)

# Stage contract with the producer, next to `_clase_gate` (single point).
# The gate writes `incremental` in its deliveries today; the historic one is
# `entrega`. `ETAPAS` is ALL the vocabulary the gate may write: the cross
# test reads its source (read-only) and demands every literal here, so a
# future rename breaks the test instead of silently drifting.
ETAPAS = frozenset({"fusionado", "entrega", "incremental",
                    "mergear-total", "rojo-sin-fix"})
ETAPA_ENTREGA_HOY = "incremental"
# Open-row urgency (Fable mock, section 2). The order is data, not a new
# traffic light: derivation and view share it.
ETAPAS_EN_CURSO = ("devuelta", "gate cola", "gate corre", "revisión",
                   "dev", "por lanzar", "buzón", "línea")

def _es_entrega(fila: dict) -> bool:
    """Single delivery recognition: today stage and the historic one."""
    if not isinstance(fila, dict):
        return False
    etapa = fila.get("etapa")
    return etapa == "entrega" or etapa == ETAPA_ENTREGA_HOY

def _causa_devolucion(fila: dict, superseded=(), rojos=(), t=None) -> str | None:
    if not isinstance(fila, dict):
        return None
    if fila.get("superseded") or (superseded and fila.get("id") in superseded):
        return "reemplazada"
    etapa = fila.get("etapa")
    if _es_entrega(fila) and _es_rojo_real(fila):
        return CAUSA_INFRA if _es_infra(fila, t, rojos) else CAUSA_DEV
    if etapa == "rojo-sin-fix" and _rojo_sin_fix_estado(fila) == "no-detecta":
        return "sin-rojo"
    return None

def _clase_gate(fila: dict) -> str:
    """Full, incremental or cached run, for one gate row."""
    if fila.get("resultado") == "cache" or fila.get("modo") == "cache":
        return "cache"
    if (fila.get("resultado") == "ok-incremental"
            or fila.get("modo") == "incremental"):
        return "incremental"
    return "completa"

def _num(valor):
    if isinstance(valor, bool) or not isinstance(valor, (int, float)):
        return None
    return valor

def _inicios_mes(ahora):
    first = ahora.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    return first.timestamp(), (first - datetime.timedelta(days=1)).replace(day=1).timestamp()

def _git_salida(repo: str, *args: str) -> str:
    """Git output as text; failure is ValueError, like the drain core."""
    done = subprocess.run(["git", "-C", repo, *args], capture_output=True,
                          text=True)
    if done.returncode:
        raise ValueError(done.stderr.strip())
    return done.stdout.strip()

def _llegada(linea):
    """One drained row as a [stamp, event] pair; None without a stamp."""
    if not isinstance(linea, dict):
        return None
    t = registros.epoch(linea.get("t"))
    if t is None:
        return None
    return [t, linea]

def _jsonable(valor):
    """JSON-safe copy of drained rows (tuples become lists)."""
    if isinstance(valor, dict):
        return {str(k): _jsonable(v) for k, v in valor.items()}
    if isinstance(valor, (list, tuple)):
        return [_jsonable(v) for v in valor]
    if valor is None or isinstance(valor, (str, int, float, bool)):
        return valor
    raise TypeError(f"pulso: drained row is not JSON ({type(valor).__name__})")

# Clock table keys come from the thresholds registry, never from a copy here.
PULSO_RELOJ = "pulso"
# Empty sampling, fail-closed: without sampling or with a blind registry/port,
# nobody invents states. The column says blind and the view shows no sublines.
MUESTRA_VACIA = {"ciego": True}
VACIO = {"po": {"buzon": "", "estado": "sin sesión", "linea": "", "min": None},
         "pms": [], "activos": 0, "registrados": 0, "po_vivo": False,
         "lanzables": False, "ciego": True, "alerta": False}
_ESTADOS_SESION = {"ocupada": "trabajando", "inactiva": "ocioso", "muerta": "muerto"}

class Pulso:
    """Stateful contract: drains cursors, derives in the binary, clock injected."""

    FUENTES = ("gates", "metricas", "costo-fondo", "carga", "wakes", "ticks")
    def __init__(self, gestion: str, ahora=None, abrir=None, repo=None, git=None, sesiones: bool = True):
        self.gestion = gestion
        self.repo = repo
        self._git = git
        self._sesiones = sesiones
        self.precios = contrato.precios(gestion)
        self.abrir = abrir
        self.ahora = (datetime.datetime.now().astimezone() if ahora is None
                      else firmas._consciente(ahora))
        self.ahora_ts = self.ahora.timestamp()
        self.hoy_ts = self.ahora.replace(
            hour=0, minute=0, second=0, microsecond=0).timestamp()
        self.un_hora_ts = (self.ahora - datetime.timedelta(hours=1)).timestamp()
        # One extra day of history: coverage must see the first real row of
        # the log (it may be from yesterday), not just what fits the window.
        desde = min(self.un_hora_ts, self.hoy_ts) - 86400
        self.inicio_mes_ts, self.inicio_anterior_ts = _inicios_mes(self.ahora)
        historia = min(desde, self.inicio_anterior_ts)
        self.cursores = {f: registros.Cursor(gestion, f, desde=(historia if f == "metricas" else desde), abrir=abrir) for f in self.FUENTES}
        self.cursor_tokens = registros.Cursor(gestion, "tokens", desde=historia, abrir=abrir)
        self.cursor_aprobaciones = registros.Cursor(
            gestion, "aprobaciones", desde=desde, abrir=abrir)
        # Drained rows: pairs for the binary, never derived series here.
        self._gate_eventos: list = []
        self._metricas_dev: list = []
        self._modelos_pm: dict[str, str] = {}
        self._costo_eventos: list = []
        self._carga_ultima = None
        self._wakes_pares: list = []
        self._tick_ts: list = []
        self._tokens_eventos, self._tokens_mes_eventos = [], []
        self._aprobaciones: list = []
        self._tokens_cobertura = {"desde": None, "ausente": True}
        self.cobertura = {f: {"desde": None, "rotas": 0, "ausente": True}
                          for f in self.FUENTES}
        self._devs_vivos = 0
        self._corriendo = 0; self._gates_ciego = False
        self._buzones: dict[str, tuple[int, list]] = {}
        self._buzones_edad: dict = {}
        self._lineas_edad: dict = {}
        self._firma_estado = None
        self._abiertas: list = []
        self._pedidos: list = []
        self._por_lanzar: list = []
        self._lanzamientos: dict = {}
        self._rutas_estado: list[list[str]] = []
        self._muestra = None
        self._foto_nativa = None
        self._extras: set[str] = set()   # views riding the photo crossing
    # --- drain ---
    def _drenar(self, memo) -> None:
        for fuente, cursor in self.cursores.items():
            lec = cursor.leer()
            c = self.cobertura[fuente]
            c["rotas"] += lec.rotas
            if not lec.ausente:
                c["ausente"] = False
                sellos = [e["t"] for e in lec.eventos if e["t"] is not None]
                if sellos:
                    c["desde"] = min(sellos) if c["desde"] is None else min(c["desde"], min(sellos))
            for ev in lec.eventos:
                self._agregar(fuente, ev)
        lec_tokens = self.cursor_tokens.leer()
        if not lec_tokens.ausente:
            self._tokens_cobertura["ausente"] = False
            sellos = [e["t"] for e in lec_tokens.eventos if e["t"] is not None]
            if sellos:
                actual = self._tokens_cobertura["desde"]
                self._tokens_cobertura["desde"] = min(sellos) if actual is None else min(actual, min(sellos))
        nuevos = [(ev["t"], ev) for ev in lec_tokens.eventos if ev["t"] is not None]
        self._tokens_mes_eventos.extend(nuevos)
        self._tokens_eventos.extend((t, e) for t, e in nuevos if min(self.un_hora_ts, self.hoy_ts) - 86400 <= t <= self.ahora_ts)
        lec_ap = self.cursor_aprobaciones.leer()
        self._aprobaciones.extend((ev["t"], ev) for ev in lec_ap.eventos if ev["t"] is not None)
    def _agregar(self, fuente: str, ev: dict) -> None:
        t = ev.get("t")
        if t is None:
            return
        if fuente == "gates":
            self._gate_eventos.append([t, ev])
        elif fuente == "metricas":
            rol = ev.get("rol")
            if rol == "pm":
                # The PM session carries its model here (PO/DEV rows carry
                # theirs). Only the model is kept: its tokens never enter the
                # dev aggregates and no extra session is opened.
                modelo, sid = ev.get("gen_ai.request.model"), ev.get("gen_ai.conversation.id")
                if isinstance(modelo, str) and modelo and isinstance(sid, str) and sid:
                    self._modelos_pm[sid] = modelo
                return
            if rol is not None and rol != "dev":
                return
            copia = dict(ev)
            copia["modelo"] = ev.get("gen_ai.request.model")
            self._metricas_dev.append([t, copia])
        elif fuente == "costo-fondo":
            self._costo_eventos.append([t, ev])
        elif fuente == "carga":
            if self._carga_ultima is None or t >= self._carga_ultima[0]:
                self._carga_ultima = (t, ev)
        elif fuente == "wakes":
            for parsed in registros.analizar_wakes(ev.get("texto", "")):
                if parsed["woke"]:
                    self._wakes_pares.append([t, [parsed.get("tipo") or "", parsed.get("buzon") or ""]])
        elif fuente == "ticks":
            self._tick_ts.append(t)
    # --- state (mailboxes and receipts, guarded by mtime) ---
    def _firma_paths(self) -> tuple:
        firma = []
        raiz = os.path.join(self.gestion, "inbox")
        patrones = (os.path.join(queue_dir(raiz), "*.delivery"),
                    os.path.join(queue_dir(raiz), "log"),
                    os.path.join(queue_dir(raiz), "*.json"),
                    os.path.join(queue_dir(raiz), "*.json.claim"),
                    os.path.join(self.gestion, ".lineas", "*.json"),
                    registros.ruta(self.gestion, "gate-cola"))
        self._rutas_estado = [sorted(glob.glob(p)) for p in patrones]
        for patron in patrones:
            for path in sorted(glob.glob(patron)):
                try:
                    st = os.stat(path)
                    firma.append((path, st.st_mtime_ns, st.st_size))
                except OSError:
                    continue
        return tuple(firma)
    def _actualizar_estado(self, lector=None) -> None:
        import messaging.mailbox as inbox_mod
        import board.launchable as lanzables_mod
        import wakeup.wake_loop as nucleo_mod
        import gate.queue as gc_mod
        import core.thresholds as umbrales_mod

        raiz = os.path.join(self.gestion, "inbox")
        umb = umbrales_mod.leer(self.gestion)
        atasco_min = umb.get("dp_atasco_min", 15)
        quiet_min = umbrales_mod.LINEA_QUIETA_MIN
        tope_s = umb.get("gate_tope_s", 900)
        firma = self._firma_paths()

        try:
            pms = inbox_mod.mailboxes(raiz)
        except OSError:
            pms = []
        buzones_edad, quietas_edad = {}, {}
        for pm in pms:
            # Single `inbox check` rule: without a registered session the
            # verdict is "no session", never stuck. Only mailboxes with a
            # registered session count, no new name list.
            if inbox_mod._sesion_registrada(raiz, pm) is None:
                continue
            try:
                mtime = os.stat(inbox_mod.path_of(raiz, pm)).st_mtime_ns
            except OSError:
                continue
            previo = self._buzones.get(pm)
            if previo is not None and previo[0] == mtime:
                msgs = previo[1]
            else:
                msgs = inbox_mod.messages(raiz, pm)
                self._buzones[pm] = (mtime, msgs)
            edades = [(self.ahora_ts - registros.epoch(m.sent)) / 60
                      for m in msgs if m.unread and registros.epoch(m.sent)]
            if edades:
                antigua = max(edades)
                buzones_edad[pm] = {"antigua_min": antigua,
                                    "sin_leer": len(edades),
                                    "atasco_min": atasco_min,
                                    "antigua": antigua > atasco_min}
            todas = [registros.epoch(m.sent) for m in msgs if registros.epoch(m.sent)]
            if todas:
                inactiva = (self.ahora_ts - max(todas)) / 60
                quietas_edad[pm] = inactiva
        self._buzones_edad = buzones_edad
        self._lineas_edad = quietas_edad

        if firma != self._firma_estado:
            self._firma_estado = firma
            # Live devs always come from the quota source
            # (`nucleo.vivos_en`), never from the load event. Without
            # receipts or processes it reports 0.
            self._devs_vivos = nucleo_mod.vivos_en(raiz, lector=lector)[0]
            abrir = self.abrir or open
            self._lanzamientos = {}
            for ruta_log in self._rutas_estado[1]:
                try:
                    with abrir(ruta_log, "r", encoding="utf-8") as f:
                        texto_log = f.read()
                    self._lanzamientos.update({
                        ev.get("id"): ev for ev in
                        (json.loads(l) for l in texto_log.splitlines() if l.strip())
                        if isinstance(ev, dict)})
                except (OSError, ValueError):
                    pass
            self._por_lanzar = []
            for path in self._rutas_estado[2]:
                try:
                    with abrir(path, "r", encoding="utf-8") as f:
                        datos = json.load(f)
                except (OSError, ValueError):
                    continue
                if isinstance(datos, dict) and datos.get("ticket"):
                    self._por_lanzar.append(datos)
            try:
                abiertas = lanzables_mod._entregas_abiertas(raiz, lector=lector)
            except OSError:
                abiertas = []
            self._abiertas = abiertas
            try:
                pedidos = gc_mod._leer(self.gestion)
                self._gates_ciego = False
            except (OSError, ValueError):
                pedidos, self._gates_ciego = [], True
            self._pedidos = pedidos
            self._corriendo = sum(1 for p in pedidos
                                  if p.get("estado") == "corriendo")
    # --- sampling (ports and registry, once per refresh) ---
    def _muestrear_sesiones(self, lector=None):
        """PO/PM session state, sampled once; the binary only normalizes it."""
        import messaging.mailbox as inbox_mod
        import messaging.recipient as destino_valido
        import wakeup.sessions as pm_sessions
        import core.roles as roles
        raiz = os.path.join(self.gestion, "inbox")
        try:
            registro = pm_sessions.registry(raiz)
            po = roles.po(raiz)
            if not isinstance(registro, dict):
                return dict(MUESTRA_VACIA)
        except Exception:
            return dict(MUESTRA_VACIA)
        try:
            abiertas = lector.lineas(raiz) if lector is not None else inbox_mod._lineas_abiertas(raiz)
            lineas = {ln["pm"]: "pm/" + str(ln["linea"])
                      for ln in abiertas if ln.get("pm") and ln.get("linea")}
        except (OSError, ValueError, TypeError):
            lineas = {}

        def minuto(buzon):
            # Only what this refresh already read: a missing mailbox has no
            # minutes, it is never opened or parsed here (0-byte refreshes).
            msgs = None
            for nombre, (_, ya) in self._buzones.items():
                if nombre == buzon:
                    msgs = ya
                    break
            if msgs is None:
                return None
            sellos = [s for s in (registros.epoch(m.sent) for m in msgs) if s is not None]
            return round(max(0.0, (self.ahora_ts - max(sellos)) / 60), 1) if sellos else None

        puertos, ciego = {}, [False]

        def estado_de(sid, nombre):
            if not sid:
                return "sin sesión"
            try:
                if nombre not in puertos:
                    puertos[nombre] = _puerto_de(raiz, nombre)
                crudo = puertos[nombre].estado(sid).get("estado")
            except Exception:
                ciego[0] = True
                return "sin sesión"
            if crudo not in _ESTADOS_SESION:
                ciego[0] = True
                return "sin sesión"
            return _ESTADOS_SESION[crudo]

        def entrada(buzon):
            dato = registro.get(buzon)
            return dato if isinstance(dato, dict) else {}

        try:
            po_sid = destino_valido.sesion_de(registro.get(po))
            fila_po = {"buzon": po, "estado": estado_de(po_sid, entrada(po).get("harness")),
                       "linea": "", "min": minuto(po)}
            pms = []
            for buzon, dato in sorted(registro.items()):
                if buzon == po or not str(buzon).startswith("PM-"):
                    continue
                sid = destino_valido.sesion_de(dato)
                if sid is None:
                    continue
                nombre = dato.get("harness") if isinstance(dato, dict) else None
                pms.append({"buzon": buzon, "estado": estado_de(sid, nombre),
                            "linea": lineas.get(buzon, ""),
                            "min": minuto(buzon)})
        except Exception:
            return dict(MUESTRA_VACIA)
        if ciego[0]:
            return dict(MUESTRA_VACIA)
        # The photo path never evaluates launchables twice: same as before,
        # availability stays out of this sample (see history of `listos=0`).
        return {"po": fila_po, "pms": pms, "lanzables": False}
    # --- native photo ---
    def _carga_util(self) -> dict:
        umb = umbrales.leer(self.gestion)
        return {
            "op": "foto",
            "ahora_ts": self.ahora_ts,
            "hoy_ts": self.hoy_ts,
            "un_hora_ts": self.un_hora_ts,
            "tz_offset_s": self.ahora.utcoffset().total_seconds(),
            "inicio_mes_ts": self.inicio_mes_ts,
            "inicio_anterior_ts": self.inicio_anterior_ts,
            "ventana_infra_s": umbrales.rojo_infra_ventana_s,
            "atasco_min": umb.get("dp_atasco_min", 15),
            "quiet_min": umbrales.LINEA_QUIETA_MIN,
            "tope_s": umb.get("gate_tope_s", 900),
            "precios": self.precios,
            "gates": _jsonable(self._gate_eventos),
            "metricas_dev": _jsonable(self._metricas_dev),
            "pm_modelos": _jsonable(self._modelos_pm),
            "tokens": _jsonable([[t, e] for t, e in self._tokens_eventos]),
            "tokens_mes": _jsonable([[t, e] for t, e in self._tokens_mes_eventos]),
            "tokens_ausente": bool(self._tokens_cobertura["ausente"]),
            "tokens_desde": self._tokens_cobertura["desde"],
            "costo": _jsonable(self._costo_eventos),
            "wakes": _jsonable(self._wakes_pares),
            "ticks": _jsonable(self._tick_ts),
            "carga_ultima": _jsonable(self._carga_ultima[1]) if self._carga_ultima else None,
            "cobertura_fuentes": {
                f: {"ausente": bool(c["ausente"]), "desde": c["desde"],
                    "rotas": c["rotas"]} for f, c in self.cobertura.items()},
            "aprobaciones": _jsonable(self._aprobaciones),
            "abiertas": _jsonable(self._abiertas),
            "pedidos": _jsonable(self._pedidos),
            "por_lanzar": _jsonable(self._por_lanzar),
            "lanzamientos": _jsonable(self._lanzamientos),
            "buzones_edad": _jsonable(self._buzones_edad),
            "lineas_edad": _jsonable(self._lineas_edad),
            "devs_vivos": self._devs_vivos,
            "gates_ciego": self._gates_ciego,
            "relojes": {
                "claves": list(umbrales.RELOJES),
                "tareas": {c: umbrales.TAREA_DE_RELOJ.get(c) for c in umbrales.RELOJES},
                "periodos": {c: umbrales.POR_DEFECTO[c] for c in umbrales.RELOJES},
                "tope_fraccion": umbrales.pulso_tope_fraccion,
            },
        }
    def _vista(self) -> dict:
        """The payload of the last `foto()` (one bridge crossing per refresh).

        Views slice it; only a view asked before any photo crosses once.
        """
        return self._foto_nativa if self._foto_nativa is not None else self._nativa()

    def _nativa(self, memo=None) -> dict:
        # `foto()` crosses once per refresh (cursors are incremental and the
        # binary re-derives over the drained history); the views reuse it.
        memo = memo if memo is not None else estado_mod.MemoLectura(self.gestion)
        self._actualizar_estado(memo)
        self._drenar(memo)
        carga = self._carga_util()
        if self._sesiones:
            carga["muestra"] = _jsonable(self._muestrear_sesiones(memo))
        if self.repo:
            try:
                salida = (self._git or _git_salida)(
                    self.repo, "log", "--first-parent",
                    "--format=%ct%x09%s", refmain.REMOTO)
                carga["git_log"] = salida.splitlines()
            except (OSError, ValueError):
                pass
        for clave, entrada in self._entradas_extra(memo).items():
            carga[clave] = entrada
        self._foto_nativa = _puente.llamar("pulso foto", {"puente": True, **carga})
        return self._foto_nativa
    def foto(self) -> dict:
        """Photo with the frozen schema; the view enriches it via the pieces."""
        nativa = self._nativa()
        return {
            "esquema": nativa.get("esquema", 1),
            "t": nativa.get("t", self.ahora_ts),
            "ventanas": copy.deepcopy(nativa.get("ventanas", {})),
            "ahora": copy.deepcopy(nativa.get("ahora", {})),
            "cobertura": copy.deepcopy(nativa.get("cobertura", {})),
        }
    def sesiones_roles(self) -> dict:
        """PO/PM state of the sample: the panel paints, never polls the port."""
        if not self._sesiones:
            return dict(VACIO)
        nativa = self._vista()
        sesiones = nativa.get("sesiones")
        if not isinstance(sesiones, dict) or sesiones.get("ciego", True):
            return dict(VACIO)
        return copy.deepcopy(sesiones)

    def relojes(self) -> list:
        """Clock table over the already drained background-cost events."""
        return copy.deepcopy(self._vista().get("relojes", []))

    def tokens(self) -> dict:
        """Dev (metrics) and PO/PM (tokens log) tokens, no files opened."""
        return copy.deepcopy(self._vista().get("tokens", {}))

    def lineas(self) -> dict:
        """Per-PM lines: launches, relaunches, merges and tokens, all drained."""
        return copy.deepcopy(self._vista().get("lineas", {}))

    def razones(self, foto):
        """Gate and background reasons over the photo; no queue today, no block."""
        razones = self._vista().get("razones")
        return copy.deepcopy(razones) if razones else None

    def en_curso(self) -> list:
        """One row per open request, in urgency order."""
        return copy.deepcopy(self._vista().get("en_curso", []))

    def ciclo(self) -> dict:
        return copy.deepcopy(self._vista().get("ciclo", {}))

    def ayer_a_esta_hora(self) -> dict:
        return copy.deepcopy(self._vista().get("ayer", {}))

    def ultima_carga(self) -> dict:
        """History: the newest row, with its hour; never the load of now."""
        if self._carga_ultima is None:
            return {"cubierto": False, "registro": "carga"}
        t, ev = self._carga_ultima
        fila = {clave: valor for clave, valor in ev.items()
                if clave not in ("fuente", "t")}
        fila["t"] = t
        fila["hora"] = datetime.datetime.fromtimestamp(
            t, self.ahora.tzinfo).strftime("%H:%M")
        fila["es_actual"] = False
        fila["cubierto"] = True
        fila["registro"] = None
        return fila

    def revisor_ab(self) -> dict:
        """Reviewer A/B over the drained rows; reads nothing beyond the drain."""
        return self._extra("revisor_ab")

    def tope(self) -> int:
        """Next-interval factor, sliced from the photo payload (no crossing)."""
        return int(self._vista().get("tope", {}).get("factor", 1))

    def salud(self) -> str:
        """Health line sliced from the photo payload (root = the repo)."""
        return self._extra("salud")["texto"]

    def _extra(self, clave: str) -> dict:
        """A view that rides the photo crossing; asked cold, one more photo."""
        if clave not in self._extras:
            self._extras.add(clave)
            self._foto_nativa = None
        return copy.deepcopy(self._vista()[clave])

    def _entradas_extra(self, memo) -> dict:
        """Drained inputs of the opt-in views, carried by the photo payload."""
        entradas = {}
        if "revisor_ab" in self._extras:
            entradas["revisor_in"] = self._entradas_revisor()
        if "salud" in self._extras:
            entradas["salud_in"] = _entradas_salud(
                self.repo or "", self.gestion, self.ahora)
        return entradas

    def _entradas_revisor(self) -> dict:
        from core.records import launch_records
        entradas = [{k: e.get(k) for k in ("id", "rol", "grupo", "buzon", "ticket")}
                    for e in launch_records(self.gestion) if isinstance(e, dict)]
        recibos = {pid: datos for pid, (datos, _) in
                   estado_mod._recibos_de(self.gestion).items()}
        anotados = {}
        ruta_grupos = os.path.join(queue_dir(self.gestion), ".revisiones-grupos.txt")
        try:
            with open(ruta_grupos, encoding="utf-8") as archivo:
                for linea in archivo:
                    partes = linea.rstrip("\n").split("\t")
                    if len(partes) == 5:
                        anotados[partes[0]] = partes[1]
        except OSError:
            pass
        por_buzon: dict[str, dict] = {}
        for _, ev in self._tokens_eventos:
            buzon = ev.get("buzon")
            if not buzon:
                continue
            vals = _tokens_de_fila(ev.get("tokens")) or (0, 0, 0)
            d = por_buzon.setdefault(buzon, {"decide": 0, "revisor": 0})
            d["revisor" if str(buzon).startswith("revisor-") else "decide"] += sum(vals)
        rojos = sorted({str(ev.get("ticket") or ev.get("pr"))
                        for _, ev in self._gate_eventos
                        if ev.get("etapa") == "mergear-total" and _es_rojo_real(ev)})
        return {"entradas": _jsonable(entradas), "recibos": _jsonable(recibos),
                "grupos": _jsonable(anotados), "tokens_buzon": _jsonable(por_buzon),
                "rojos": _jsonable(rojos)}

def _tokens_de_fila(tok) -> tuple | None:
    if not isinstance(tok, dict):
        return None
    vals = [tok.get(c) for c in ("entrada", "cache", "salida")]
    if not all(isinstance(v, int) and not isinstance(v, bool) for v in vals):
        return None
    return tuple(vals)

def _puerto_de(root, nombre, puerto=None):
    """Injectable for tests; in production, the port the registry declares."""
    if puerto is not None:
        return puerto(root, nombre) if callable(puerto) else puerto
    from worktree.state import lanzar_modulo
    lanzar = lanzar_modulo()
    import harness
    from core.adapters_dir import dir_adapters
    return harness.cargar(dir_adapters(), nombre or lanzar.propio()).crear(root)

def anotar_pintada(gestion: str, t0_ms) -> None:
    """Each paint logs its cost with the same background writer."""
    fondo_cost.anotar(PULSO_RELOJ, gestion, t0_ms, "hizo")

def _entradas_salud(root: str, gestion: str, today=None) -> dict:
    """Drained inputs of the health line: gates, last pass, quota, launchables."""
    import board.launchable as lanzables
    import wakeup.wake_loop as nucleo
    today = today or datetime.datetime.now().astimezone()
    corriendo, espera = 0, 0
    try:
        pedidos = registros.gate_leer(gestion) if gestion else []
        vivos = [p for p in pedidos if p.get("estado") in registros.GATE_VIVOS]
        espera = sum(1 for p in vivos if p.get("estado") == "encolado")
        corriendo = len(vivos) - espera
    except Exception:
        pass
    fondo_min = None
    try:
        with open(os.path.join(gestion, ".sesiones", "costo-fondo.jsonl"),
                  encoding="utf-8") as archivo:
            inicios = [float(f["inicio_s"]) for f in
                       (json.loads(l) for l in archivo.read().splitlines() if l.strip())
                       if isinstance(f, dict) and f.get("tarea") == "sweep"
                       and isinstance(f.get("inicio_s"), (int, float))]
        if inicios:
            fondo_min = max(0.0, (today.timestamp() - max(inicios)) / umbrales.SEG_POR_MIN)
    except (OSError, UnicodeError, ValueError):
        pass
    try:
        vivos = nucleo.vivos_en(root)[0]
    except Exception:
        vivos = 0
    try:
        lanz = lanzables.lanzables(gestion) if gestion else []
    except Exception:
        lanz = []
    listos = sum(1 for fila in lanz if fila.get("motivo") is None)
    return {"gates_corriendo": corriendo, "gates_espera": espera,
            "fondo_min": fondo_min, "vivos": vivos,
            "cupo": umbrales.cupo_maquina, "lanzables": listos}


def linea_salud(root: str, gestion: str, today=None) -> str:
    """One health line (public: the signature wake-up uses it as a header)."""
    return _puente.llamar("pulso salud", {"puente": True,
        **_entradas_salud(root, gestion, today)})["texto"]

def foto(gestion: str, ahora=None, abrir=None, estado: Pulso | None = None,
         repo: str | None = None, git=None) -> dict:
    """Single photo. With `estado` it reuses cursors (the view calls `Pulso`)."""
    pulso = estado or Pulso(gestion, ahora=ahora, abrir=abrir, repo=repo, git=git)
    return pulso.foto()


def revisor_ab(gestion: str, estado: Pulso | None = None, **kwargs) -> dict:
    """Reviewer A/B, without touching the `foto()` schema or writing.

    With a drained `Pulso` it reuses its cursors; without one it drains a full
    photo and returns only the four figures per group of the ticket.
    """
    pulso = estado or Pulso(gestion, **kwargs)
    if estado is None:
        pulso.foto()
    return pulso.revisor_ab()
