#!/usr/bin/env python3
"""Teclado de una tecla para el panel, con solo stdlib.

Unix pone la entrada en cbreak (`tty.setcbreak`) y espera con
`select.select` hasta `espera` segundos: una tecla despierta al instante y,
sin tecla, no gasta CPU. Windows consulta `msvcrt.kbhit` en tramos de 0,1 s.
`cerrar()` restaura la terminal y el bucle lo llama siempre en `finally`.

Los módulos y la entrada son inyectables para los candados: `teclas` entrega
teclas en orden sin tocar la terminal real.
"""
from __future__ import annotations

import sys
import time

from core.bridge import destino_de
from core.layout import MODULES

TRAMO_WINDOWS = 0.1
FLECHAS = {"A": "↑", "B": "↓", "C": "→", "D": "←"}
FLECHAS_WIN = {"M": "→", "K": "←", "H": "↑", "P": "↓"}
ENTER = ("\n", "\r")     # Unix y Windows, para expandir/contraer filas


def _modulo(nombre):
    try:
        return __import__(destino_de(nombre) if nombre in MODULES else nombre)
    except ImportError:
        return None


class Teclado:
    """`leer(espera)` da una tecla o None; `cerrar()` restaura la terminal."""

    def __init__(self, espera=2.0, *, entrada=None, termios=None, tty=None,
                 select=None, msvcrt=None, teclas=None, plataforma=None):
        self.espera = espera
        self.entrada = entrada
        self.plataforma = plataforma or sys.platform
        self._termios = termios if termios is not None else _modulo("termios")
        self._tty = tty if tty is not None else _modulo("tty")
        self._select = select if select is not None else _modulo("select")
        self._msvcrt = msvcrt if msvcrt is not None else _modulo("msvcrt")
        self._teclas = iter(teclas) if teclas is not None else None
        self._original = None
        self._fd = None
        self._activo = False
        self._disponible = True

    def activar(self):
        """Pone la entrada en cbreak (Unix). Idempotente."""
        if self._activo:
            return self
        self._activo = True
        if self._teclas is not None or self.plataforma.startswith("win"):
            return self
        try:
            self._fd = self.entrada.fileno() if self.entrada else sys.stdin.fileno()
            self._original = self._termios.tcgetattr(self._fd)
            self._tty.setcbreak(self._fd)
        except Exception:                 # termios.error no es OSError
            self._original = None
            self._disponible = False      # sin TTY: sigue el refresco, sin teclas
        return self

    def leer(self, espera=None):
        espera = self.espera if espera is None else espera
        if self._teclas is not None:
            return next(self._teclas, None)
        if not self._activo:
            self.activar()
        if not self._disponible:
            return None
        if self.plataforma.startswith("win"):
            return self._leer_windows(espera)
        return self._leer_unix(espera)

    def _leer_unix(self, espera):
        fd = self._fd
        if fd is None:
            return None
        try:
            listos, _, _ = self._select.select([fd], [], [], espera)
        except (OSError, ValueError):
            return None
        if not listos:
            return None
        dato = self._leer(1)
        if dato == "\x1b":
            self._select.select([fd], [], [], TRAMO_WINDOWS)
            cola = self._leer(2)
            return FLECHAS.get(cola[-1:], "\x1b") if cola else "\x1b"
        return dato

    def _leer(self, n):
        try:
            return (self.entrada.read(n) if self.entrada is not None
                    else sys.stdin.read(n))
        except (OSError, ValueError):
            return ""

    def _leer_windows(self, espera):
        if self._msvcrt is None:
            return None
        fin = time.monotonic() + espera
        while True:
            if self._msvcrt.kbhit():
                dato = self._msvcrt.getwch()
                if dato in ("\x00", "\xe0"):
                    dato = self._msvcrt.getwch()
                    return FLECHAS_WIN.get(dato, dato)
                return dato
            restante = fin - time.monotonic()
            if restante <= 0:
                return None
            time.sleep(min(TRAMO_WINDOWS, restante))

    def cerrar(self):
        """Restaura la terminal. Idempotente."""
        if self._original is not None and self._fd is not None:
            self._termios.tcsetattr(self._fd, self._termios.TCSADRAIN,
                                    self._original)
            self._original = None
        self._activo = False
