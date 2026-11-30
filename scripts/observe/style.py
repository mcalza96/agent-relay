#!/usr/bin/env python3
"""ESTILO: color, barras y marcas del panel, sin dependencias (PANEL-ESTILO).

Todo escape de color del panel vive aquí: `panel.py` no contiene ningún
`\\x1b[3`. El ancho siempre se calcula sobre texto plano: quien alinea une
células ya recortadas y rellenas, y `pintar` solo agrega escapes alrededor.
El estado no depende del color: `▲` y `✖` viajan en el texto aunque no haya
color, y `ciego` se atenúa, nunca se pinta de rojo.
"""
from __future__ import annotations

import os
import re
import sys

# Paleta: 16 colores ANSI, de los que se usan cuatro (rojo, verde, amarillo y
# el acento cian), más negrita y atenuado. Los define el tema de la terminal:
# se ven igual de bien en fondo claro y oscuro sin detectar nada. Nunca se
# pinta fondo, ni blanco (37) ni negro (30).
RESET = "\x1b[0m"
ACENTO = 36
VERDE = 32
AMARILLO = 33
ROJO = 31
NEGRITA = 1
ATENUADO = 2

# SGR de una sola celda o de pantalla completa: el ancho visible los ignora.
_SGR = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")

# Octavos de una celda de barra: 8 celdas × 8 pasos = 64 pasos.
OCTAVOS = "▏▎▍▌▋▊▉"
_PRUEBA_UNICODE = "▲✖█░▏▎▍▌▋▊▉"

COLOR_NIVEL = {"bueno": VERDE, "regular": AMARILLO, "malo": ROJO}


class Modo:
    """Detección hecha una sola vez al partir, no en cada celda."""

    def __init__(self, color=False, unicode=True):
        self.color = bool(color)
        self.unicode = bool(unicode)

    def __repr__(self):
        return f"Modo(color={self.color}, unicode={self.unicode})"


def _vt_windows() -> bool:
    """Activa el modo VT de la consola de Windows con stdlib; si falla, plano."""
    try:
        import ctypes
        kernel = ctypes.windll.kernel32
        handle = kernel.GetStdHandle(-11)
        modo = ctypes.c_ulong()
        if not kernel.GetConsoleMode(handle, ctypes.byref(modo)):
            return False
        return bool(kernel.SetConsoleMode(handle, modo.value | 0x0004))
    except Exception:
        return False


def _unicode_soporta(salida) -> bool:
    """¿Puede la salida codificar las marcas y los bloques de las barras?"""
    encoding = (getattr(salida, "encoding", None)
                or getattr(sys.stdout, "encoding", None) or "utf-8")
    try:
        _PRUEBA_UNICODE.encode(encoding)
        return True
    except (UnicodeEncodeError, LookupError):
        return False


def detectar(*, salida=None, json_mode=False, tty=None, unicode=None) -> Modo:
    """Un solo punto de decisión: sin TTY, NO_COLOR, TERM=dumb o --json, plano."""
    if tty is None:
        try:
            tty = salida.isatty() if salida is not None else sys.stdout.isatty()
        except (AttributeError, OSError, ValueError):
            tty = False
    sin_color = bool(os.environ.get("NO_COLOR", "").strip())
    dumb = os.environ.get("TERM", "") == "dumb"
    color = bool(tty) and not sin_color and not dumb and not json_mode
    if color and sys.platform == "win32":
        color = _vt_windows()
    if unicode is None:
        unicode = _unicode_soporta(salida)
    return Modo(color=color, unicode=unicode)


def quitar_escapes(texto: str) -> str:
    """Texto plano: lo que ve quien no distingue colores y el candado de salida."""
    return _SGR.sub("", texto)


def ancho_visible(texto: str) -> int:
    """Ancho en columnas, con los escapes fuera del conteo."""
    return len(quitar_escapes(texto))


def cortar(texto: str, ancho: int, *, modo=None) -> str:
    """Recorta por columnas visibles; cierra el estilo si el corte lo dejó abierto."""
    if "\x1b" not in texto:
        return texto[:ancho]
    salida = []
    visibles = 0
    i = 0
    while i < len(texto) and visibles < ancho:
        if texto[i] == "\x1b":
            fin = texto.find("m", i + 1)
            if fin < 0:
                break
            salida.append(texto[i:fin + 1])
            i = fin + 1
        else:
            salida.append(texto[i])
            visibles += 1
            i += 1
    if visibles >= ancho and modo is not None and modo.color:
        salida.append(RESET)
    # Un corte puede caer en los espacios de relleno de una celda: se quitan
    # antes de devolver, para que el texto plano y el coloreado calcen aunque
    # después se rellene de nuevo al mismo ancho.
    return rstrip_visible("".join(salida))


def rellenar(texto: str, ancho: int, *, modo=None) -> str:
    """Rellena a la derecha hasta `ancho` columnas visibles."""
    return texto + " " * max(0, ancho - ancho_visible(texto))


def rstrip_visible(texto: str) -> str:
    """Quita espacios finales sin dejar escapes colgando tras el RESET."""
    if texto.endswith(RESET):
        return texto[:-len(RESET)].rstrip() + RESET
    return texto.rstrip()


def pintar(texto: str, *, color=None, negrita=False, atenuado=False,
           modo=None) -> str:
    """Agrega escapes SOLO si el modo tiene color; si no, devuelve el texto."""
    if not texto or modo is None or not modo.color:
        return texto
    codigos = []
    if negrita:
        codigos.append(str(NEGRITA))
    if atenuado:
        codigos.append(str(ATENUADO))
    if color is not None:
        codigos.append(str(color))
    if not codigos:
        return texto
    return f"\x1b[{';'.join(codigos)}m{texto}{RESET}"


def marca(nivel: str | None, *, modo=None) -> str:
    """Señal de regular/malo que sobrevive sin color; ASCII si no hay Unicode."""
    ascii_ = modo is not None and not modo.unicode
    if nivel == "regular":
        return "!" if ascii_ else "▲"
    if nivel == "malo":
        return "X" if ascii_ else "✖"
    return ""


def barra(valor, total, *, color=None, modo=None, ancho=8) -> str:
    """Barra de `ancho` celdas: octavos Unicode o `####....` ASCII."""
    if (valor is None or not isinstance(valor, (int, float))
            or not isinstance(total, (int, float)) or total <= 0):
        return ""
    fraccion = max(0.0, min(1.0, float(valor) / float(total)))
    if modo is None or modo.unicode:
        pasos = fraccion * ancho * 8
        llenos = int(pasos // 8)
        octavo = int(pasos % 8)
        llena = "█" * llenos + (OCTAVOS[octavo - 1] if octavo else "")
        vacia = "░" * (ancho - len(llena))
    else:
        llenos = int(round(fraccion * ancho))
        llena = "#" * llenos
        vacia = "." * (ancho - llenos)
    return (pintar(llena, color=color, modo=modo)
            + pintar(vacia, atenuado=True, modo=modo))


def tabla(columnas, filas, ancho, *, separador="", modo=None):
    """Une celdas alineadas sobre texto visible; suelta columnas por prioridad.

    `columnas` es una secuencia de `(clave, ancho, alinea)` en orden de
    prioridad: la primera nunca se suelta, la última cae primero. `filas` es una
    secuencia de dicts `clave -> texto`; una celda puede ser una lista de
    líneas, para poner bloques enteros lado a lado. El ancho se mide sin
    escapes: pintar antes o después no cambia el resultado. Ninguna línea
    devuelta pasa de `ancho` columnas visibles.
    """
    sep = ancho_visible(separador)

    def anchos_de(cols):
        """El ancho declarado es un mínimo: una celda más larga lo ensancha."""
        medida = []
        for clave, base, _ in cols:
            visibles = [base]
            for fila in filas:
                valor = fila.get(clave, "")
                if isinstance(valor, (list, tuple)):
                    visibles += [ancho_visible(v) for v in valor]
                else:
                    visibles.append(ancho_visible(valor))
            medida.append(max(visibles))
        return medida

    while len(columnas) > 1:
        if sum(anchos_de(columnas)) + sep * (len(columnas) - 1) <= ancho:
            break
        columnas = columnas[:-1]
    anchos = anchos_de(columnas)
    if len(anchos) == 1:
        anchos = [min(anchos[0], ancho)]
    salida = []
    for fila in filas:
        crudas = []
        for clave, _, _ in columnas:
            valor = fila.get(clave, "")
            crudas.append(list(valor) if isinstance(valor, (list, tuple)) else [valor])
        alto = max((len(c) for c in crudas), default=1) or 1
        for i in range(alto):
            celdas = []
            for (_, _, alinea), ancho_col, lineas in zip(columnas, anchos, crudas):
                texto = cortar(lineas[i] if i < len(lineas) else "",
                               ancho_col, modo=modo)
                relleno = " " * max(0, ancho_col - ancho_visible(texto))
                celdas.append(relleno + texto if alinea == ">" else texto + relleno)
            salida.append(rstrip_visible(separador.join(celdas)))
    return salida
