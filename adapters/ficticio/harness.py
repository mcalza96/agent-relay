"""Harness ficticio: el puerto completo en memoria (paso 2 HARNESS-PUERTO).

Especificacion ejecutable de la politica: contra el corre la bateria del
contrato (turno trabado, pregunta colgada, sesion muerta, reap) sin ningun
proceso real. El nucleo la usa en sus tests; los adapters reales la usan
como referencia de semantica. Nada aqui toca red, disco del harness ni
subprocesos: todo el estado vive en la instancia.

Los controles solo para tests (`terminar`, `simular_pregunta` y
`simular_herramienta`) viven en la subclase `scripts/tests/doble_ficticio.py`:
son del doble, no primitivas del puerto, y por eso no se definen aqui.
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
# FRONTERA-UNICA: marcas propias (el nombre del directorio ya cubre «ficticio»).
MARCAS = ()
VARIABLES_SESION = ("FICTICIO_SESSION_ID",)


def sesion_actual():
    sid = (os.environ.get(VARIABLES_SESION[0]) or "").strip()
    return ("ficticio", sid) if sid else None


def proceso_sesion(**kw):
    return None  # doble en memoria: sin proceso real que confirme identidad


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
        self._contextos: dict = {}
        self._compactados: list = []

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

    # -- compactar --------------------------------------------------------
    def contexto(self, sid: str) -> int | None:
        puerto.exigir(self._capacidades, puerto.COMPACTAR, "contexto")
        return self._contextos.get(sid)

    def compactar(self, sid: str) -> bool:
        puerto.exigir(self._capacidades, puerto.COMPACTAR, "compactar")
        self._viva(sid)
        self._compactados.append(sid)
        return True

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
