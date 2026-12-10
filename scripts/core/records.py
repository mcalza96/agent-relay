#!/usr/bin/env python3
"""Punto único de lectura de los registros de la gestión (PULSO, núcleo).

Un solo lugar declara la ruta, el formato, el sello de tiempo y la retención
de cada registro; `leer` y `Cursor` son los únicos lectores. Una línea rota se
cuenta en `rotas` y no vacía el resto (el bug de producción de
`costo_fondo.resumir`), y zombis/vigilante se leen desde `inbox/` como los
escriben los productores (el bug de la fila 8 de `observa`).

Sin adaptadores, sin proyecto y sin escritura: solo stdlib y solo lectura.
"""
from __future__ import annotations

import datetime
import functools
import glob
import json
import math
import os
import re
from pathlib import Path
from typing import NamedTuple

from core.paths import QUEUE_DIRNAME, eventos_db as _ruta_eventos_db, REPO as _REPO

# CORTE-CAPAS-BOARD R8: la ventana de duraciones y los congelamientos viven en
# core.lecturas (capa 0). Se reexportan con el mismo nombre: una sola definición,
# sin copias y sin cambio de comportamiento para ningún llamador.
from core.lecturas import (
    DURACIONES, VENTANA_TEST, _ventana_por_id, indices_ventana_duraciones,
    _CONGELA_RE, _CONGELA_PARA_RE, _CONGELA_DUENO_RE, _CONGELA_ESTADO_RE,
    congelamientos, congelado, firma_recibos,
)

# CORTE-CAPAS-MAILBOX: la cola y sus lectores bajan a capa 0. `dw.nucleo` y el
# buzón importan de aquí; una sola definición, sin copia.
LANZAR_DIR = QUEUE_DIRNAME
_NOMBRE_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")

SES = ".sesiones"
INBOX = "inbox"
FIRMA = 64        # bytes de la cola que se recuerdan como firma del ancla
BLOQUE = 65536    # tamaño de bloque para reanclar desde el final


class Especificacion(NamedTuple):
    ruta: str         # relativa a la gestión
    formato: str      # "jsonl" o "linea"
    sello: str        # campo del sello en jsonl ("" = se saca del texto)
    retencion: str    # "append" | "recorte" | "estado"


# Catálogo: cada registro se nombra y se ubica UNA sola vez.
REGISTROS = {
    "gates":         Especificacion(f"{SES}/gates.jsonl", "jsonl", "inicio", "append"),
    "gate-cola":     Especificacion(f"{SES}/gate-cola.jsonl", "jsonl", "encolado_ts", "append"),
    "metricas":      Especificacion(f"{SES}/metricas.jsonl", "jsonl", "fin", "append"),
    # PULSO-TOKENS: muestras de PO/PM (diferencia contra la muestra anterior).
    "tokens":        Especificacion(f"{SES}/tokens.jsonl", "jsonl", "ts", "append"),
    "costo-fondo":   Especificacion(f"{SES}/costo-fondo.jsonl", "jsonl", "inicio_s", "recorte"),
    "carga":         Especificacion(f"{SES}/carga.jsonl", "jsonl", "ts", "recorte"),
    "reap":          Especificacion(f"{SES}/reap.jsonl", "jsonl", "ts", "append"),
    "aprobaciones":  Especificacion(f"{SES}/aprobaciones.jsonl", "jsonl", "fecha", "append"),
    "wakes":         Especificacion(f"{INBOX}/.wakes.log", "linea", "", "recorte"),
    "ticks":         Especificacion(f"{INBOX}/{LANZAR_DIR}/tick.log", "linea", "", "recorte"),
    "bloqueos":      Especificacion(f"{INBOX}/.bloqueos.log", "linea", "", "append"),
    "wake-bloqueos": Especificacion(f"{INBOX}/.wake-bloqueos.log", "linea", "", "append"),
    "zombis":        Especificacion(f"{INBOX}/.zombis-pty.log", "linea", "", "append"),
    "vigilante":     Especificacion(f"{INBOX}/.vigilante-turnos.log", "linea", "", "append"),
}


class Lectura(NamedTuple):
    eventos: list[dict]
    rotas: int
    ausente: bool = False


def _catalogo(nombre: str) -> str:
    """Nombre del catálogo, también para quien pasa el archivo legacy.

    `firmas._filas_jsonl` es hoy un alias de una línea y sus llamadores de
    `dream` siguen pasando `"metricas.jsonl"` / `"gates.jsonl"`. El punto
    único absorbe esa forma para no tocar sitios fuera de Files.
    """
    if nombre in REGISTROS:
        return nombre
    for clave, esp in REGISTROS.items():
        if esp.ruta == nombre or esp.ruta.endswith("/" + nombre):
            return clave
    raise KeyError(nombre)


def ruta(gestion: str, nombre: str) -> str:
    """Ruta absoluta del registro `nombre` bajo `gestion`."""
    return os.path.join(gestion, *REGISTROS[_catalogo(nombre)].ruta.split("/"))


def gestion_de(root: str) -> str:
    """`<gestion>/inbox` -> `<gestion>`; cualquier otra raíz se devuelve tal cual."""
    base = os.path.abspath(root)
    return os.path.dirname(base) if os.path.basename(base) == INBOX else base


# --- CORTE-CAPAS-MAILBOX: lectores de la cola y de los recibos (capa 0) -------

def _id(value: str) -> str:
    if not _NOMBRE_ID.fullmatch(value):
        raise ValueError("id de pedido inválido")
    return value


def _line_path(root: str, name: str) -> Path:
    return Path(root) / ".lineas" / f"{_id(name)}.json"


def line(root: str, name: str) -> dict:
    """Rama de integración de un PM (pm/<línea>): sus devs parten de ella y sale en un solo PR."""
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe; ábrela con dev_worktree.py linea abrir")
    return json.loads(path.read_text())


def launch_records(root: str) -> list[dict]:
    """Único lector del log de la cola de lanzamientos: la línea rota se salta."""
    path = Path(gestion_de(root)) / INBOX / LANZAR_DIR / "log"
    out: list[dict] = []
    try:
        lineas = path.read_text(encoding="utf-8").splitlines()
    except (OSError, UnicodeError):
        return out
    for linea_texto in lineas:
        if not linea_texto.strip():
            continue
        try:
            entrada = json.loads(linea_texto)
        except ValueError:
            continue
        if isinstance(entrada, dict):
            out.append(entrada)
    return out


def historial_lanzamientos(root: str) -> list[dict]:
    """Historial completo de lanzamientos: log vivo + archivo, sin duplicados.

    `launch_records` sigue vivo-solo para quien busca vivos; quien necesita el
    historial (métricas, panel de ayer) entra por aquí: une el vivo, el archivo
    mensual nuevo (`archivo/log-AAAA-MM`, sin respaldos) y el legacy de la poda
    de recibos (`archivo/*/log`), deduplicando por id (el vivo manda). Las
    líneas rotas se saltan y las entradas sin id se conservan tal cual.
    """
    vistos: dict = {}
    orden: list = []
    for entrada in launch_records(root):
        pid = entrada.get("id")
        if pid is None:
            orden.append(entrada)
        elif pid not in vistos:
            vistos[pid] = entrada
            orden.append(entrada)
    base = Path(gestion_de(root)) / INBOX / LANZAR_DIR / "archivo"
    rutas = sorted(base.glob("log-*")) + sorted(base.glob("*/log"))
    for path in rutas:
        if path.name.startswith("log-respaldo-") or not path.is_file():
            continue
        try:
            lineas = path.read_text(encoding="utf-8").splitlines()
        except (OSError, UnicodeError):
            continue
        for linea_texto in lineas:
            if not linea_texto.strip():
                continue
            try:
                entrada = json.loads(linea_texto)
            except ValueError:
                continue
            if not isinstance(entrada, dict):
                continue
            pid = entrada.get("id")
            if pid is None:
                orden.append(entrada)
            elif pid not in vistos:
                vistos[pid] = entrada
                orden.append(entrada)
    return orden


SIN_ENTREGA = frozenset({"descartado", "superseded", "dropped"})
FINAL = SIN_ENTREGA | {"closed"}


# CORTE-CAPAS-MAILBOX: el registro de sesiones es un JSON de la gestión; el
# buzón lo lee sin importar la capa 2. `pm_sessions.registry` reexporta aquí.
REGISTRO_SESIONES = ".pm-sessions.json"


def sesiones(root: str) -> dict:
    try:
        return json.loads(Path(root, REGISTRO_SESIONES).read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {}


def pedidos_de_pr(root: str, pr: int) -> list:
    """Ids de las entregas `delivered` de la PR `pr`: SQL de `relay log` (RUST-67); sin base, los archivos."""
    try:
        from core import rust_puente as _puente  # perezoso: el puente es cliente, no capa 0
        if os.path.isfile(_ruta_eventos_db(root)):
            return list(_puente.llamar("log", {"op": "consultas.pedidos_de_pr",
                                               "inbox": root, "pr": pr})["ids"])
    except Exception:
        pass
    return [d.get("id") for _, d, _ in recibos(root)
            if d.get("pr") == pr and d.get("status") == "delivered"]


def recibos(root: str, ilegibles: list | None = None):
    """Único lector de los recibos de la cola: (id, datos, ruta) por recibo legible."""
    vivos = Path(root) / QUEUE_DIRNAME
    rutas = list(vivos.glob("*.delivery")) + list((vivos / "archivo").rglob("*.delivery"))
    for path in sorted(set(rutas)):
        try:
            datos = json.loads(path.read_text())
        except (OSError, ValueError):
            if ilegibles is not None:
                ilegibles.append(path)
            continue
        if isinstance(datos, dict):
            yield datos.get("id") or path.stem, datos, path
        elif ilegibles is not None:
            ilegibles.append(path)


@functools.lru_cache(maxsize=8192)
def _epoch_texto(texto: str) -> float | None:
    """Convierte un sello en texto; los registros repiten sellos (120k líneas,
    5,5k distintos en `.wakes.log`), así que la conversión se paga una vez."""
    if (len(texto) == 10 and texto[4] == "-" and texto[7] == "-"
            and texto.replace("-", "").isdigit()):
        return None
    try:
        return float(texto)
    except ValueError:
        pass
    dt = None
    try:
        dt = datetime.datetime.fromisoformat(texto.replace("Z", "+00:00"))
    except ValueError:
        partes = texto.split()
        if len(partes) >= 3:
            for fmt in ("%Y-%m-%d %H:%M %z", "%Y-%m-%d %H:%M:%S %z"):
                try:
                    dt = datetime.datetime.strptime(" ".join(partes[:3]), fmt)
                    break
                except ValueError:
                    continue
    if dt is None:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=datetime.timezone.utc)
    return dt.timestamp()


def epoch(valor) -> float | None:
    """Epoch UTC de un sello en las tres zonas que conviven en la gestión.

    Acepta `Z`, ISO con offset, local de tres tokens (`AAAA-MM-DD HH:MM -0300`)
    y epoch numérico (`inicio_s`). Naive se asume UTC. Una fecha suelta (sin
    hora) NO es sello: devuelve None para no confundir el primer token de
    `.wakes.log` con el instante completo. El texto se memoiza: mismo sello,
    mismo epoch, sin volver a parsearlo.
    """
    if isinstance(valor, bool) or valor is None:
        return None
    if isinstance(valor, (int, float)):
        return float(valor) if valor > 0 else None
    if not isinstance(valor, str) or not valor.strip():
        return None
    return _epoch_texto(valor.strip())


def sello_linea(linea: str) -> float | None:
    """Sello del primer token, o de los tres primeros (formato de wakes)."""
    partes = linea.split(None, 3)
    if not partes:
        return None
    t = epoch(partes[0])
    if t is not None:
        return t
    if len(partes) >= 3:
        return epoch(" ".join(partes[:3]))
    return None


def sello_fila(nombre: str, fila: dict) -> float | None:
    """Sello de una fila jsonl con el campo que el catálogo declara.

    `gate-cola` y `aprobaciones` no traen un campo `ts` literal: su sello es
    `encolado_ts` y `fecha` (:37 y :44). Lector y podador usan ESTA MISMA
    función para que la ventana del cursor y el mes del archivo no se
    contradigan. Las filas viejas de `metricas` se reconstruyen desde
    `inicio + duracion_s`, sin leer el registro completo.
    """
    esp = REGISTROS[_catalogo(nombre)]
    t = epoch(fila.get(esp.sello)) if esp.sello else None
    if t is None and esp.sello:
        inicio = epoch(fila.get("inicio"))
        dur = fila.get("duracion_s")
        if (inicio is not None and isinstance(dur, (int, float))
                and not isinstance(dur, bool)):
            t = inicio + dur
    return t


def sello_registro(nombre: str, linea: str) -> float | None:
    """Sello de una línea cruda del registro `nombre`, jsonl o de texto."""
    esp = REGISTROS[_catalogo(nombre)]
    if esp.formato == "jsonl":
        try:
            fila = json.loads(linea)
        except ValueError:
            return None
        return sello_fila(nombre, fila) if isinstance(fila, dict) else None
    return sello_linea(linea)


def mes(sello, ahora: datetime.datetime, path: str | None = None) -> str:
    """Mes del sello en la zona de `ahora`; sin sello, el mtime de `path`.

    El mes sale del sello de cada línea, que puede venir en UTC o en hora
    local; `path` es solo el respaldo de los recibos que no traen sello.
    """
    ep = epoch(sello)
    if ep is None and path is not None:
        ep = os.path.getmtime(path)
    if ep is None:
        ep = ahora.timestamp()
    return datetime.datetime.fromtimestamp(ep, ahora.tzinfo).strftime("%Y-%m")


def _evento(nombre: str, esp: Especificacion, linea: str):
    """(evento normalizado, rota) de una línea completa."""
    if esp.formato == "jsonl":
        try:
            fila = json.loads(linea)
        except ValueError:
            return None, True
        if not isinstance(fila, dict):
            return None, True
        evt = dict(fila)
        evt["t"] = sello_fila(nombre, fila)
        evt["fuente"] = nombre
        return evt, False
    return {"t": sello_linea(linea), "fuente": nombre, "texto": linea}, False


def _evt(nombre, esp, linea, cache):
    """Mismo evento para el barrido del ancla y `_procesar` dentro de un
    reanclaje: se paga una vez por línea, sin caché global ni copias."""
    if cache is None:
        return _evento(nombre, esp, linea)
    clave = (nombre, esp.formato, esp.sello, linea)
    val = cache.get(clave)
    if val is None:
        val = _evento(nombre, esp, linea)
        cache[clave] = val
    return val


def leer(gestion: str, nombre: str, abrir=None) -> Lectura:
    """Lectura completa: eventos normalizados y conteo de líneas rotas.

    La gestión sí debe existir (un typo no es «cero filas»). El registro
    ausente da `ausente=True` con cero eventos; una línea rota se cuenta y se
    salta sin tumbar las válidas. Un abridor inyectable permite medir bytes.
    """
    nombre = _catalogo(nombre)
    esp = REGISTROS[nombre]
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    path = ruta(gestion, nombre)
    apertura = abrir or open
    try:
        with apertura(path, "r", encoding="utf-8") as f:
            lineas = f.read().splitlines()
    except (OSError, UnicodeError):
        return Lectura([], 0, True)
    eventos, rotas = [], 0
    for linea in lineas:
        if not linea.strip():
            continue
        evt, rota = _evento(nombre, esp, linea)
        if rota:
            rotas += 1
        else:
            eventos.append(evt)
    return Lectura(eventos, rotas, False)


def texto(gestion: str, nombre: str, abrir=None) -> str | None:
    """Texto del registro de líneas, o None si el archivo está ausente."""
    lec = leer(gestion, nombre, abrir=abrir)
    if lec.ausente:
        return None
    return "\n".join(e["texto"] for e in lec.eventos)


def filas_jsonl(gestion: str, nombre: str, abrir=None) -> list[dict]:
    """Solo los eventos de un jsonl (base del alias `firmas._filas_jsonl`)."""
    return leer(gestion, nombre, abrir=abrir).eventos


# Punto único DREAM-PODA (antes en `core/signatures.py`): los ayudantes que
# `observe/*` usan por alias y el parser del guard migran con `observe.py`
# (RUST-84C); `signatures.py` los re-exporta para sus importadores vivos.
def _repo_dream() -> str:
    """Repo que contiene al comando dream (por ruta, no por cwd)."""
    return str(_REPO)


def _parse_iso(texto) -> datetime.datetime | None:
    """datetime del ISO o None si no parsea (acepta `Z` como UTC)."""
    if not isinstance(texto, str) or not texto.strip():
        return None
    try:
        return datetime.datetime.fromisoformat(texto.strip().replace("Z", "+00:00"))
    except ValueError:
        return None


def _consciente(dt: datetime.datetime) -> datetime.datetime:
    """Naive se asume UTC para poder comparar con inicios con zona."""
    if dt.tzinfo is None:
        return dt.replace(tzinfo=datetime.timezone.utc)
    return dt


def _p90(vals: list):
    """p90 por rango más cercano (el elemento, sin interpolación)."""
    s = sorted(vals)
    k = math.ceil(0.9 * len(s)) - 1
    return s[max(0, min(k, len(s) - 1))]


# Catálogo único de reglas que el guard emite de verdad (chokepoint lector).
REGLAS_GUARD = frozenset({
    "escritura-principal", "subagente-rol", "servidor-duplicado",
    "tope-servidores", "segundo-plano", "sleep-loop", "sleep-umbral",
    "espera-vacia", "launchctl-barrido", "copia-repo", "pkill-bloqueado",
    "kill-lsof-bloqueado",
    "kill-protegido", "kill-ajeno", "git-stash", "git-checkout",
    "git-reset-hard", "git-clean", "git-add-todo", "git-commit-todo",
    "git-cierre-administrado", "git-interactive-editor", "integrar-a-main", "pm-sesion-directa",
    "mensaje-dolar", "skill-instalada", "sesion-solo-po", "error-plugin",
    "question", "sesion-relevada", "publicar-solo-dueno", "mergear-solo-po",
    "status-solo-statuspy", "away-owner-only", "skill-forzar-po",
    "full-suite-dev",
})

_LINEA_BLOQUEO = re.compile(r'(\S+)\s+(\S+)\s+"((?:[^"\\]|\\.)*)"\s+(\S+)(.*)$')
_DESESCAPE = re.compile(r'\\(["\\])')


def _linea_bloqueo(linea: str) -> tuple[str, str, str] | None:
    """`fecha sid "cmd" regla resto` -> (sid, cmd, regla)."""
    m = _LINEA_BLOQUEO.match(linea.strip())
    if not m:
        return None
    return m.group(2), _DESESCAPE.sub(r"\1", m.group(3)), m.group(4)


def analizar_wakes(texto_: str | None) -> list[dict]:
    """Parser único de `.wakes.log`: un dict por línea no vacía.

    `woke` marca los despertares reales (`woke <sid> for <ids>`); `tipo` es
    la clave de las otras líneas bien formadas; `valida=False` es la línea
    que no parsea. Lo consumen `observa.observa_wakes` y `dream.wakes_pmpo`.
    """
    out = []
    for raw in (texto_ or "").splitlines():
        if not raw.strip():
            continue
        partes = raw.split()
        if len(partes) < 4:
            out.append({"valida": False, "woke": False, "buzon": None,
                        "ids": [], "tipo": None, "sello": None, "cruda": raw})
            continue
        if len(partes) >= 8 and partes[4] == "woke" and partes[6] == "for":
            out.append({"valida": True, "woke": True, "buzon": partes[3],
                        "ids": partes[7:], "tipo": None,
                        "sello": " ".join(partes[:3]), "cruda": raw})
        else:
            tipo = (f"{partes[3]}/{partes[4]}" if len(partes) >= 5
                    else partes[3])
            out.append({"valida": True, "woke": False, "buzon": None,
                        "ids": [], "tipo": tipo,
                        "sello": " ".join(partes[:3]), "cruda": raw})
    return out


def wakes(gestion: str, abrir=None) -> list[dict]:
    """Eventos de wakes: registro vivo + archivos `wakes-*.log` (uno por mes)."""
    textos = []
    rutas = sorted(glob.glob(os.path.join(
        gestion, INBOX, "archivo", "wakes-*.log")))
    rutas.append(ruta(gestion, "wakes"))  # el vivo va último (es lo más nuevo)
    apertura = abrir or open
    for path in rutas:
        try:
            with apertura(path, "r", encoding="utf-8") as f:
                textos.append(f.read())
        except (OSError, UnicodeError):
            continue
    return analizar_wakes("\n".join(textos))


class Cursor:
    """Lectura incremental por inode + offset + firma de la cola consumida.

    Sin novedades no abre el archivo: `stat` basta para saber que no cambió.
    Con nuevas líneas lee SOLO los bytes nuevos. Si el inode cambia (rename),
    el tamaño baja (recorte) o la firma ya no calza (compactado en el lugar),
    reancla leyendo desde el final y entrega cada evento nuevo una sola vez.
    Una línea sin `\\n` final queda pendiente hasta que se completa.
    """

    def __init__(self, gestion: str, nombre: str, desde: float | None = None,
                 abrir=None):
        nombre = _catalogo(nombre)
        esp = REGISTROS[nombre]
        if not os.path.isdir(gestion):
            raise ValueError(f"sin gestión: {gestion}")
        self.gestion = gestion
        self.nombre = nombre
        self.esp = esp
        self.path = ruta(gestion, nombre)
        self._abrir = abrir or open
        self.desde = desde
        self.ino: int | None = None
        self.mtime_ns: int | None = None
        self.offset = 0
        self.firma = b""
        self.pendiente = b""
        self.ultimo_t: float | None = desde
        self._desde_pendiente = desde is not None
        self.aperturas = 0
        self.bytes_leidos = 0
        self._anclar()

    def _apertura(self):
        self.aperturas += 1
        return self._abrir(self.path, "rb")

    def _stat(self):
        try:
            return os.stat(self.path)
        except OSError:
            return None

    def _anclar(self):
        st = self._stat()
        if st is None:
            return
        self.ino, self.mtime_ns = st.st_ino, st.st_mtime_ns
        if self._desde_pendiente:
            return  # la primera `leer()` reancla y entrega la ventana
        self.offset = st.st_size
        with self._apertura() as f:
            f.seek(max(0, self.offset - FIRMA))
            self.firma = f.read(min(FIRMA, self.offset))
            self.bytes_leidos += len(self.firma)
            f.seek(0)
            datos = f.read()
            self.bytes_leidos += len(datos)
        sellos = [e["t"] for e in self._procesar(datos)[0]
                  if e["t"] is not None]
        self.ultimo_t = max(sellos) if sellos else None

    def _procesar(self, datos: bytes, cache=None):
        """(eventos, rotas, bytes consumidos, resto sin `\\n`) de un bloque."""
        eventos, rotas, pos = [], 0, 0
        while True:
            fin = datos.find(b"\n", pos)
            if fin < 0:
                break
            cruda = datos[pos:fin]
            pos = fin + 1
            if not cruda.strip():
                continue
            evt, rota = _evt(
                self.nombre, self.esp, cruda.decode("utf-8", "replace"), cache)
            if rota:
                rotas += 1
            else:
                eventos.append(evt)
        return eventos, rotas, pos, datos[pos:]

    def _avanzar(self, datos: bytes, st, eventos, rotas) -> Lectura:
        buf = self.pendiente + datos
        evs, rots, pos, resto = self._procesar(buf)
        eventos.extend(evs)
        rotas += rots
        self.offset += pos
        self.pendiente = resto
        self.firma = (self.firma + buf[:pos])[-FIRMA:]
        self.ino, self.mtime_ns = st.st_ino, st.st_mtime_ns
        sellos = [e["t"] for e in evs if e["t"] is not None]
        if sellos:
            self.ultimo_t = max(sellos)
        return Lectura(eventos, rotas, False)

    def _leer_cola(self, f, cache=None):
        """Lee desde el final hacia atrás, por bloques, hasta pasar `ultimo_t`.

        Devuelve (datos, base, buf, buf_base): `datos` va desde el inicio de la
        línea de ancla (o desde 0 si `ultimo_t` no aparece) hasta el final;
        `base` es su offset absoluto y `buf` el tail leído desde `buf_base`,
        del que se saca la firma. Con `ultimo_t` reciente cuesta UN bloque, no
        el archivo entero: el archivo completo solo se lee sin ancla o cuando
        el ancla no aparece (se agotó el archivo hacia atrás, p. ej. una ventana
        sin filas). Los bloques se juntan UNA vez al final: leer hacia atrás no
        puede ser cuadrático en el tamaño del archivo (media gestión, ~23 MB).
        Una fila vieja suelta al final se salta; el ancla es la frontera antes
        de la primera fila nueva, no esa cola desordenada.
        """
        inicio = f.seek(0, os.SEEK_END)
        trozos = []
        visto_nuevos = False
        while True:
            nuevo = max(0, inicio - BLOQUE)
            f.seek(nuevo)
            bloque = f.read(inicio - nuevo)
            self.bytes_leidos += len(bloque)
            trozos.append(bloque)
            inicio = nuevo
            # El primer trozo solo es una línea completa si empezamos en 0 o
            # el byte previo era \n; si no, es un fragmento y se salta.
            lim = inicio == 0
            if not lim:
                f.seek(inicio - 1)
                byte = f.read(1)
                self.bytes_leidos += len(byte)
                lim = byte == b"\n"
            corte, visto_nuevos = self._corte_bloque(
                bloque, lim, cache, visto_nuevos)
            if corte is not None or inicio == 0:
                # `trozos[-1]` es el bloque más viejo leído y va primero en
                # `buf`: el corte es su offset relativo, sin sumar los nuevos.
                buf = b"".join(reversed(trozos))
                rel = corte or 0
                datos = buf[rel:]
                return datos, inicio + rel, buf, inicio

    def _corte_bloque(self, bloque: bytes, lim: bool, cache=None,
                      visto_nuevos: bool = False):
        """(offset del ancla en el bloque, si ya se vieron filas nuevas).

        Los fragmentos de borde se saltan: si el ancla cae en la línea que
        cruza dos bloques, el corte retrocede a la línea anterior (un bloque
        más de holgura, nunca menos). `visto_nuevos` se arrastra entre bloques:
        una fila vieja suelta al final NO es el ancla (sesiones que se escriben
        al cerrar con un sello anterior a la ventana). El ancla es la primera
        fila vieja DESPUÉS de la primera nueva; las viejas que preceden a todas
        las nuevas se saltan sin confundir el corte.
        """
        fin = 0 if lim else bloque.find(b"\n") + 1
        lineas = []
        while True:
            salto = bloque.find(b"\n", fin)
            if salto < 0:
                break
            lineas.append((fin, bloque[fin:salto]))
            fin = salto + 1
        for rel, cruda in reversed(lineas):
            evt, _ = _evt(self.nombre, self.esp,
                          cruda.decode("utf-8", "replace"), cache)
            t = evt["t"] if evt is not None else None
            if t is None:
                continue
            if t > self.ultimo_t:
                visto_nuevos = True
                continue
            if visto_nuevos:
                return rel, True
            # Vieja sin ninguna nueva detrás: cola desordenada, no es ancla.
        return None, visto_nuevos

    def _reanclar(self, st) -> Lectura:
        cache = {} if self._desde_pendiente else None
        with self._apertura() as f:
            if self.ultimo_t is None:
                # Sin ancla que buscar: sí se lee completo.
                f.seek(0)
                datos = f.read()
                self.bytes_leidos += len(datos)
                base, buf, buf_base = 0, datos, 0
            else:
                # Reanclaje: solo la cola desde `ultimo_t` (REANCLAR-POR-COLA).
                datos, base, buf, buf_base = self._leer_cola(f, cache)
        todos, _, pos, resto = self._procesar(datos, cache)
        if self._desde_pendiente:
            eventos = [e for e in todos
                       if e["t"] is None or e["t"] >= self.desde]
        else:
            idx = None
            for i in range(len(todos) - 1, -1, -1):
                t = todos[i]["t"]
                if (t is not None and self.ultimo_t is not None
                        and t <= self.ultimo_t):
                    idx = i
                    break
            eventos = todos[idx + 1:] if idx is not None else todos
        fin_abs = base + pos
        self.offset = fin_abs
        self.pendiente = resto
        self.firma = buf[max(buf_base, fin_abs - FIRMA) - buf_base:
                         fin_abs - buf_base]
        self.ino, self.mtime_ns = st.st_ino, st.st_mtime_ns
        self._desde_pendiente = False
        sellos = [e["t"] for e in eventos if e["t"] is not None]
        if sellos:
            self.ultimo_t = max(sellos)
        rotas = sum(1 for e in todos if e.get("_rota"))
        return Lectura(eventos, rotas, False)

    def leer(self) -> Lectura:
        """Eventos nuevos desde el ancla; avanza el cursor."""
        st = self._stat()
        if st is None:
            return Lectura([], 0, True)
        if self._desde_pendiente:
            return self._reanclar(st)
        if st.st_ino != self.ino or st.st_size < self.offset:
            return self._reanclar(st)          # rename / recorte
        # `pendiente` ya tiene los bytes desde `offset`: lo nuevo empieza
        # después de esa línea a medio escribir.
        inicio = self.offset + len(self.pendiente)
        if st.st_size > inicio:
            with self._apertura() as f:       # solo lo nuevo, por bytes
                f.seek(inicio)
                nuevos = f.read(st.st_size - inicio)
                self.bytes_leidos += len(nuevos)
            return self._avanzar(nuevos, st, [], 0)
        if st.st_mtime_ns == self.mtime_ns:
            return Lectura([], 0, False)        # sin cambios: 0 bytes, 0 aperturas
        return self._reanclar(st)               # reescritura en el lugar


class Memoria:
    """Estado completo de un jsonl memoizado por (inodo, tamaño, mtime).

    Hermana de `Cursor` para lectores que necesitan la lista completa en cada
    llamada (no solo lo nuevo): sin cambios no abre, con append lee solo los
    bytes agregados y ante rename/recorte relee desde cero. Una línea a medio
    escribir queda pendiente hasta que llega su `\n`.
    """

    def __init__(self, gestion: str, nombre: str, abrir=None):
        nombre = _catalogo(nombre)
        if not os.path.isdir(gestion):
            raise ValueError(f"sin gestión: {gestion}")
        self.path = ruta(gestion, nombre)
        self._abrir = abrir  # resuelto en cada lectura: un parche posterior también cuenta
        self.ino = self.mtime_ns = self.offset = None
        self.filas: list[dict] = []
        self.pendiente = b""

    def _parsear(self, crudas) -> list[dict]:
        filas = []
        for cruda in crudas:
            try:
                fila = json.loads(cruda.decode("utf-8"))
            except (ValueError, UnicodeError):
                continue
            if isinstance(fila, dict):
                filas.append(fila)
        return filas

    def filas_jsonl(self) -> list[dict]:
        try:
            st = os.stat(self.path)
        except OSError:
            self.filas, self.ino, self.offset, self.pendiente = [], None, 0, b""
            return self.filas
        if (self.ino == st.st_ino and self.offset == st.st_size
                and self.mtime_ns == st.st_mtime_ns):
            return self.filas
        if self.ino == st.st_ino and st.st_size > self.offset:
            with (self._abrir or open)(self.path, "rb") as f:
                f.seek(self.offset)
                nuevos = f.read(st.st_size - self.offset)
            partes = (self.pendiente + nuevos).split(b"\n")
            self.pendiente = partes.pop()
            self.filas.extend(self._parsear(partes))
        else:
            with (self._abrir or open)(self.path, "rb") as f:
                datos = f.read()
            partes = datos.split(b"\n")
            self.pendiente = partes.pop()
            self.filas = self._parsear(partes)
        self.ino, self.mtime_ns, self.offset = st.st_ino, st.st_mtime_ns, st.st_size
        return self.filas


_MEMORIAS: dict = {}  # ruta -> Memoria: una por proceso y archivo, compartida por los lectores


def memoria(gestion: str, nombre: str) -> Memoria:
    """La `Memoria` compartida del registro `nombre`: un solo estado por archivo.

    LIBRO-GATE-INDEXADO: `_filas_gate` y `rojo._completas` leen el mismo libro;
    comparten esta instancia en vez de mantener cada uno su caché.
    """
    r = ruta(gestion, _catalogo(nombre))
    m = _MEMORIAS.get(r)
    if m is None:
        m = _MEMORIAS[r] = Memoria(gestion, nombre)
    return m

# --- CORTE-CAPAS-BOARD: lecturas puras que subían de board/ a worktree/gate ---
# Una sola definición; los módulos de arriba reexportan (identidad conservada).

# Vida estricta del motor (antes en `worktree.state_store`).
VIVOS = frozenset({"lanzado", "en_gate"})
_LEGADO = frozenset({"vivo", "desconocido"})

def vivo(estado: str) -> bool:
    """¿El dev sigue corriendo (o su gate esperando)? Vida estricta, sin cupo."""
    return estado in VIVOS or estado in _LEGADO

# Derivación de `returned` (antes `worktree/review.py`).
def vigente(data: dict) -> bool:
    """¿La revisión corresponde al commit entregado que hay en el recibo?"""
    if not isinstance(data, dict):
        return False
    revision, commit = data.get("revision"), data.get("commit")
    return bool(isinstance(revision, dict) and commit
                and revision.get("commit") == commit)

def deriva_returned(recibo: dict, en_main: bool) -> bool:
    """¿La revisión `devuelve` del recibo deriva `returned`?"""
    if en_main or not isinstance(recibo, dict):
        return False
    revision = recibo.get("revision")
    return (isinstance(revision, dict) and revision.get("veredicto") == "devuelve"
            and vigente(recibo))

# Cola del gate: solo lectura (antes `gate/queue.py`).
COLA_GATES = "gate-cola.jsonl"
GATE_VIVOS = ("encolado", "corriendo")


def _sesiones_dir(gestion: str) -> str:
    base = os.path.join(gestion, ".sesiones")
    os.makedirs(base, exist_ok=True)
    return base


def gate_leer(gestion: str) -> list:
    """Todos los pedidos de la cola (archivo ausente = cola vacía)."""
    from core import config as _gestion  # capa 0: la ruta del buzón
    try:
        with open(os.path.join(_sesiones_dir(gestion), COLA_GATES), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f.read().splitlines() if l.strip()]
    except OSError:
        return []
    return [({**p, "root": _gestion.buzon(os.path.join(gestion, p["root"]))}
             if p.get("root") and not os.path.isabs(p["root"]) else p)
            for p in filas if isinstance(p, dict)]


def gate_orden(pedido: dict) -> tuple:
    """Merge primero, bug primero, encolado, secuencia."""
    return (0 if pedido["tipo"] == "merge" else 1, 0 if pedido.get("clase") == "bug" else 1,
            pedido.get("encolado_ts", 0), pedido.get("seq", 0))


# Vida y cupo del pedido (antes `wakeup/wake_loop.py`). `tiene_demanda` se
# inyecta: es la única pieza que mira la lista de elegibilidad del tablero.
MAX_GLOBAL = 12  # thresholds.cupo_maquina (cupo::CUPO_MAQUINA_DEFECTO)


# PANEL-CPU (dueño 2026-12-02): el panel refresca cada 2 s y recalculaba la vida
# de los ~750 pedidos históricos (25 mil aperturas, ~7 s de CPU por refresco).
# Un proceso de larga vida (el panel) activa este memo con `{}`: guarda solo los
# `terminal`, con la firma de los archivos del pedido en la cola (LANZAR_DIR); si alguno
# cambia (reintento, recibo nuevo) se recalcula. None = apagado (motor, fondo).
MEMO_TERMINALES: dict | None = None
_SUFIJOS_PEDIDO = (".json", ".json.claim", ".json.blocked", ".json.discarded", ".delivery")


def _firma_pedido(root: str, pid: str) -> tuple:
    firma = []
    for sufijo in _SUFIJOS_PEDIDO:
        try:
            firma.append(os.stat(os.path.join(root, LANZAR_DIR, pid + sufijo)).st_mtime_ns)
        except OSError:
            firma.append(None)
    return tuple(firma)


# CORTE-HUBS (RUST-93B2): el motor vivía en store, que se borra en este
# corte. `estado_recibo`, `_recibos_de` y `_mostrar_recibo` se mudan aquí
# con la misma lógica: mismo payload `vida.estado`, misma llamada
# `request show` en lote con el mismo fallback por id, misma rama del
# puerto (`activas` + `nacio_muerta`). Única copia: no duplicar en otro módulo.
# Conjuntos de store (la clasificación no la expone ningún op del puente:
# `vida.estado` devuelve el estado crudo): misma pertenencia.
TERMINALES = frozenset({"cerrado", "sin_entrega", "descartado", "superseded"})
CON_RECIBO = frozenset({"entregado", "integrado", "registrado", "firmado",
                        "mergeado", "cerrado", "descartado", "superseded",
                        "excepcion"})

_recibos_por_firma: dict = {}


def _rutas_recibos(root: str) -> list:
    base = Path(root) / LANZAR_DIR
    try:
        rutas = list(base.glob("*.delivery"))
    except OSError:
        rutas = []
    try:
        rutas += list((base / "archivo").rglob("*.delivery"))
    except OSError:
        pass
    return sorted(set(rutas))


def _ruta_delivery(root: str, pid: str) -> str | None:
    """`.delivery` vivo, si no el archivado; None sin recibo."""
    base = os.path.join(str(root), LANZAR_DIR)
    viva = os.path.join(base, f"{pid}.delivery")
    if os.path.isfile(viva):
        return viva
    archivo = os.path.join(base, "archivo")
    candidatos = []
    try:
        for dirpath, _, filenames in os.walk(archivo):
            if f"{pid}.delivery" in filenames:
                candidatos.append(os.path.join(dirpath, f"{pid}.delivery"))
    except OSError:
        pass
    return sorted(candidatos)[0] if candidatos else None


def _leer_delivery(root: str, pid: str) -> dict | None:
    ruta = _ruta_delivery(root, pid)
    if ruta is None:
        return None
    try:
        with open(ruta, encoding="utf-8") as f:
            datos = json.load(f)
    except (OSError, ValueError):
        return None
    return datos if isinstance(datos, dict) else None


def _mostrar_recibo(root: str, pid: str) -> dict | None:
    """Un recibo por el puente; sin binario o puente viejo, el archivo."""
    if not pid:
        return None
    try:
        from core import rust_puente  # perezoso: el puente es cliente, no capa 0
        datos = rust_puente.llamar("request show", {"id": pid, "inbox": str(root)})
    except RuntimeError:
        datos = _leer_delivery(root, pid)
    return datos if isinstance(datos, dict) else None


def _recibos_de(root: str) -> dict:
    """Foto barata por firma; el contenido sale del puente en lote."""
    ck, sello = os.path.realpath(root), firma_recibos(root)
    anterior = _recibos_por_firma.get(ck)
    if anterior is None or anterior[0] != sello:
        recibos = {}
        rutas = _rutas_recibos(root)
        try:  # PANEL-RECIBOS-LOTE: una llamada; un binario viejo la ignora por id
            from core import rust_puente  # perezoso: el puente es cliente, no capa 0
            lote = rust_puente.llamar(
                "request show",
                {"ids": [p.stem for p in rutas], "inbox": str(root)})["recibos"]
        except (RuntimeError, KeyError, TypeError):
            lote = {}
        for path in rutas:
            datos = lote[path.stem] if path.stem in lote else _mostrar_recibo(root, path.stem)
            if not isinstance(datos, dict):
                continue
            recibos[datos.get("id") or path.stem] = (datos, str(path))
        anterior = _recibos_por_firma[ck] = (sello, recibos)
    return anterior[1]


def _entrada(root: str, pedido, lector=None) -> dict:
    if isinstance(pedido, dict):
        return pedido
    pid = str(pedido)
    registros = lector.lanzamientos(root) if lector is not None else launch_records(root)
    return next((e for e in registros if e.get("id") == pid), {"id": pid})


def _recibo_de(root: str, pid, ticket, ruta=None, lector=None) -> dict | None:
    if not pid and not ticket:
        return None
    objetivo = os.path.basename(str(ruta)) if ruta else None
    if lector is not None:
        if pid:
            found = lector.recibos(root).get(pid)
            if found:
                return found[0]
            if objetivo:
                return lector.por_ruta(root).get(objetivo)
            return None
        return lector.por_ticket(root).get(ticket, (None,))[0] if ticket else None
    if pid:
        datos = _mostrar_recibo(root, pid)
        if datos is None:
            datos = _recibos_de(root).get(pid, (None,))[0]
        if datos is not None:
            return datos
        if not objetivo:
            return None
        return next((d for d, p in _recibos_de(root).values()
                     if os.path.basename(p) == objetivo), None)
    if ticket:
        return next((datos for datos, _ in _recibos_de(root).values()
                     if datos.get("ticket") == ticket), None)
    return None


def estado_recibo(root: str, pedido, *, recibo=None, puerto=None, pedidos=None,
                  db_path=None, desconocidos=None, lector=None) -> str:
    """Uno de `ESTADOS`: decide `relay motor` (`vida.estado`, c2 del dueño 2026-12-08).

    Aquí queda solo el puerto del harness: el binario responde `harness`
    cuando la decisión llega a él, y entonces `activas`/`nacio_muerta` deciden.
    """
    from worktree import state as nucleo  # perezoso: el núcleo no importa este módulo al cargar
    entry = _entrada(root, pedido, lector)
    from core import rust_puente  # perezoso: el puente es cliente, no capa 0
    carga = {"op": "vida.estado", "root": root, "entry": entry,
             "recibo": _recibo_de(root, entry.get("id"), entry.get("ticket"), recibo, lector)}
    if pedidos is not None:
        carga["pedidos"] = [p for p in pedidos if isinstance(p, dict)]
    r = rust_puente.llamar("motor", carga)
    if r.get("desconocido") and desconocidos is not None:
        desconocidos.append(entry.get("id") or "")
    if not r.get("harness"):
        return r["estado"]
    try:
        if puerto is None:
            import harness as _puerto_mod
            puerto = _puerto_mod.puerto_del_pedido(entry, root, db_path=db_path)
        corriendo = bool(puerto.activas(root, [entry]))
    except Exception:
        if desconocidos is not None:
            desconocidos.append(entry.get("id") or "")
        return "lanzado"  # fail-closed: sin puerto no se inventa vida ni muerte
    # SESION-NACE-MUERTA: único punto de decisión.
    if corriendo and nucleo.nacio_muerta(root, entry):
        return "sin_entrega"
    return "lanzado" if corriendo else "sin_entrega"


def estado_pedido(entry: dict, root: str, db_path: str | None = None, puerto=None,
                  pedidos=None, lector=None) -> str:
    """Vida del pedido: `vivo`, `terminal` o `desconocido`."""
    pid = entry.get("id")
    clave = (os.path.realpath(root), pid, entry.get("ticket"))
    memo = MEMO_TERMINALES if pid and puerto is None and db_path is None else None
    firma = _firma_pedido(root, pid) if memo is not None else None
    if memo is not None and memo.get(clave) == firma:
        return "terminal"
    if (lector is not None and puerto is None and db_path is None
            and getattr(lector, "estados", None) is not None
            and clave in lector.estados):
        return lector.estados[clave]
    recibo = os.path.join(root, LANZAR_DIR, pid + ".delivery") if pid else ""
    sin_observacion = []
    maquina = estado_recibo(root, entry, recibo=recibo, puerto=puerto,
                           pedidos=pedidos, db_path=db_path,
                           desconocidos=sin_observacion, lector=lector)
    vida = ("desconocido" if sin_observacion
            else "vivo" if vivo(maquina) else "terminal")
    if (lector is not None and puerto is None and db_path is None
            and getattr(lector, "estados", None) is not None):
        lector.estados[clave] = vida
    if memo is not None:
        if vida == "terminal":
            memo[clave] = firma
        else:
            memo.pop(clave, None)
    return vida


def vivo_para(estado: str, cupo: bool) -> bool:
    """Política fail-closed única: `desconocido` cuenta solo para el cupo."""
    return estado == "vivo" or (cupo and estado == "desconocido")


def sesion_viva(entry: dict, root: str, *, puerto=None) -> bool:
    """La prueba de vida del barrido: `activas` del puerto sobre la sesión.

    Sin sesión no hay vida; sin puerto observable se decide fail-closed
    (sigue viva, no se retira nada). Quien llama construye el puerto: esta
    capa no importa al núcleo (ESTRUCTURA-BASE).
    """
    if not entry.get("session"):
        return False
    if puerto is None:
        return True
    try:
        return bool(puerto.activas(root, [entry]))
    except Exception:
        return True


def pedido_mas_nuevo(root: str, ticket: str, id_actual: str, *, registros=None,
                     sello=None) -> str | None:
    """Id del pedido posterior del mismo ticket; sin sellos comparables, None."""
    registros = launch_records(root) if registros is None else registros
    actual = next((e for e in registros if e.get("id") == id_actual), {})
    t = sello if sello is not None else epoch(actual.get("ts") or actual.get("created"))
    if t is None:
        return None
    nuevos = []
    for e in registros:
        if not e.get("id") or e.get("id") == id_actual or e.get("ticket") != ticket:
            continue
        s = epoch(e.get("ts") or e.get("created"))
        if s is not None and s > t:
            nuevos.append((s, e["id"]))
    return max(nuevos)[1] if nuevos else None


def vivos_en(root: str, *, estado_pedido=None, vivo_para=None,
             db_path: str | None = None, puerto=None, lector=None) -> tuple[int, list[dict]]:
    """Vivos de un buzón con el predicado de hoy, más las reservas sin sesión."""
    predicado_estado = estado_pedido or globals()["estado_pedido"]
    predicado_vida = vivo_para or globals()["vivo_para"]
    gestion = os.path.dirname(os.path.abspath(root))
    clave = os.path.realpath(root)
    if (lector is not None and estado_pedido is None and vivo_para is None
            and db_path is None and puerto is None
            and getattr(lector, "vivos", None) is not None
            and clave in lector.vivos):
        return lector.vivos[clave]
    registros = (lector.lanzamientos(root) if lector is not None
                 and hasattr(lector, "lanzamientos") else launch_records(root))
    ids = {e.get("id") for e in registros}
    colas = lector.__dict__.setdefault("colas", {}) if lector is not None else None
    if colas is not None and gestion in colas:
        pedidos = colas[gestion]  # la cola del refresco, sin abrirla dos veces
    else:
        try:
            pedidos = gate_leer(gestion)
        except Exception:
            pedidos = []
        if colas is not None:
            colas[gestion] = pedidos
    kw = {}
    if db_path is not None:
        kw["db_path"] = db_path
    if puerto is not None:
        kw["puerto"] = puerto
    if lector is not None:  # el memo del refresco; los dobles no lo declararon
        kw["lector"] = lector
    from core import lecturas as _indice  # perezoso: el índice importa esta capa
    finales = _indice.finales_recibos(
        lector.recibos(root) if lector is not None else _indice.indice_recibos_de(root))
    activos = [e for e in registros if e.get("id") not in finales
               and predicado_vida(predicado_estado(e, root, pedidos=pedidos, **kw), cupo=True)]
    for path in glob.glob(os.path.join(root, LANZAR_DIR, "*.json.claim")):
        pid = os.path.basename(path)[:-len(".json.claim")]
        if pid in ids:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                activos.append(json.load(f))
        except (OSError, ValueError):
            continue
    conteo = (len(activos), activos)
    if (lector is not None and estado_pedido is None and vivo_para is None
            and db_path is None and puerto is None
            and getattr(lector, "vivos", None) is not None):
        lector.vivos[clave] = conteo
    return conteo


def puede_lanzar(gestion: str, *, tope=None, vivos_en=None, tiene_demanda=None,
                 gestiones=None, vivos_local=None, db_path: str | None = None,
                 puerto=None, lector=None, recursos=None) -> tuple[bool, str | None]:
    """Counts here, decides in Rust; `recursos` overrides the probe."""
    contar = vivos_en or globals()["vivos_en"]
    demanda = tiene_demanda if tiene_demanda is not None else (lambda g: True)
    tope = 12 if tope is None else tope  # thresholds.cupo_maquina (cupo::CUPO_MAQUINA_DEFECTO)
    if gestiones is None:
        try:
            import core.projects as proyectos  # perezoso: el registro lo instaló FONDO-UNICO fase 1
            gestiones = proyectos.gestiones()
        except Exception:
            gestiones = []
    gestiones = [os.path.realpath(g) for g in gestiones]
    yo = os.path.realpath(gestion)
    if yo not in gestiones:
        gestiones = [yo]
    kw = {"lector": lector} if lector is not None else {}
    conteo = {g: contar(os.path.join(g, "inbox"), db_path=db_path, puerto=puerto,
                        **kw)[0]
              for g in gestiones}
    if vivos_local is not None:
        conteo[yo] = vivos_local
    carga = {"op": "cupo.puede_lanzar", "tope": tope, "conteo": conteo, "yo": yo,
             "demanda": [g for g in gestiones if g != yo and demanda(g)],
             "disco_min_gb": 20}  # thresholds.POR_DEFECTO (relay_avisos::disco::DISCO_MIN_GB)
    if recursos is not None:
        carga["disco_libre_gb"], carga["memoria_baja"] = recursos
    from core import rust_puente as _puente  # lazy: bridge client, not layer 0
    r = _puente.llamar("motor", carga)
    return bool(r.get("puede")), r.get("razon")


# Pedidos vivos por línea (antes `worktree/pr_watch.py`): una sola unión
# `launch_records` × línea, con el mismo predicado del cupo.
def pedidos_vivos_por_linea(root: str, *, predicado=None, lector=None) -> dict[str, list[dict]]:
    """Única unión `launch_records` × línea; el motor decide si el pedido vive.

    `predicado` es el criterio de vida que inyecta el llamador; por defecto rige
    el mismo `vivo_para(estado_pedido(...), cupo=True)` de siempre.
    """
    decide = predicado or (lambda entry: vivo_para(estado_pedido(entry, root, lector=lector), cupo=True))
    por_linea: dict[str, list[dict]] = {}
    for entry in launch_records(root):
        nombre = entry.get("linea")
        if not nombre:
            continue
        maquina = estado_recibo(root, entry, lector=lector)
        if maquina in TERMINALES:
            continue
        if maquina in CON_RECIBO or decide(entry):
            por_linea.setdefault(nombre, []).append(entry)
    return por_linea


# Parseo de `frontera.txt` (antes `gate/boundary.py`): solo texto, capa 0.
_FRONTERA_DEUDA_RE = re.compile(r"^(R[0-6]|R7|T[1-4])\s+(\S+)\s+#\s*(\S+)\s*$")
_NUMERICAS = frozenset({"R5", "R7"})


def parse_deuda(texto: str | None) -> dict[tuple[str, str, str], str]:
    """clave (regla, ruta, detalle) -> ticket; comentarios y vacías fuera."""
    deuda = {}
    for linea in (texto or "").splitlines():
        linea = linea.strip()
        if not linea or linea.startswith("#"):
            continue
        m = _FRONTERA_DEUDA_RE.match(linea)
        if not m:
            raise ValueError(f"entrada no reconocida en frontera.txt: {linea!r}")
        regla, ruta_detalle, ticket = m.groups()
        sep = "::" if regla.startswith("T") else ":"
        ruta, _, detalle = ruta_detalle.partition(sep)
        deuda[(regla, ruta, detalle)] = ticket
    topes: dict[tuple[str, str], str] = {}
    for regla, ruta, detalle in deuda:
        if regla not in _NUMERICAS:
            continue
        clave = (regla, ruta)
        if clave in topes and topes[clave] != detalle:
            raise ValueError(f"dos topes para {regla} {ruta}: "
                             f"{topes[clave]} y {detalle} en frontera.txt")
        topes[clave] = detalle
    return deuda


# Pedidos por línea (antes `worktree/lines.py`).
TOPE_LINEA = 5
