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
import os
import re
from pathlib import Path
from typing import NamedTuple

from core.paths import QUEUE_DIRNAME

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
    """Ids de las entregas `delivered` que registran la PR `pr` (capa 0)."""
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
