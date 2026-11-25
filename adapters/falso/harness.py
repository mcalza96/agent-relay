"""Harness falso: el puerto completo en memoria (paso 2 HARNESS-PUERTO).

Especificacion ejecutable de la politica: contra el corre la bateria del
contrato (turno trabado, pregunta colgada, sesion muerta, reap) sin ningun
proceso real. El nucleo la usa en sus tests; los adapters reales la usan
como referencia de semantica. Nada aqui toca red, disco del harness ni
subprocesos: todo el estado vive en la instancia.

Controles solo para tests (fuera del contrato): `terminar(sid)` marca la
sesion como muerta (solo el adapter real sabe si el proceso existe) y
`simular_pregunta(sid, texto)` abre un form (en un harness real las
preguntas nacen del turno en curso).
"""
from __future__ import annotations

import datetime
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import harness as puerto  # noqa: E402

MATRIZ = puerto.matriz(
    {puerto.ENTORNO: "HARNESS-MATRIZ-F2", puerto.PERMISOS_RESUME: "HARNESS-MATRIZ-F2",
     puerto.MODELO_POR_ROL: "HARNESS-MATRIZ-F2", puerto.CUOTA: "HARNESS-MATRIZ-F2",
     puerto.ANCLA_COMPACTACION: "HARNESS-MATRIZ-F2"},
    "scripts/tests/test_harness_contrato.py::TestFalsoPolitica (en memoria)")
# MCP-HUERFANOS: `liberar` verificado aparte (D-41: fuera del string
# compartido de matriz para no marcar como modificadas las demás capacidades).
MATRIZ[puerto.LIBERAR] = puerto.estado_verificado(
    puerto.FECHA_EVIDENCIA, "scripts/tests/test_mcp_huerfanos.py (en memoria)")
# F2 (nit PR 207): el puerto no reasigna estos atributos. MATRIZ son los
# estados declarados y CAPACIDADES la pertenencia (`puerto.verificadas`).
CAPACIDADES = puerto.verificadas(MATRIZ)
# FRONTERA-UNICA: marcas propias (el nombre del directorio ya cubre «falso»).
MARCAS = ()


def crear(root: str, capacidades=None):
    return Falso(root, capacidades)


def _ahora_iso() -> str:
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


class Falso(puerto.Harness):
    """Puerto en memoria con TODAS las capacidades."""

    CAPACIDADES = CAPACIDADES

    def __init__(self, root: str, capacidades=None):
        super().__init__(root, capacidades)
        self._n = 0
        self._sesiones: dict = {}
        self._preguntas: dict = {}
        self._archivo: dict = {}
        self._guard_en: set = set()
        self._liberados: list = []

    # -- test-only --------------------------------------------------------
    def terminar(self, sid: str) -> None:
        """Marca la sesion como muerta (doble del "proceso existe" del adapter real)."""
        self._sesion(sid)["viva"] = False

    def simular_pregunta(self, sid: str, texto: str, desde: str | None = None) -> str:
        """Abre un form en la sesion (doble de una pregunta nacida del turno)."""
        ses = self._sesion(sid)
        qid = f"q{len(self._preguntas.get(sid, [])) + 1}"
        self._preguntas.setdefault(sid, []).append(
            {"id": qid, "texto": texto, "desde": desde or _ahora_iso()})
        ses["cambio"] = _ahora_iso()
        return qid

    def simular_herramienta(self, sid: str, tool: str, inicio: str | None = None) -> dict:
        """Marca una herramienta en curso en el turno (doble del tool en running).

        `inicio` en iso (por defecto ahora): es el reloj del busy largo y del
        tope de 5 min de forms. Un turno nuevo (`enviar`) o un corte
        (`interrumpir`) la despeja, igual que en un harness real.
        """
        ses = self._sesion(sid)
        corrida = {"tool": tool, "inicio": inicio or _ahora_iso()}
        ses["turno"]["herramientas"].append(corrida)
        ses["cambio"] = _ahora_iso()
        return corrida

    # -- internas ---------------------------------------------------------
    def _sesion(self, sid: str) -> dict:
        try:
            return self._sesiones[sid]
        except KeyError:
            raise KeyError(f"sesion desconocida {sid!r}") from None

    def _viva(self, sid: str) -> dict:
        ses = self._sesion(sid)
        if not ses["viva"]:
            raise puerto.SesionMuerta(f"sesion muerta {sid!r}")
        return ses

    def _hijas(self, sid: str) -> list:
        return [otro for otro, ses in self._sesiones.items() if ses.get("padre") == sid]

    # -- basica -----------------------------------------------------------
    def sesiones(self, root: str) -> list:
        self._pide("sesiones", root)
        return [{"id": sid, "rol": s["rol"], "buzon": s["buzon"], "ticket": s["ticket"],
                 "padre": s["padre"], "directorio": s["directorio"]}
                for sid, s in self._sesiones.items() if s["viva"] and not s["archivada"]]

    def encontrar(self, root: str, buzon: str):
        self._pide("encontrar", root)
        for sid, s in self._sesiones.items():
            if s["viva"] and not s["archivada"] and s["buzon"] == buzon:
                return sid
        return None

    def estado(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.BASICA, "estado")
        ses = self._sesion(sid)
        nombre = "muerta" if not ses["viva"] else ("ocupada" if ses["ocupada"] else "inactiva")
        return {"estado": nombre, "desde": ses["cambio"]}

    def enviar(self, sid: str, texto: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        ses = self._viva(sid)
        if ses["archivada"]:
            raise puerto.SesionMuerta(f"sesion archivada {sid!r}")
        if ses["ocupada"]:
            raise puerto.SesionOcupada(f"sesion ocupada {sid!r}: el turno no se interfiere")
        ses["ocupada"] = True
        ses["turno"] = {"prompt": texto, "herramientas": [], "shell": [],
                        "cuando": _ahora_iso()}
        ses["cambio"] = _ahora_iso()
        return True

    def activas(self, root: str, entradas: list[dict]) -> list[dict]:
        """Cupo en memoria: regla común del puerto sobre el estado de la sesión."""
        return puerto.vivas_por_estado(self, root, entradas)

    # -- historial --------------------------------------------------------
    def ultimo_turno(self, sid: str) -> dict:
        puerto.exigir(self._capacidades, puerto.HISTORIAL, "ultimo_turno")
        return dict(self._sesion(sid)["turno"])

    # -- control de turno -------------------------------------------------
    def interrumpir(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.INTERRUMPIR, "interrumpir")
        ses = self._viva(sid)
        if not ses["ocupada"]:
            return False
        ses["ocupada"] = False
        ses["turno"]["herramientas"] = []
        ses["cambio"] = _ahora_iso()
        return True

    # -- preguntas --------------------------------------------------------
    def preguntas(self, sid: str) -> list:
        puerto.exigir(self._capacidades, puerto.PREGUNTAS, "preguntas")
        self._viva(sid)
        return [dict(p) for p in self._preguntas.get(sid, [])]

    def cancelar_pregunta(self, sid: str, qid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.PREGUNTAS, "cancelar_pregunta")
        self._viva(sid)
        antes = len(self._preguntas.get(sid, []))
        self._preguntas[sid] = [p for p in self._preguntas.get(sid, []) if p["id"] != qid]
        return len(self._preguntas[sid]) < antes

    # -- archivo y borrado ------------------------------------------------
    def archivar(self, sid: str, destino: str) -> str:
        puerto.exigir(self._capacidades, puerto.BORRAR, "archivar")
        self._sesion(sid)
        for s in [sid] + self._hijas(sid):
            self._sesiones[s]["archivada"] = True
            self._archivo.setdefault(destino, set()).add(s)
        return destino

    def borrar(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.BORRAR, "borrar")
        if sid not in self._sesiones:
            return False
        for s in [sid] + self._hijas(sid):
            self._sesiones.pop(s, None)
            self._preguntas.pop(s, None)
            for guardados in self._archivo.values():
                guardados.discard(s)
        return True

    # -- lanzamiento ------------------------------------------------------
    def lanzar(self, pedido: dict) -> str:
        puerto.exigir(self._capacidades, puerto.LANZAR, "lanzar")
        for clave in ("buzon", "rol", "ticket", "directorio", "prompt"):
            if not pedido.get(clave):
                raise ValueError(f"pedido sin {clave!r}")
        self._n += 1
        sid = f"falso-{self._n}"
        self._sesiones[sid] = {
            "rol": pedido["rol"], "buzon": pedido["buzon"], "ticket": pedido["ticket"],
            "padre": pedido.get("padre"), "directorio": pedido["directorio"],
            "ocupada": False, "viva": True, "archivada": False,
            "turno": {"prompt": "", "herramientas": [], "shell": [], "cuando": ""},
            "cambio": _ahora_iso(),
        }
        return sid

    # -- liberacion -------------------------------------------------------
    def liberar(self, sid: str, directorio: str):
        """Libera el estado de la sesion (en memoria: anota y suelta)."""
        puerto.exigir(self._capacidades, puerto.LIBERAR, "liberar")
        self._liberados.append((sid, directorio or ""))
        return f"liberado {sid} (en memoria)"

    # -- guard ------------------------------------------------------------
    def instalar_guard(self, repo: str):
        puerto.exigir(self._capacidades, puerto.GUARD, "instalar_guard")
        self._guard_en.add(os.path.abspath(repo))
        return sorted(self._guard_en)
