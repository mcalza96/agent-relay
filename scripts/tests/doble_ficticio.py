"""Subclase de pruebas del doble ficticio: los tres controles del puerto.

P6-A: `terminar`, `simular_pregunta` y `simular_herramienta` no son primitivas
del contrato, asi que no viven en `adapters/ficticio/harness.py` (alli solo
esta el puerto). Cada test carga su propia instancia del adapter y le agrega
estos controles con `con_controles(mod)`, sin importar modulos del nucleo.
"""
from __future__ import annotations

from types import SimpleNamespace


def con_controles(mod):
    """Devuelve el adapter con los controles, con la misma interfaz del módulo."""

    class ConControles(mod.Falso):
        def terminar(self, sid: str) -> None:
            """Marca la sesion como muerta (doble del "proceso existe" real)."""
            self._sesion(sid)["viva"] = False

        def simular_pregunta(self, sid: str, texto: str, desde: str | None = None) -> str:
            """Abre un form en la sesion (doble de una pregunta del turno)."""
            ses = self._sesion(sid)
            qid = f"q{len(self._preguntas.get(sid, [])) + 1}"
            self._preguntas.setdefault(sid, []).append(
                {"id": qid, "texto": texto, "desde": desde or mod._ahora_iso()})
            ses["cambio"] = mod._ahora_iso()
            return qid

        def simular_herramienta(self, sid: str, tool: str, inicio: str | None = None) -> dict:
            """Marca una herramienta en curso (doble del tool en running).

            `inicio` en iso (por defecto ahora): reloj del busy largo y del
            tope de 5 min de forms. Lo despejan `enviar` e `interrumpir`.
            """
            ses = self._sesion(sid)
            corrida = {"tool": tool, "inicio": inicio or mod._ahora_iso()}
            ses["turno"]["herramientas"].append(corrida)
            ses["cambio"] = mod._ahora_iso()
            return corrida

    vista = {nombre: getattr(mod, nombre) for nombre in dir(mod)
             if not nombre.startswith("__")}
    vista["Falso"] = ConControles

    def crear(root, capacidades=None):
        return ConControles(root, capacidades)

    vista["crear"] = crear
    return SimpleNamespace(**vista)
