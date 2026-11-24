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
import glob
import json
import os
from typing import NamedTuple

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
    "gate-cola":     Especificacion(f"{SES}/gate-cola.jsonl", "jsonl", "ts", "append"),
    "metricas":      Especificacion(f"{SES}/metricas.jsonl", "jsonl", "inicio", "append"),
    "costo-fondo":   Especificacion(f"{SES}/costo-fondo.jsonl", "jsonl", "inicio_s", "recorte"),
    "carga":         Especificacion(f"{SES}/carga.jsonl", "jsonl", "ts", "recorte"),
    "reap":          Especificacion(f"{SES}/reap.jsonl", "jsonl", "ts", "append"),
    "aprobaciones":  Especificacion(f"{SES}/aprobaciones.jsonl", "jsonl", "ts", "append"),
    "wakes":         Especificacion(f"{INBOX}/.wakes.log", "linea", "", "recorte"),
    "ticks":         Especificacion(f"{INBOX}/.lanzar/tick.log", "linea", "", "recorte"),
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


def epoch(valor) -> float | None:
    """Epoch UTC de un sello en las tres zonas que conviven en la gestión.

    Acepta `Z`, ISO con offset, local de tres tokens (`AAAA-MM-DD HH:MM -0300`)
    y epoch numérico (`inicio_s`). Naive se asume UTC. Una fecha suelta (sin
    hora) NO es sello: devuelve None para no confundir el primer token de
    `.wakes.log` con el instante completo.
    """
    if isinstance(valor, bool) or valor is None:
        return None
    if isinstance(valor, (int, float)):
        return float(valor) if valor > 0 else None
    if not isinstance(valor, str) or not valor.strip():
        return None
    texto = valor.strip()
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
        evt["t"] = epoch(fila.get(esp.sello)) if esp.sello else sello_linea(linea)
        evt["fuente"] = nombre
        return evt, False
    return {"t": sello_linea(linea), "fuente": nombre, "texto": linea}, False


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

    def _procesar(self, datos: bytes):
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
            evt, rota = _evento(
                self.nombre, self.esp, cruda.decode("utf-8", "replace"))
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

    def _leer_cola(self, f):
        """Lee desde el final hacia atrás, por bloques, hasta pasar `ultimo_t`.

        Devuelve (datos, base, buf, buf_base): `datos` va desde el inicio de la
        línea de ancla (o desde 0 si `ultimo_t` no aparece) hasta el final;
        `base` es su offset absoluto y `buf` el tail leído desde `buf_base`,
        del que se saca la firma. Con `ultimo_t` reciente cuesta UN bloque, no
        el archivo entero: el archivo completo solo se lee en el primer anclaje
        o cuando el ancla no aparece (se agotó el archivo hacia atrás).
        """
        inicio = f.seek(0, os.SEEK_END)
        buf = b""
        while True:
            nuevo = max(0, inicio - BLOQUE)
            f.seek(nuevo)
            bloque = f.read(inicio - nuevo)
            self.bytes_leidos += len(bloque)
            buf = bloque + buf
            inicio = nuevo
            # El primer trozo de `buf` solo es una línea completa si empezamos
            # en 0 o el byte previo era \n; si no, es un fragmento y se salta.
            lim = inicio == 0
            if not lim:
                f.seek(inicio - 1)
                byte = f.read(1)
                self.bytes_leidos += len(byte)
                lim = byte == b"\n"
            lineas, fin = [], 0
            while True:
                salto = buf.find(b"\n", fin)
                if salto < 0:
                    break
                if fin == 0 and not lim:
                    fin = salto + 1
                    continue
                lineas.append((fin, buf[fin:salto]))
                fin = salto + 1
            corte = None
            for rel, cruda in reversed(lineas):
                evt, _ = _evento(
                    self.nombre, self.esp, cruda.decode("utf-8", "replace"))
                t = evt["t"] if evt is not None else None
                if t is not None and t <= self.ultimo_t:
                    corte = rel
                    break
            if corte is not None or inicio == 0:
                datos = buf[corte:] if corte is not None else buf
                return datos, inicio + (corte or 0), buf, inicio

    def _reanclar(self, st) -> Lectura:
        with self._apertura() as f:
            if self._desde_pendiente or self.ultimo_t is None:
                # Primer anclaje (o sin ancla que buscar): sí se lee completo.
                f.seek(0)
                datos = f.read()
                self.bytes_leidos += len(datos)
                base, buf, buf_base = 0, datos, 0
            else:
                datos, base, buf, buf_base = self._leer_cola(f)
        todos, _, pos, resto = self._procesar(datos)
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
