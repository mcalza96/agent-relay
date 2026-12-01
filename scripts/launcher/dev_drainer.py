"""Vigía del dev en su drenador (FONDO-A-EVENTOS parte 5, alcance de REAP-FUERA 1-2).

El nieto de `lanzar._detach_reap` drena la salida del dev hasta EOF: sabe en
qué instante termina y cuánto lleva callado. Aquí vive lo que antes hacía el
reap cada 10 min sobre todas las sesiones, ahora en el evento de cada dev:

- **Silencio** más allá de `dp_turno_sin_tokens_s` sin herramienta en curso:
  se interrumpe una vez. `opencode run` sale al interrumpir (medido el
  2026-11-26: rc=1, «Session interrupted: user»), así que no hay reintento
  que observar: el EOF que sigue avisa `[bloqueo]` al PM al tiro (decisión
  del dueño (a)). Un dev que produce salida nunca se corta (DRENADOR-PLAZO).
- **Herramienta larga:** callado con una herramienta corriendo más de
  `busy_largo_min`, se avisa al PO y al asistente una vez, sin cortar (antes
  `vigilar.avisar_busy_largo`).
- **EOF sin corte:** el aviso de dev terminado de siempre
  (`wake_nucleo.detectar_terminados` solo para esta sesión); un job pendiente
  se cita sin esperarlo (decisión (b)).

Al final, el tick suelto de ese buzón. Best-effort: nada de esto tumba al
drenador.
"""
from __future__ import annotations

import os
import sys

from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: _iso_a_ms bajó a capa 0
from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento

sys.path.insert(0, str(_paths.SCRIPTS))
import messaging.to_owner as al_dueno  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.projects as proyectos  # noqa: E402
import core.roles as roles  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


class Vigia:
    """Lo que el drenador avisa de un dev: `silencio()` en cada plazo callado, `eof()` al final."""

    def __init__(self, root: str, entry: dict, h, sid, ahora_ms=umbrales.ahora_ms):
        u = umbrales.leer(root)
        self.plazo_s, self._busy_min = u["dp_turno_sin_tokens_s"], u["busy_largo_min"]
        self._root, self._entry, self._h, self._sid, self._ahora = root, entry, h, sid, ahora_ms
        self._callado = 0
        self.cortado: str | None = None  # "corte" o "sin soporte": el EOF ya sabe qué decir
        self._avisadas: set = set()

    def _pm(self) -> str:
        return self._entry.get("pm") or roles.po(self._root)

    def _enviar(self, clase: str, texto: str, *, pm: str | None = None) -> None:
        try:
            ruteo.enviar(self._root, clase, "vigilante", texto, pm=pm)
        except Exception as e:
            wake_nucleo.log(self._root, "vigilante", f"aviso falló {self._sid()}: {e}")

    def silencio(self) -> None:
        self._callado += 1
        if self.cortado is not None:
            return
        sid, minutos = self._sid(), round(self._callado * self.plazo_s / umbrales.SEG_POR_MIN)
        try:
            turno = self._h.ultimo_turno(sid)
        except (puerto.NoSoportado, KeyError):
            return  # sin historial no se sabe si hay una herramienta: ante la duda no se toca
        herramientas = [x for x in (turno or {}).get("herramientas") or [] if isinstance(x, dict)]
        if herramientas:
            self._herramienta_larga(sid, herramientas)
            return
        try:
            self._h.interrumpir(sid)
        except puerto.NoSoportado:
            self.cortado = "sin soporte"
            self._enviar("tecnico", f"[bloqueo] {sid}: turno dev sin salida ({minutos} min) y este "
                                    "harness no soporta interrumpir. Revisa la sesión o reasígnala.",
                         pm=self._pm())
            wake_nucleo._registrar_vigilante(self._root, sid, self._callado * self.plazo_s,
                                             "bloqueo", "sin soporte interrumpir, avisado")
            return
        except Exception as e:
            wake_nucleo.log(self._root, "vigilante", f"corte falló {sid}: {e}")
            return
        self.cortado = "corte"
        wake_nucleo._registrar_vigilante(self._root, sid, self._callado * self.plazo_s,
                                         "corte", "interrumpido por el drenador")

    def _herramienta_larga(self, sid: str, herramientas: list) -> None:
        for herr in herramientas:
            inicio, tool = _fondo.iso_a_ms(herr.get("inicio")), herr.get("tool") or "desconocida"
            if inicio is None or (tool, inicio) in self._avisadas:
                continue
            mins = (self._ahora() - inicio) / umbrales.MS_POR_MIN
            if mins < self._busy_min:
                continue
            self._avisadas.add((tool, inicio))
            texto = (f"[bloqueo] {sid} ({self._pm()}): tool {tool} en running hace {mins:.0f} min"
                     f" (>{self._busy_min} min), el turno sigue busy. No se aborta: revisa la sesión.")
            for clase in ("decision", "al-dueno") if (
                    al_dueno.asistente(self._root) != roles.po(self._root)) else ("decision",):
                self._enviar(clase, texto)

    def eof(self) -> None:
        try:
            sid = self._sid()
            if self.cortado == "corte":
                self._enviar("tecnico", (
                    f"[bloqueo] {self._entry.get('ticket')} {sid}: turno dev sin salida "
                    f"{round(self._callado * self.plazo_s / umbrales.SEG_POR_MIN)} min; el drenador "
                    "lo interrumpió y el CLI terminó. Revisa la sesión o reasígnala; no hay reintento."),
                    pm=self._pm())
                wake_nucleo._registrar_vigilante(self._root, sid, self._callado * self.plazo_s,
                                                 "bloqueo", "EOF tras el corte")
            elif self.cortado is None and sid:
                ses = [{"id": sid, "buzon": self._pm(), "ticket": self._entry.get("ticket")}]
                wake_nucleo.detectar_terminados(self._h, self._root, candidatas={sid},
                                                sesiones=ses, esperar_job=False)
        except Exception as e:
            wake_nucleo.log(self._root, "vigilante", f"EOF falló: {e}")
        finally:
            proyectos.suelto("lanzar", self._root)
