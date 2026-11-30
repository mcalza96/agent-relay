#!/usr/bin/env python3
"""Refresco en segundo plano para `PanelPestanas`: el teclado nunca espera.

El hilo calcula la foto y la deja en `pestanas.fotos` con una asignación de una
sola referencia; el bucle dibuja siempre la última foto completa. Hay un solo
refresco a la vez y, al salir, se descarta sin esperar a que termine.
"""
from __future__ import annotations

import threading

INICIO = "\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H"
FIN = "\x1b[?25h\x1b[?1049l"


class RefrescoFondo:
    """Un refresco a la vez, en un hilo daemon que se descarta al salir."""

    def __init__(self, pestanas, reloj):
        self.pestanas = pestanas
        self.reloj = reloj
        self._cerrojo = threading.Lock()
        self._en_curso = False
        self._parado = False
        self._hilo = None

    def pedir(self) -> bool:
        """Lanza un refresco; si ya hay uno en curso, descarta la petición."""
        with self._cerrojo:
            if self._parado or self._en_curso:
                return False
            self._en_curso = True
        self._hilo = threading.Thread(target=self._refrescar, daemon=True)
        self._hilo.start()
        return True

    def _refrescar(self):
        try:
            self.pestanas.refresco(self.reloj())
        finally:
            with self._cerrojo:
                self._en_curso = False

    def detener(self):
        """Descarta el refresco en curso: gracia acotada, sin esperarlo."""
        with self._cerrojo:
            self._parado = True
        # El refresco en curso ya no anota nada al terminar: nadie escribe en
        # la gestión después de cerrar la terminal. El `join` acotado solo da
        # tiempo a soltar los manejadores; con un refresco de 2 s vuelve en 50 ms.
        self.pestanas.medir = False
        if self._hilo is not None:
            self._hilo.join(timeout=0.05)


def correr(pestanas, *, cada, limite, reloj, teclado, out, ancho,
           modo=None) -> int:
    """Bucle con teclado: dibuja la foto en memoria y refresca en el fondo."""
    out.write(INICIO)
    hecho = 0
    fondo = RefrescoFondo(pestanas, reloj)
    try:
        teclado.activar()
        fondo.pedir()
        while limite is None or hecho < limite:
            out.write("\x1b[H\x1b[2J" + pestanas.dibujar(ancho, modo) + "\n")
            out.flush()
            hecho += 1
            if limite is not None and hecho >= limite:
                break
            tecla = teclado.leer(cada * getattr(pestanas, "factor", 1))
            if tecla is None:
                fondo.pedir()      # venció el intervalo; con uno en curso, se descarta
            elif pestanas.cambiar(tecla) == "salir":
                break
            # La foto nueva ya reemplazó a la anterior en `pestanas.fotos`; el
            # próximo cuadro la dibuja sin tocar activa, fila ni abierta.
    except KeyboardInterrupt:
        pass
    finally:
        fondo.detener()
        teclado.cerrar()
        out.write(FIN)
        out.flush()
    return 0
