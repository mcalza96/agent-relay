"""Cobertura del archivo: los tres harness entregan al MISMO chokepoint.

Doble por harness (opencode, claude, codex) con datos neutrales distintos:
nada de sqlite real, CLI ni red. El núcleo (`archivo_sesiones.archivar`) es el
único que escribe; aquí se comprueba que las tres filas de `metricas.jsonl`
tienen exactamente las claves canónicas, que cada sesión deja su `.gz` y que
un harness que NO archiva no deja fila (el viejo codex).
"""
import gzip
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-84B
from integracion import integracion  # noqa: E402  # RUST-84B

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.session_archive as archivo_sesiones  # noqa: E402

T0 = 1795019000000  # ms fijos: determinista en cualquier zona horaria


def neutral(sid, titulo, directorio, modelo, texto, herramienta, tokens):
    """Dato neutral con la forma que el núcleo espera de cualquier adapter."""
    return {
        "id": sid,
        "sesion": {
            "id": sid, "parent_id": None, "titulo": titulo,
            "directorio": directorio, "time_created": T0,
            "time_updated": T0 + 2000, "model": modelo,
            "tokens_input": None, "tokens_output": None,
            "tokens_reasoning": None, "tokens_cache_read": None,
        },
        "mensajes": [
            {"tipo": "user", "data": {"text": f"TO: PM-x {texto}"}},
            {"tipo": "assistant", "data": {
                "content": [{"type": "text", "text": "listo"},
                            {"type": "tool", "name": herramienta,
                             "state": {"input": {"command": "make test"},
                                       "metadata": {}, "content": []},
                             "time": {"created": T0 + 10,
                                      "completed": T0 + 1010}}],
                "model": modelo, "tokens": tokens,
                "time": {"created": T0, "firstToken": T0 + 20}}},
            {"tipo": "compaction", "data": {"status": "completed"}},
        ],
        "hijas": [], "padres": [],
    }


# Tres dobles, uno por harness: cada uno entrega su propio dato al chokepoint.
DATOS = (
    ("opencode", "ses-op", neutral(
        "ses-op", "dev T-A", "/x/.scrum-worktrees/proy/T-A--1", "m-open",
        "haz A", "bash", {"input": 100, "output": 20, "reasoning": 5,
                          "cache": {"read": 7}})),
    ("claude", "ses-cl", neutral(
        "ses-cl", "dev T-B", "/x/.scrum-worktrees/proy/T-B--1", "m-claude",
        "haz B", "Bash", {"input": 200, "output": 40, "reasoning": None,
                          "cache": {"read": None}})),
    ("codex", "ses-cx", neutral(
        "ses-cx", "dev T-C", "/x/.scrum-worktrees/proy/T-C--1", "m-codex",
        "haz C", "shell", {"input": 300, "output": 60, "reasoning": 15,
                           "cache": {"read": 9}})),
)


class _HarnessFalso:
    """El traductor de cada adapter, reducido a la llamada al núcleo."""

    def __init__(self, datos):
        self._datos = datos

    def archivar(self, sid, destino):
        raiz = os.path.dirname(os.path.abspath(destino))
        archivo_sesiones.archivar(self._datos, raiz, sid)
        return destino


class ArchivoCoberturaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "inbox"))
        # El adapter recibe un destino y el núcleo escribe bajo su raíz.
        self.destino = os.path.join(self.gestion, "archivo")

    def _filas(self):
        ruta = os.path.join(self.gestion, archivo_sesiones.DIR, "metricas.jsonl")
        if not os.path.exists(ruta):
            return []
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(linea) for linea in f if linea.strip()]

    def _archiva_los_tres(self):
        escritas = []
        for _, sid, datos in DATOS:
            escritas.append(_HarnessFalso(datos).archivar(sid, self.destino))
        self.assertEqual(escritas, [self.destino] * 3)
        return self._filas()

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_mismas_claves_canonicas_para_los_tres(self):
        filas = self._archiva_los_tres()
        self.assertEqual(len(filas), 3)
        for fila in filas:
            self.assertEqual(set(fila), set(archivo_sesiones.CAMPOS))
        # datos distintos de verdad, no la misma fila repetida
        self.assertEqual([f["gen_ai.conversation.id"] for f in filas],
                         ["ses-op", "ses-cl", "ses-cx"])
        self.assertEqual([f["gen_ai.request.model"] for f in filas],
                         ["m-open", "m-claude", "m-codex"])

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_cada_harness_deja_su_gz(self):
        filas = self._archiva_los_tres()
        self.assertEqual(len(filas), 3)
        for fila in filas:
            ruta = os.path.join(self.gestion, fila["archivo"])
            self.assertTrue(os.path.isfile(ruta), fila["archivo"])
            with gzip.open(ruta, "rt", encoding="utf-8") as gz:
                lineas = [json.loads(linea) for linea in gz if linea.strip()]
            sesiones = [l["fila"]["id"] for l in lineas
                        if l.get("tabla") == "sesion"]
            self.assertEqual(sesiones, [fila["gen_ai.conversation.id"]])

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_sin_llamar_al_nucleo_no_hay_fila_pero_el_nucleo_si_escribe(self):
        # Viejo codex: `archivar` no existía (o no escribía nada).
        class ViejoCodex:
            def archivar(self, sid, destino):
                return destino

        sid = "ses-viejo"
        self.assertEqual(ViejoCodex().archivar(sid, self.destino), self.destino)
        self.assertEqual(self._filas(), [])
        # El chokepoint, en cambio, sí deja su fila y su .gz.
        archivo_sesiones.archivar(
            neutral(sid, "dev T-V", "/x/p", "m-viejo", "haz V", "bash",
                    {"input": 1, "output": 1}),
            self.gestion, sid)
        filas = self._filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual(set(filas[0]), set(archivo_sesiones.CAMPOS))
        self.assertTrue(os.path.isfile(os.path.join(self.gestion, filas[0]["archivo"])))


if __name__ == "__main__":
    unittest.main()
