#!/usr/bin/env python3
"""PULSO: contrato único de métricas del enjambre, por ventanas (1h, hoy)."""
from __future__ import annotations
from core import main as refmain
import datetime
import glob
import json
import os
import re
import statistics
import subprocess
import launcher.background_cost as costo_fondo
import core.signatures as firmas
import observe.observe_devs as observa_devs
import observe.pulse_roles as pulso_roles
import core.records as registros
import core.thresholds as umbrales
from core import receipt_contract as contrato
from worktree import state_store as estado_mod
from core.paths import queue_dir  # COLA-RUTA-EN-CORE: la ruta de la cola es capa 0
# --- Clasificación del gate (punto único; antes repartida en observa/dream) ---
# Rojos reales: el gate falló de verdad. No cuentan `cache` (no corrió),
# `ok-incremental` (pasó por reuso) ni `rojo-sin-fix` (ese flujo mide
# cobertura, no el gate), ni filas sin resultado.
_ROJOS_REALES = frozenset({"rojo", "error", "excepcion", "tope"})
_NO_ROJO = frozenset({"ok", "cache", "ok-incremental"})
def _es_rojo_real(fila: dict) -> bool:
    """Falla real del gate (punto único: tabla, resumen e indicadores)."""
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
    if not isinstance(fila, dict) or fila.get("etapa") != "rojo-sin-fix" or fila.get("cache"):  # ROJO-UNA-VEZ: `cache` = consulta repetida, no evaluación
        return None
    resultado = fila.get("resultado")
    if resultado == "rojo":
        return "detecta"
    if resultado == "ok":
        return "no-detecta"
    return "tope"

# --- Derivaciones (no hay campo `causa` en los registros) ---
# Una devolución por entrega. `rojo-infra` es costo del gate, no del dev: va
# en su propia fila del GATE y no entra en `devueltas` ni en la 1.ª pasada.
CAUSA_DEV = "rojo-dev"
CAUSA_INFRA = "rojo-infra"
CAUSAS = (CAUSA_DEV, "sin-rojo", CAUSA_INFRA, "reemplazada")
CAUSAS_FLUJO = (CAUSA_DEV, "sin-rojo")
CAUSAS_GATE = (CAUSA_INFRA,)
CLASES_GATE = ("completa", "incremental", "cache")
_MOTIVOS_INFRA = ("sin-conteo", "conteo-ambiguo", "tope", "error")
_FALLO_RE = re.compile(r"^(?:FAIL|ERROR):\s*")

def _tests_fallidos(fila: dict) -> frozenset:
    """Tests fallidos normalizados: sin el prefijo FAIL/ERROR del runner."""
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

# Contrato de etapas con el productor, junto a `_clase_gate` (punto único).
# `dw/gate.py` escribe hoy `incremental` en sus entregas; la histórica es
# `entrega`. `ETAPAS` es TODO el vocabulario que el gate puede escribir: el
# test cruzado lee su fuente (solo lectura) y exige que cada literal esté acá,
# de modo que un renombre futuro rompe el test sin compartir el archivo.
ETAPAS = frozenset({"fusionado", "entrega", "incremental",
                    "mergear-total", "rojo-sin-fix"})
ETAPA_ENTREGA_HOY = "incremental"
# PULSO-EN-CURSO: urgencia de las filas abiertas (maqueta Fable, §2). El orden
# es dato, no un semáforo nuevo: lo comparten la derivación y la vista.
ETAPAS_EN_CURSO = ("devuelta", "gate cola", "gate corre", "revisión",
                   "dev", "por lanzar", "buzón", "línea")

def _es_entrega(fila: dict) -> bool:
    """Único reconocimiento de entregas: la etapa de hoy y la histórica."""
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
    """Completa, incremental o cache, para una corrida de gate."""
    if fila.get("resultado") == "cache" or fila.get("modo") == "cache":
        return "cache"
    if (fila.get("resultado") == "ok-incremental"
            or fila.get("modo") == "incremental"):
        return "incremental"
    return "completa"

def _p50(vals: list):
    return statistics.median(vals) if vals else None

def _p90(vals: list):
    return firmas._p90(vals) if vals else None

# PULSO-CICLO: sin columna `1h` en el ciclo (decisión 7).
TRAMOS_CICLO = ("lanzar_entrega", "entrega_aprobada", "aprobada_main", "total")

def _p50_n(vals):
    mediana = _p50(vals)
    return {"p50": int(mediana) if isinstance(mediana, float) and mediana.is_integer()
            else mediana, "n": len(vals)}

def _num(valor):
    if isinstance(valor, bool) or not isinstance(valor, (int, float)):
        return None
    return valor

# PULSO-MERGES-REALES: única fuente de merges, los commits de primer padre de
# `origin/main` (incluye los hechos a mano, que nunca escriben `mergear-total`).
# La fila `mergear-total` solo nombra el ticket de un PR ya mergeado: no suma.
_PR_MERGE_RE = re.compile(r"(?:merge pull request|pull request)\s+#(\d+)", re.I)
_PR_SQUASH_RE = re.compile(r"\(#(\d+)\)")

def _pr_de_merge(asunto: str) -> int | None:
    """PR de un merge de GitHub: `Merge pull request #N` o squash `(#N)`."""
    m = _PR_MERGE_RE.search(asunto) or _PR_SQUASH_RE.search(asunto)
    return int(m.group(1)) if m else None

def _merges_de_main(repo: str, desde: float, hasta: float, git=None) -> dict:
    """{pr: sello} de merges en `origin/main`; git inyectable, sin fetch."""
    if not repo or not os.path.exists(os.path.join(repo, ".git")):
        return {}
    try:
        salida = (git or _git_salida)(repo, "log", "--first-parent",
                                      "--format=%ct%x09%s", refmain.REMOTO)
    except (OSError, ValueError):
        return {}
    merges = {}
    for linea in salida.splitlines():
        sello, _, asunto = linea.partition("\t")
        try:
            t = int(sello)
        except ValueError:
            continue
        pr = _pr_de_merge(asunto)
        if pr is not None and desde <= t <= hasta:
            merges.setdefault(pr, t)   # un PR repetido cuenta una sola vez
    return merges

def _git_salida(repo: str, *args: str) -> str:
    """Salida de git en texto; fallo en ValueError, como `dw.nucleo.git`."""
    done = subprocess.run(["git", "-C", repo, *args], capture_output=True,
                          text=True)
    if done.returncode:
        raise ValueError(done.stderr.strip())
    return done.stdout.strip()

# PULSO-TOKENS: claves de `gen_ai.usage.*`; sin alguna, CIEGO nunca cero.
# El resto viaja con la sesión para el bloque ROLES.
_USO_TOKEN = ("gen_ai.usage.input_tokens", "gen_ai.usage.cache_read.input_tokens",
              "gen_ai.usage.output_tokens")

def _tokens_de_metrica(ev):
    vals = [ev.get(c) for c in _USO_TOKEN]
    if not all(isinstance(v, int) and not isinstance(v, bool) for v in vals):
        return None
    return (ev.get("gen_ai.request.model"), vals[0], vals[1], vals[2],
            ev.get("buzon"), ev.get("harness"))

def _resumen_tokens(vals: list) -> dict:
    """n, total, p50, % de caché y los tres sumandos de cada (in, cache, out)."""
    buenos = [v for v in vals if isinstance(v, (tuple, list)) and len(v) >= 3
              and all(isinstance(x, int) and not isinstance(x, bool) for x in v[:3])]
    if not buenos:
        return {"n": 0, "total": None, "tok_p50": None, "cache_pct": None,
                "entrada": None, "cache": None, "salida": None}
    totales = [sum(v[:3]) for v in buenos]
    entrada = sum(v[0] for v in buenos)
    cache = sum(v[1] for v in buenos)
    salida = sum(v[2] for v in buenos)
    den = entrada + cache
    mediana = statistics.median(totales)
    if isinstance(mediana, float) and mediana.is_integer():
        mediana = int(mediana)  # la mediana de n par no debe ensuciar la celda
    return {"n": len(buenos), "total": sum(totales),
            "tok_p50": _num(mediana),
            "cache_pct": round(100 * cache / den) if den else None,
            "entrada": entrada, "cache": cache, "salida": salida}

def _tarifa(precios: dict, modelo):
    """Solo una tarifa completa y numérica; incompleta es CIEGO, nunca 0."""
    if not isinstance(modelo, str) or not modelo:
        return None
    t = precios.get(modelo)
    if not isinstance(t, dict) or not all(
            isinstance(t.get(c), (int, float)) and not isinstance(t.get(c), bool)
            for c in ("entrada", "cache", "salida")):
        return None
    return t

def _costo(resumen: dict, tarifa) -> float | None:
    """USD de un resumen por tarifa; sin tarifa o sin sumandos, None (CIEGO)."""
    claves = ("entrada", "cache", "salida")
    if tarifa is None or any(resumen.get(c) is None for c in claves):
        return None
    return round(sum(resumen[c] * tarifa[c] for c in claves) / 1_000_000, 6)

def _inicios_mes(ahora):
    # Primer instante del mes actual y del anterior, en la zona de `ahora`.
    i = ahora.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    return i.timestamp(), (i - datetime.timedelta(days=1)).replace(day=1).timestamp()

def _tokens_de_fila(tok) -> tuple | None:
    if not isinstance(tok, dict): return None
    vals = [tok.get(c) for c in ("entrada", "cache", "salida")]
    if not all(isinstance(v, int) and not isinstance(v, bool) for v in vals): return None
    return tuple(vals)

class _Serie:
    """Contadores por cubeta de un minuto y valores crudos para percentiles."""
    def __init__(self):
        self.conteos: dict[int, dict[str, int]] = {}
        self.crudos: dict[str, list[tuple[float, object]]] = {}
    def contar(self, t: float, clave: str, n: int = 1) -> None:
        cubeta = self.conteos.setdefault(int(t // 60), {})
        cubeta[clave] = cubeta.get(clave, 0) + n
    def valor(self, t: float, clave: str, valor) -> None:
        self.crudos.setdefault(clave, []).append((t, valor))
    def n(self, clave: str, desde: float, hasta: float) -> int:
        return sum(c.get(clave, 0) for minuto, c in self.conteos.items()
                   if desde <= minuto * 60 <= hasta)
    def vals(self, clave: str, desde: float, hasta: float) -> list:
        return [v for t, v in self.crudos.get(clave, ()) if desde <= t <= hasta]
    def ultimo_t(self, clave: str, desde: float, hasta: float) -> float | None:
        """Sello más reciente de una clave; el valor del evento NO es un sello."""
        return max((t for t, _ in self.crudos.get(clave, ()) if desde <= t <= hasta),
                   default=None)
    def suma(self, clave: str, desde: float, hasta: float) -> float:
        return sum(v for t, v in self.crudos.get(clave, ())
                   if desde <= t <= hasta and isinstance(v, (int, float)))

# PULSO-RELOJES (enmienda 19:4x): `umbrales.RELOJES` da las claves de intervalo
# de POR_DEFECTO y `umbrales.TAREA_DE_RELOJ` su correspondencia con el jsonl;
# el PERÍODO se lee del registro (nunca se copia). PULSO no nombra harnesses.
PULSO_RELOJ = "pulso"

class Pulso:
    """Contrato stateful: drena cursores y arma la foto con reloj inyectable."""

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
        # Un día extra de historia: la cobertura debe ver el primer dato real
        # del registro (puede ser de ayer), no solo lo que cae en la ventana.
        desde = min(self.un_hora_ts, self.hoy_ts) - 86400
        self.inicio_mes_ts, self.inicio_anterior_ts = _inicios_mes(self.ahora)
        # PANEL-USD-MES: los MISMOS cursores de métricas y tokens leen desde el
        # mes anterior para sumar el mes; no hay lector ni productor nuevo.
        historia = min(desde, self.inicio_anterior_ts)
        self.series = {f: _Serie() for f in self.FUENTES}
        # PULSO-RELOJES: filas crudas ya leídas por el cursor de costo-fondo
        # (sin abrir nada nuevo) para la tabla de relojes.
        self._costo_eventos: list[tuple[float, dict]] = []
        self.cursores = {f: registros.Cursor(gestion, f, desde=(historia if f == "metricas" else desde), abrir=abrir) for f in self.FUENTES}
        # Fuente propia de tokens: va fuera de `FUENTES` para no cambiar la
        # forma de `foto()` (los consumidores actuales fijan su esquema).
        self.cursor_tokens = registros.Cursor(gestion, "tokens", desde=historia, abrir=abrir)
        self._tokens_eventos, self._tokens_mes_eventos = [], []
        # Modelo de cada sesión PM, ya leído de `metricas` en esta misma pasada:
        # `tokens.jsonl` no lo trae y el panel no abre el puerto (sin 2.º lector).
        self._modelos_pm: dict[str, str] = {}
        self._tokens_cobertura = {"desde": None, "ausente": True}
        self.cobertura = {f: {"desde": None, "rotas": 0, "ausente": True}
                          for f in self.FUENTES}
        self._primera: dict[str, tuple[float, bool]] = {}
        self._ultima_carga = None
        self._devs_vivos = 0
        self._corriendo = 0; self._gates_ciego = False
        self._buzones: dict[str, tuple[int, list]] = {}
        self._firma_estado = None
        self._superseded: set[str] = set()
        self._gate_eventos: list[tuple[float, dict]] = []
        self._varados: list[dict] = []
        self._atascos: dict = {"buzones": [], "lineas_quietas": [],
                               "pedidos_varados": []}
        # PULSO-EN-CURSO: fuera de `FUENTES` para no cambiar la forma de
        # `foto()`; el panel lo drena y lo inyecta igual que `tokens`.
        self.cursor_aprobaciones = registros.Cursor(
            gestion, "aprobaciones", desde=desde, abrir=abrir)
        self._aprobaciones: list[tuple[float, dict]] = []
        self._abiertas: list = []
        self._pedidos: list = []
        self._por_lanzar: list = []
        self._lanzamientos: dict = {}
        self._rutas_estado: list[list[str]] = []
        self._sesiones_roles = None
    # --- ingesta ---
    def _agregar(self, fuente: str, ev: dict) -> None:
        t = ev.get("t")
        if t is None:
            return
        s = self.series[fuente]
        if fuente == "gates":
            self._agregar_gates(s, t, ev)
        elif fuente == "metricas":
            rol = ev.get("rol")
            if rol == "pm":
                # La sesión PM trae su modelo aquí (PO/DEV ya lo traen en su
                # fila). Solo se guarda el modelo: sus tokens NO entran en los
                # agregados de dev ni se abre ninguna sesión adicional.
                modelo, sid = ev.get("gen_ai.request.model"), ev.get("gen_ai.conversation.id")
                if isinstance(modelo, str) and modelo and isinstance(sid, str) and sid:
                    self._modelos_pm[sid] = modelo
                return
            if rol is not None and rol != "dev":
                return
            s.valor(t, "sesion", 1)
            d = _num(ev.get("duracion_s"))
            if d is not None:
                s.valor(t, "sesion_dur", d)
            modelo = ev.get("gen_ai.request.model")
            if modelo:
                s.valor(t, "modelo:" + str(modelo), 1)
            tok = _tokens_de_metrica(ev)
            if tok is not None:
                s.valor(t, "token_sesion", tok)
        elif fuente == "costo-fondo":
            self._costo_eventos.append((t, ev))
            cpu = _num(ev.get("cpu_ms"))
            if cpu is not None:
                s.valor(t, "cpu:" + str(ev.get("tarea") or "?"), cpu)
        elif fuente == "carga":
            if self._ultima_carga is None or t >= self._ultima_carga[0]:
                self._ultima_carga = (t, ev)
        elif fuente == "wakes":
            for parsed in registros.analizar_wakes(ev.get("texto", "")):
                if parsed["woke"]:
                    s.valor(t, "despertares", 1)
                    s.valor(t, "buzon:" + str(parsed["buzon"]), 1)
        elif fuente == "ticks":
            s.valor(t, "ticks", 1)
    def _agregar_gates(self, s: _Serie, t: float, ev: dict) -> None:
        self._gate_eventos.append((t, ev))
        etapa = ev.get("etapa")
        if _es_entrega(ev):
            s.valor(t, "entregas", 1)
        if etapa == "mergear-total" and ev.get("resultado") == "ok":
            # Unica fuente viva: `dw.gate._registrar_total` deja esta fila en
            # cada merge que completa. `main-post-merge` dejó de escribirse.
            s.valor(t, "merge_ok", (ev.get("ticket"), ev.get("pr"),
                                    ev.get("inicio")))
        if not _corridas_gate([ev]):
            return
        s.valor(t, "gate:" + _clase_gate(ev), 1)
        rojo = _es_rojo_real(ev)
        if rojo:
            s.valor(t, "rojos", 1)
        s.valor(t, "gate_tree", (ev.get("tree"), rojo,
                                 ev.get("resultado") == "ok"))
        for clave, campo in (("espera", "espera_s"), ("duracion", "duracion_s")):
            v = _num(ev.get(campo))
            if v is not None:
                s.valor(t, clave, v)
    def _derivar(self, lector=None) -> None:
        """Devolución por entrega, rojo-infra aparte; recalcula sobre el historial."""
        s = self.series["gates"]
        for clave in [c for c in s.crudos
                      if c in ("primera", "devoluciones")
                      or c.startswith("devol:")]:
            s.crudos.pop(clave, None)
        entregas = [(t, ev) for t, ev in self._gate_eventos if _es_entrega(ev)]
        rojos = [(t, ev.get("ticket") or ev.get("id"), _tests_fallidos(ev))
                 for t, ev in entregas if _es_rojo_real(ev)]
        vistos = set()
        for t, ev in self._gate_eventos:
            causa = _causa_devolucion(ev, self._superseded, rojos, t)
            if causa is None:
                continue
            sha = ev.get("sha")
            ticket = ev.get("ticket") or ev.get("id")
            dia = datetime.datetime.fromtimestamp(t, self.ahora.tzinfo).date()
            clave = (ticket, ("sha", sha) if sha else ("dia", dia))
            if (clave, causa) in vistos:
                continue
            vistos.add((clave, causa))
            s.valor(t, "devol:" + causa, 1)
            if causa != CAUSA_INFRA:
                s.valor(t, "devoluciones", 1)
        self._primera = {}
        for t, ev in sorted(entregas, key=lambda par: par[0]):
            pedido = ev.get("ticket") or ev.get("id") or ev.get("sha")
            if not pedido or pedido in self._primera:
                continue
            if _es_rojo_real(ev) and _es_infra(ev, t, rojos):
                continue  # un rojo de infra no baja la 1.ª pasada
            # `ok-incremental` es verde para el gate (`dw.gate.verde`):
            # la pasada de hoy también es primera pasada exitosa.
            paso = ev.get("resultado") in ("ok", "ok-incremental")
            self._primera[pedido] = (t, paso)
            s.valor(t, "primera", 1 if paso else 0)
    # --- estado (buzones y recibos), con guarda por mtime ---
    def _firma_paths(self) -> tuple:
        firma = []
        raiz = os.path.join(self.gestion, "inbox")
        patrones = (os.path.join(queue_dir(raiz), "*.delivery"),
                    os.path.join(queue_dir(raiz), "log"),
                    os.path.join(queue_dir(raiz), "*.json"),
                    os.path.join(queue_dir(raiz), "*.json.claim"),
                    os.path.join(self.gestion, ".lineas", "*.json"),
                    registros.ruta(self.gestion, "gate-cola"))
        # EN-CURSO reutiliza estas rutas: no agrega patrones nuevos.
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
        import wakeup.wake_loop as wake_nucleo_mod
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
        buzones, quietas = [], []
        for pm in pms:
            # Criterio único de `inbox.py check`: sin sesión registrada el
            # veredicto es «sin sesion», no atasco. Sin lista nueva de nombres:
            # solo cuentan los buzones con sesión registrada en el catálogo.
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
                if antigua > atasco_min:
                    buzones.append({"buzon": pm, "sin_leer": len(edades),
                                    "minutos": round(antigua, 1)})
            todas = [registros.epoch(m.sent) for m in msgs if registros.epoch(m.sent)]
            if todas:
                inactiva = (self.ahora_ts - max(todas)) / 60
                if inactiva > quiet_min:
                    quietas.append({"linea": pm,
                                    "minutos": round(inactiva, 1)})

        if firma != self._firma_estado:
            self._firma_estado = firma
            # Devs vivos: siempre la fuente del cupo (`wake_nucleo.vivos_en`),
            # nunca el evento de carga. Sin recibos ni procesos da 0.
            self._devs_vivos = wake_nucleo_mod.vivos_en(raiz, lector=lector)[0]
            abrir = self.abrir or open
            # EN CURSO guarda lo que hoy se cuenta y se bota: sellos de
            # lanzamiento y reservas sin reclamar. Las rutas vienen de la firma;
            # solo se abren si cambió, así el cuadro quieto cuesta 0 aperturas.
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
            self._superseded = set()
            varados = []
            for id_, _, recibo, pm, ticket in abiertas:
                if isinstance(recibo, dict) and recibo.get("status") == "superseded":
                    self._superseded.add(id_)
                ts = registros.epoch(recibo.get("ts")) if isinstance(recibo, dict) else None
                if ts is not None and self.ahora_ts - ts > tope_s:
                    varados.append({"id": id_, "ticket": ticket, "pm": pm,
                                    "minutos": round((self.ahora_ts - ts) / 60, 1)})
            try:
                pedidos = gc_mod._leer(self.gestion)
                self._gates_ciego = False
            except (OSError, ValueError):
                pedidos, self._gates_ciego = [], True
            self._pedidos = pedidos
            # Enmienda 2: la cola ya leída aquí da el `suites` del proyecto.
            # Sin lectura nueva: comparte firma y guarda con `_devs_vivos`.
            self._corriendo = sum(1 for p in pedidos
                                  if p.get("estado") == "corriendo")
            for p in pedidos:
                if p.get("estado") not in ("encolado", "corriendo"):
                    continue
                ts = p.get("encolado_ts")
                if isinstance(ts, (int, float)) and self.ahora_ts - ts > tope_s:
                    varados.append({"id": p.get("id"), "ticket": p.get("ticket"),
                                    "minutos": round((self.ahora_ts - ts) / 60, 1)})
            self._varados = varados
        self._atascos = {"buzones": buzones, "lineas_quietas": quietas,
                         "pedidos_varados": self._varados}
    # --- foto ---
    def ultima_carga(self) -> dict:
        """Historia: la fila más nueva, con su hora; nunca la carga de ahora."""
        if self._ultima_carga is None:
            return {"cubierto": False, "registro": "carga"}
        t, ev = self._ultima_carga
        fila = {clave: valor for clave, valor in ev.items()
                if clave not in ("fuente", "t")}
        fila["t"] = t
        fila["hora"] = datetime.datetime.fromtimestamp(
            t, self.ahora.tzinfo).strftime("%H:%M")
        fila["es_actual"] = False
        fila["cubierto"] = True
        fila["registro"] = None
        return fila
    def relojes(self) -> list[dict]:
        """Tabla RELOJES sobre los eventos ya drenados de costo-fondo.

        La lista la dan `umbrales.RELOJES` (más `pulso`), no las filas: un
        reloj sin corridas en 1 h se muestra, nunca se oculta.
        """
        ahora, desde, hoy = self.ahora_ts, self.un_hora_ts, self.hoy_ts
        por_tarea: dict[str, list] = {}
        for t, ev in self._costo_eventos:
            por_tarea.setdefault(str(ev.get("tarea") or ""), []).append((t, ev))
        cpu_resto = sum(_num(ev.get("cpu_ms")) or 0 for t, ev in self._costo_eventos
                        if desde <= t <= ahora and ev.get("tarea") != PULSO_RELOJ)
        salida = []
        for clave in (*umbrales.RELOJES, PULSO_RELOJ):
            tarea = (PULSO_RELOJ if clave == PULSO_RELOJ
                     else umbrales.TAREA_DE_RELOJ.get(clave))
            evs = por_tarea.get(tarea, [])
            uno = [(t, ev) for t, ev in evs if desde <= t <= ahora]
            de_hoy = [(t, ev) for t, ev in evs if hoy <= t <= ahora]
            ultima = max((t for t, _ in evs), default=None)
            periodo = None if clave == PULSO_RELOJ else umbrales.POR_DEFECTO[clave]
            atraso = (None if ultima is None or periodo is None
                      else ahora - ultima - periodo)
            razon = None if atraso is None else atraso / periodo
            cpu_1h = sum(_num(ev.get("cpu_ms")) or 0 for _, ev in uno)
            cpu_hoy = sum(_num(ev.get("cpu_ms")) or 0 for _, ev in de_hoy)
            fraccion = cpu_1h / cpu_resto if clave == PULSO_RELOJ and cpu_resto else None
            excedido = (fraccion is not None
                        and fraccion > umbrales.pulso_tope_fraccion)
            durs = [float(ev.get("duracion_ms", 0) or 0) for _, ev in uno]
            nivel = "malo" if excedido else umbrales.nivel("atraso", razon)
            omitidas = (sum(costo_fondo._n(ev) for _, ev in uno
                            if str(ev.get("resultado", "")).startswith("omitido")) if uno else None)
            salida.append({
                "reloj": PULSO_RELOJ if clave == PULSO_RELOJ else clave.removesuffix("_intervalo_s"),
                "clave": clave, "tarea": tarea, "cada": periodo,
                "ultima": ultima, "atraso": atraso, "nivel": nivel,
                "corridas": sum(costo_fondo._n(ev) for _, ev in uno) if uno else None,
                "p50": _p50(durs), "p90": _p90(durs), "omitidas": omitidas,
                "cpu_ms": round(cpu_hoy, 3), "fraccion": fraccion, "excedido": excedido})
        return salida
    def foto(self) -> dict:
        memo = estado_mod.MemoLectura(self.gestion)  # memo de ESTE refresco, a mano
        self._actualizar_estado(memo)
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
        self._derivar(memo)
        carga = self._carga(memo)   # única evaluación de lanzables por pasada
        if self._sesiones:
            self._sesiones_roles = pulso_roles.sesiones(
                self.gestion, self.ahora_ts, listos=0,
                mensajes={nombre: msgs for nombre, (_, msgs) in self._buzones.items()}, lector=memo)
        cob = self._cobertura_final()
        return {
            "esquema": 1,
            "t": self.ahora_ts,
            "ventanas": {
                "1h": self._ventana(self.un_hora_ts, self.ahora_ts, cob),
                "hoy": self._ventana(self.hoy_ts, self.ahora_ts, cob),
            },
            "ahora": {"carga": carga, "atascos": self._atascos},
            "cobertura": cob,
        }
    def sesiones_roles(self) -> dict:
        """Estado PO/PM del muestreo: el panel pinta, nunca consulta el puerto."""
        return self._sesiones_roles if self._sesiones_roles is not None else pulso_roles.VACIO

    def tokens(self) -> dict:
        """Tokens de devs (metricas) y de PO/PM (tokens.jsonl), sin abrir archivos."""
        devs, roles, V = {}, {}, ("1h", "hoy", "mes", "anterior")
        # Mes y mes anterior usan LAS MISMAS muestras y la MISMA tarifa que «hoy».
        for v, desde, hasta in (("1h", self.un_hora_ts, self.ahora_ts),
                                ("hoy", self.hoy_ts, self.ahora_ts),
                                ("mes", self.inicio_mes_ts, self.ahora_ts),
                                ("anterior", self.inicio_anterior_ts, self.inicio_mes_ts)):
            ses = self.series["metricas"].vals("token_sesion", desde, hasta)
            if v in ("1h", "hoy"):
                devs[v] = _resumen_tokens([f[1:4] for f in ses])
                devs[v]["por_modelo"] = {}
            for f in ses:
                m = str(f[0]) if f[0] else "—"
                if v in ("1h", "hoy"):
                    devs[v]["por_modelo"].setdefault(m, []).append(f[1:4])
                roles.setdefault(("dev", m, None, f[5]), {x: [] for x in V})[v].append(f[1:4])
            evs = self._tokens_eventos if v in ("1h", "hoy") else self._tokens_mes_eventos
            for t, ev in evs:
                if not desde <= t <= hasta:
                    continue
                rol, modelo = ev.get("rol") or "pm", ev.get("modelo")
                if not modelo and str(rol).startswith("pm"):
                    sid = ev.get("sesion")
                    modelo = self._modelos_pm.get(sid) if isinstance(sid, str) else None
                clave = (rol, modelo, ev.get("buzon"), ev.get("harness"))
                roles.setdefault(clave, {x: [] for x in V})[v].append(observa_devs.tokens_en_ventana(ev, desde, hasta, self.ahora.tzinfo))
        for m in devs["hoy"]["por_modelo"]:
            devs["1h"]["por_modelo"].setdefault(m, [])
        for v in ("1h", "hoy"):
            devs[v]["por_modelo"] = {m: _resumen_tokens(x) for m, x in devs[v]["por_modelo"].items()}
        filas = []
        for (rol, modelo, buzon, harness), vs in sorted(roles.items(), key=lambda p: (str(p[0][0]), str(p[0][2]))):
            u, h, m, a = (_resumen_tokens(vs[x]) for x in V)
            tarifa = _tarifa(self.precios, modelo)
            c = lambda r: (r["total"] or 0) if tarifa is None else 0  # sin modelo/precio: CIEGO
            filas.append({"rol": rol, "buzon": buzon, "harness": harness, "modelo": modelo,
                "n": h["n"] or u["n"],
                "1h": {"tokens": u["total"], "cache_pct": u["cache_pct"], "costo_usd": _costo(u, tarifa)},
                "hoy": {"tokens": h["total"], "cache_pct": h["cache_pct"], "costo_usd": _costo(h, tarifa)},
                "mes": {"tokens": m["total"], "cache_pct": m["cache_pct"], "costo_usd": _costo(m, tarifa), "ciego_tokens": c(m)},
                "anterior": {"tokens": a["total"], "costo_usd": _costo(a, tarifa), "ciego_tokens": c(a)},
                "ciego": u["total"] is None and h["total"] is None})
        cob = self._tokens_cobertura
        desde = cob["desde"]
        return {"devs": devs, "roles": filas,
                "mes": {"parcial": desde is None or desde > self.inicio_mes_ts,
                        "anterior": {"parcial": desde is None or desde > self.inicio_anterior_ts}},
                "cobertura": {"tokens": {"ciego": bool(cob["ausente"] or desde is None), "registro": "tokens"}}}
    def lineas(self) -> dict:
        """LÍNEAS por PM: lanz, relanz, merges y tokens, sobre lo ya drenado."""
        ahora, lanz, pms = self.ahora_ts, {}, set()
        for e in self._lanzamientos.values():
            t = registros.epoch(e.get("ts") or e.get("created"))
            if t is not None: lanz[id(e)] = (t, e)
        pms.update(e["pm"] for t, e in lanz.values() if e.get("pm"))
        pms.update(d["pm"] for d in self._por_lanzar if d.get("pm"))
        pms.update(pm for _, _, _, pm, _ in self._abiertas if pm)
        pms.update(ev["buzon"] for _, ev in self._tokens_eventos if ev.get("buzon"))
        pms.update(v[4] for v in self.series["metricas"].vals("token_sesion", ahora - 86400, ahora) if v[4])
        por_ticket = {e["ticket"]: e["pm"] for t, e in sorted(lanz.values(), key=lambda p: p[0])
                      if e.get("ticket") and e.get("pm")}
        cob = self._tokens_cobertura
        out = {"cobertura": {"tokens": {"ciego": bool(cob["ausente"] or cob["desde"] is None),
                                        "registro": "tokens"}}}
        for ventana, desde in (("1h", self.un_hora_ts), ("hoy", self.hoy_ts)):
            filas = []
            for pm in sorted(pms, key=str):
                propios = [(t, e) for t, e in lanz.values() if desde <= t <= ahora and e.get("pm") == pm]
                relanz = sum(1 for t, e in propios if isinstance(e.get("retry"), int)
                             and not isinstance(e.get("retry"), bool) and e["retry"] > 0)
                ses = [v[1:4] for v in self.series["metricas"].vals("token_sesion", desde, ahora) if v[4] == pm]
                tok_d = _resumen_tokens(ses)["total"]
                mues = [observa_devs.tokens_en_ventana(ev, desde, ahora, self.ahora.tzinfo)
                        for t, ev in self._tokens_eventos if desde <= t <= ahora and ev.get("buzon") == pm]
                tok_p = _resumen_tokens([m for m in mues if m])["total"]
                merges = sum(1 for t, ev in self._gate_eventos if desde <= t <= ahora
                             and ev.get("etapa") == "mergear-total" and ev.get("resultado") == "ok"
                             and (por_ticket.get(ev.get("ticket")) or ev.get("pm")) == pm)
                despi = self.series["wakes"].ultimo_t("buzon:" + str(pm), desde, ahora)
                harness = next((str(ev.get("harness")) for t, ev in self._tokens_eventos
                                if ev.get("buzon") == pm and ev.get("harness")), None)
                filas.append({"pm": pm, "harness": harness,
                              "desp": ahora - despi if despi is not None else None,
                              "lanz": len(propios), "relanz": relanz, "merges": merges,
                              "tok_devs": tok_d, "tok_pm": tok_p,
                              "tok_por_merge": round(tok_d / merges) if tok_d is not None and merges else None})
            out[ventana] = filas
        return out
    def razones(self, foto):
        """Razones de GATE y FONDO sobre la foto; sin cola hoy, no hay bloque."""
        hoy = [p for p in self._pedidos if (f := registros.epoch(p.get("fin")))
               and self.hoy_ts <= f <= self.ahora_ts]
        if not hoy:
            return None
        out = {}
        for v in ("1h", "hoy"):
            g = foto["ventanas"][v]["gate"]
            corr, ped = g["completa"] + g["incremental"], 0
            ped = corr + g["cache"]
            out[v] = {"rojas": (g["rojos"], corr,
                                round(g["rojos"] / corr * 100) if corr else None),
                      "cache": (g["cache"], ped,
                                round(g["cache"] / ped * 100) if ped else None)}
        largas = [(registros.epoch(p["fin"]) - registros.epoch(p["inicio_ts"]),
                   p.get("ticket") or p.get("id")) for p in hoy
                  if registros.epoch(p.get("inicio_ts"))]
        out["larga"] = max(largas) if largas else None
        cpu = foto["ventanas"]["1h"]["fondo"]["cpu"]
        mayor = max(cpu["por_tarea"].items(), key=lambda kv: kv[1], default=None)
        out["cpu"] = None if not cpu["cubierto"] or not cpu["total"] else (
            round(cpu["total"] / 36000), mayor[0] if mayor else None,
            round(mayor[1] / cpu["total"] * 100) if mayor else None)
        return out
    def en_curso(self) -> list[dict]:
        """Una fila por pedido abierto, en urgencia; sin sello, `—` en `hace`."""
        ahora = self.ahora_ts
        filas: list[dict] = []
        claves: set[tuple] = set()
        def alta(ticket, pr, pm, fase, sello, nota=None, minutos=None):
            if (ticket is not None and ("ticket", ticket) in claves
                    or pr is not None and ("pr", pr) in claves):
                return
            if ticket is not None or pr is not None:
                claves.add(("pr", pr) if pr is not None else ("ticket", ticket))
            t = registros.epoch(sello) if sello is not None else None
            if minutos is None and t is not None:
                minutos = round((ahora - t) / 60, 1)
            filas.append({"ticket": ticket, "pr": pr, "pm": pm,
                          "etapa": fase, "minutos": minutos, "nota": nota})

        por_pr = {}
        for _, _, recibo, pm, ticket in self._abiertas:
            if recibo.get("pr") is not None:
                por_pr[recibo["pr"]] = (ticket, pm)
        # El último pedido de registro manda: en error, la PR está devuelta.
        errores = {}
        for p in self._pedidos:
            pr = p.get("pr")
            if p.get("tipo") != "registro" or pr is None:
                continue
            if p.get("estado") in ("error", "rojo", "rojo-base", "tope"):
                anterior = errores.get(pr)
                if anterior is None or (p.get("encolado_ts") or 0) >= \
                        (anterior.get("encolado_ts") or 0):
                    errores[pr] = p
        for pr, p in errores.items():
            ticket, pm = por_pr.get(pr, (p.get("ticket"), p.get("quien")))
            alta(ticket, pr, pm, "devuelta",
                 p.get("fin") or p.get("encolado_ts"),
                 p.get("detalle") or p.get("motivo"))
        for p in self._pedidos:
            estado = p.get("estado")
            if estado == "encolado":
                fase, sello = "gate cola", p.get("encolado_ts")
            elif estado == "corriendo":
                fase, sello = "gate corre", p.get("inicio_ts") or p.get("inicio")
            else:
                continue
            alta(p.get("ticket"), p.get("pr"), p.get("quien"), fase,
                 sello, p.get("tipo"))
        for id_, _, recibo, pm, ticket in self._abiertas:
            pr = recibo.get("pr")
            if pr is not None and pr in errores:
                continue
            lanz = self._lanzamientos.get(id_) or {}
            sello = lanz.get("ts") or lanz.get("created") or recibo.get("fecha")
            if pr is not None:
                aprobadas = [t for t, ev in self._aprobaciones
                             if ev.get("pr") == pr]
                if aprobadas:
                    sello = max(aprobadas)
                alta(ticket, pr, pm, "revisión", sello)
            else:
                alta(ticket, None, pm, "dev", sello)
        for t, ev in sorted(self._aprobaciones, key=lambda x: x[0]):
            pr = ev.get("pr")
            if pr is not None:
                alta(None, pr, ev.get("por"), "revisión", t)
        for datos in self._por_lanzar:
            alta(datos.get("ticket"), None, datos.get("pm"), "por lanzar",
                 datos.get("created") or datos.get("ts"))
        for b in self._atascos["buzones"]:
            alta(None, None, b["buzon"], "buzón", None,
                 f"{b['sin_leer']} sin leer", b["minutos"])
        for q in self._atascos["lineas_quietas"]:
            alta(None, None, q["linea"], "línea", None, None, q["minutos"])
        orden = {f: i for i, f in enumerate(ETAPAS_EN_CURSO)}
        filas.sort(key=lambda r: (orden.get(r["etapa"], 99),
                                  -(r["minutos"] or 0)))
        return filas
    def _ayer_ventana(self):
        d = self.hoy_ts - 86400
        return d, d + self.ahora_ts - self.hoy_ts
    def _ciclo_ventana(self, desde, hasta):
        merges = [(e.get("pr"), e.get("ticket"), registros.epoch(e.get("inicio")))
                  for t, e in self._gate_eventos
                  if desde <= t <= hasta and e.get("etapa") == "mergear-total"
                  and e.get("resultado") == "ok" and e.get("pr") is not None]
        lanz, verde, aprob = {}, {}, {}
        for e in self._lanzamientos.values():
            t, k = registros.epoch(e.get("ts") or e.get("created")), e.get("ticket")
            if k and t: lanz[k] = min(t, lanz.get(k, t))
        for p in self._pedidos:
            fin = registros.epoch(p.get("fin"))
            if p.get("tipo") == "entrega" and p.get("estado") == "ok" and fin:
                for k in (p.get("pr"), p.get("ticket")):
                    if k: verde[k] = fin
        for t, e in self._aprobaciones:
            if e.get("pr"): aprob[e["pr"]] = min(t, aprob.get(e["pr"], t))
        tramos = {c: [] for c in TRAMOS_CICLO}
        for pr, tk, main in merges:
            a, v, b = lanz.get(tk), verde.get(pr) or verde.get(tk), aprob.get(pr)
            if not all((a, v, b, main)) or not a <= v <= b <= main: continue
            for c, d in (("lanzar_entrega", v - a), ("entrega_aprobada", b - v),
                         ("aprobada_main", main - b), ("total", main - a)):
                tramos[c].append(d)
        return {"n": len(tramos["total"]),
                **{c: _p50_n(v) for c, v in tramos.items()}}
    def ciclo(self):
        desde, hasta = self._ayer_ventana()
        por_hora = [0] * (self.ahora.hour + 1)
        for t, e in self._gate_eventos:
            if (self.hoy_ts <= t <= self.ahora_ts and e.get("etapa") == "mergear-total"
                    and e.get("resultado") == "ok"):
                i = int((t - self.hoy_ts) // 3600)
                if 0 <= i < len(por_hora): por_hora[i] += 1
        return {"hoy": self._ciclo_ventana(self.hoy_ts, self.ahora_ts),
                "ayer": self._ciclo_ventana(desde, hasta), "merges_por_hora": por_hora}
    def ayer_a_esta_hora(self):
        desde, hasta = self._ayer_ventana()
        g = self.series["gates"]
        esp = g.vals("espera", desde, hasta)
        return {"desde": desde, "hasta": hasta, "merges": self._merges(desde, hasta),
                "entregas": sum(1 for _ in g.vals("entregas", desde, hasta)),
                "rojos": sum(1 for _ in g.vals("rojos", desde, hasta)),
                "espera": {"p50": _p50(esp), "p90": _p90(esp)}}
    def _cobertura_final(self) -> dict:
        out = {}
        for fuente in self.FUENTES:
            c = dict(self.cobertura[fuente])
            c["ciego"] = bool(c["ausente"] or c["desde"] is None)
            c["cubre_hoy"] = bool(not c["ciego"] and c["desde"] <= self.hoy_ts)
            c["motivo"] = (f"falta registro: {fuente}" if c["ciego"] else
                           (None if c["cubre_hoy"] else
                            f"retención no cubre hoy (desde {c['desde']})"))
            c["registro"] = fuente if c["ciego"] or not c["cubre_hoy"] else None
            out[fuente] = c
        return out
    def _cubre(self, cob: dict, fuente: str, desde: float) -> bool:
        c = cob[fuente]
        return bool(not c["ciego"] and c["desde"] <= desde)
    def _merges(self, desde: float, hasta: float) -> int:
        """PRs mergeados en la ventana: git con repo, registro local sin él."""
        if self.repo:
            return len(_merges_de_main(self.repo, desde, hasta, self._git))
        return len(set(self.series["gates"].vals("merge_ok", desde, hasta)))
    def _ventana(self, desde: float, hasta: float, cob: dict) -> dict:
        g, m, f, w = (self.series[x] for x in
                      ("gates", "metricas", "costo-fondo", "wakes"))
        primera = [ok for t, ok in self._primera.values() if desde <= t <= hasta]
        arboles: dict[str, dict] = {}
        for tree, rojo, verde in g.vals("gate_tree", desde, hasta):
            d = arboles.setdefault(str(tree), {"rojo": False, "verde": False})
            d["rojo"] = d["rojo"] or rojo
            d["verde"] = d["verde"] or verde
        espera, duracion = g.vals("espera", desde, hasta), g.vals("duracion", desde, hasta)
        modelos: dict[str, int] = {}
        for clave, vals in m.crudos.items():
            if clave.startswith("modelo:"):
                n = sum(1 for t, _ in vals if desde <= t <= hasta)
                if n:
                    modelos[clave[len("modelo:"):]] = n
        por_buzon: dict[str, int] = {}
        for clave, vals in w.crudos.items():
            if clave.startswith("buzon:"):
                n = sum(1 for t, _ in vals if desde <= t <= hasta)
                if n:
                    por_buzon[clave[len("buzon:"):]] = n
        cubre_cpu = self._cubre(cob, "costo-fondo", desde)
        cubre_wakes = self._cubre(cob, "wakes", desde)
        cubre_ticks = self._cubre(cob, "ticks", desde)
        cpu = {k[len("cpu:"):]: round(f.suma(k, desde, hasta), 3)
               for k in f.crudos if k.startswith("cpu:")}
        return {
            "flujo": {
                "entregas": sum(1 for _ in g.vals("entregas", desde, hasta)), "merges": self._merges(desde, hasta),
                "devoluciones": {"total": sum(1 for _ in g.vals("devoluciones", desde, hasta)),
                                 "por_causa": {c: sum(1 for _ in g.vals("devol:" + c, desde, hasta)) for c in CAUSAS}},
                "primera_pasada": {"n": len(primera), "ok": sum(primera),
                                   "tasa": round(sum(primera) / len(primera), 3) if primera else None}},
            "gate": {
                "espera": {"p50": _p50(espera), "p90": _p90(espera)},
                "duracion": {"p50": _p50(duracion), "p90": _p90(duracion)},
                "rojos": sum(1 for _ in g.vals("rojos", desde, hasta)), "flaky": sum(1 for d in arboles.values() if d["rojo"] and d["verde"]),
                "incremental": sum(1 for _ in g.vals("gate:incremental", desde, hasta)),
                "completa": sum(1 for _ in g.vals("gate:completa", desde, hasta)),
                "cache": sum(1 for _ in g.vals("gate:cache", desde, hasta))},
            "fondo": {
                "despertares": {"total": sum(1 for _ in w.vals("despertares", desde, hasta)) if cubre_wakes else None,
                                "por_buzon": por_buzon if cubre_wakes else {},
                                "cubierto": cubre_wakes, "registro": None if cubre_wakes else "wakes"},
                "ticks_omitidos": {"total": sum(1 for _ in self.series["ticks"].vals("ticks", desde, hasta)) if cubre_ticks else None,
                                   "cubierto": cubre_ticks, "registro": None if cubre_ticks else "ticks"},
                "cpu": {"total": round(sum(cpu.values()), 3) if cubre_cpu else None,
                        "por_tarea": cpu if cubre_cpu else {}, "cubierto": cubre_cpu,
                        "registro": None if cubre_cpu else "costo-fondo"}},
            "devs": {"sesiones": sum(1 for _ in m.vals("sesion", desde, hasta)),
                "duracion": {"p50": _p50(m.vals("sesion_dur", desde, hasta)),
                             "p90": _p90(m.vals("sesion_dur", desde, hasta))},
                "modelos": modelos}}

    def revisor_ab(self) -> dict:
        """A/B del revisor (REVISOR-UNA-VUELTA), solo lectura sobre lo ya drenado.

        Por grupo (`revisor` / `hoy`): tokens de quien decide por PR mergeada más
        los tokens del revisor, devoluciones, rojos del gate tras una firma y
        tiempo desde la entrega hasta la firma. El grupo viene del recibo, no se
        recalcula aquí, para que las dos ramas se midan con el mismo corte.
        """
        from core.records import launch_records

        def fila():
            return {"pedidos": 0, "merges": 0, "tokens_decide": 0, "tokens_revisor": 0,
                    "devoluciones": 0, "rojos_tras_firma": 0, "tiempo_firma_p50": None}

        entradas = {e.get("id"): e for e in launch_records(self.gestion)}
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
        tokens: dict[str, dict] = {}
        for _t, ev in self._tokens_eventos:
            buzon = ev.get("buzon")
            if not buzon:
                continue
            vals = _tokens_de_fila(ev.get("tokens")) or (0, 0, 0)
            d = tokens.setdefault(buzon, {"decide": 0, "revisor": 0})
            clave = "revisor" if str(buzon).startswith("revisor-") else "decide"
            d[clave] += sum(vals)
        grupos: dict[str, dict] = {}
        for id_rev, entrada in entradas.items():
            if entrada.get("rol") != "revisor":
                continue
            g = entrada.get("grupo") or anotados.get(entrada.get("ticket") or "") or "revisor"
            filas = grupos.setdefault(g, fila())
            filas["pedidos"] += 1
            filas["tokens_revisor"] += tokens.get(
                entrada.get("buzon") or "", {}).get("revisor", 0)
        firmados: dict[str, tuple[float, str]] = {}
        for pid, datos in recibos.items():
            g = anotados.get(datos.get("ticket") or pid)
            if not g:
                continue
            filas = grupos.setdefault(g, fila())
            if datos.get("pr") or datos.get("pr_head"):
                filas["merges"] += 1
            if datos.get("veredicto") == "devuelvo" or datos.get("status") == "returned":
                filas["devoluciones"] += 1
            if datos.get("firma_ts") and datos.get("entrega_ts"):
                firmados[pid] = (datos["firma_ts"] - datos["entrega_ts"], g)
            decide = datos.get("pm") or datos.get("firma_buzon")
            if decide:
                filas["tokens_decide"] += tokens.get(decide, {}).get("decide", 0)
        for pid, (delta, g) in firmados.items():
            if g in grupos:
                grupos[g].setdefault("_tiempos", []).append(delta)
        rojos = {str(ev.get("ticket") or ev.get("pr")) for t, ev in self._gate_eventos
                 if ev.get("etapa") == "mergear-total" and _es_rojo_real(ev)}
        for pid, datos in recibos.items():
            g, pr = datos.get("grupo"), str(datos.get("pr") or "")
            if g in grupos and (pid in rojos or pr in rojos):
                grupos[g]["rojos_tras_firma"] += 1
        for g, filas in grupos.items():
            tiempos = filas.pop("_tiempos", [])
            filas["tiempo_firma_p50"] = _p50(tiempos) if tiempos else None
        return grupos

    def _carga(self, lector=None) -> dict:
        # `devs` del cupo vivo; `suites`/`carga_1m` del evento con su hora; `suites_cola` y `gates` de la cola leída.
        devs = self._devs_vivos
        encol = [p for p in self._pedidos if p.get("estado") == "encolado"]
        edades = [max(0.0, (self.ahora_ts - p["encolado_ts"]) / 60) for p in encol if isinstance(p.get("encolado_ts"), (int, float))]
        gates = {"corriendo": self._corriendo, "encolados": len(encol), "ciego": self._gates_ciego, "antiguo_min": round(max(edades), 1) if edades else None, "vivos": [{"id": p.get("id"), "estado": p.get("estado"), "tipo": p.get("tipo"), "ticket": p.get("ticket"), "pr": p.get("pr"), "min": round(max(0.0, (self.ahora_ts - ts) / 60), 1) if isinstance((ts := p.get("inicio_ts") if p.get("estado") == "corriendo" else p.get("encolado_ts")), (int, float)) else None} for p in self._pedidos if p.get("estado") in ("encolado", "corriendo")]}
        if self._ultima_carga is None:
            return {"devs": devs, "suites": None, "suites_cola": self._corriendo, "carga_1m": None, "cubierto": False, "registro": "carga", "gates": gates}
        t, ev = self._ultima_carga
        return {"devs": devs, "suites": _num(ev.get("suites")), "suites_cola": self._corriendo, "carga_1m": _num(ev.get("carga_1m")),
                "hora": datetime.datetime.fromtimestamp(t, self.ahora.tzinfo).strftime("%H:%M"), "cubierto": True, "registro": None, "gates": gates}

def factor_de_tope(foto: dict) -> int:
    """El intervalo siguiente se duplica mientras PULSO esté sobre el tope."""
    return 2 if any(r.get("excedido") for r in foto.get("relojes", ())) else 1

def anotar_pintada(gestion: str, t0_ms) -> None:
    """Cada pintada escribe su costo con el mismo escritor del fondo."""
    costo_fondo.anotar(PULSO_RELOJ, gestion, t0_ms, "hizo")

def foto(gestion: str, ahora=None, abrir=None, estado: Pulso | None = None,
         repo: str | None = None, git=None) -> dict:
    """Foto única. Con `estado` reutiliza cursores (la vista llama a `Pulso`)."""
    pulso = estado or Pulso(gestion, ahora=ahora, abrir=abrir, repo=repo, git=git)
    return pulso.foto()


def revisor_ab(gestion: str, estado: Pulso | None = None, **kwargs) -> dict:
    """Medición A/B del revisor, sin cambiar el esquema de `foto()` ni escribir.

    Con un `Pulso` ya drenado reutiliza sus cursores; si no, drena una foto
    completa y devuelve solo las cuatro cifras por grupo del ticket.
    """
    pulso = estado or Pulso(gestion, **kwargs)
    if estado is None:
        pulso.foto()
    return pulso.revisor_ab()
