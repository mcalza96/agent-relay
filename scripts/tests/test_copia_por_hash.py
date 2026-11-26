#!/usr/bin/env python3
"""COPIA-POR-HASH: una ruta que existe en gestión y en la rama solo es copia si el contenido es igual.

2026-11-26 (M-4220, dueño: «sí al hash»): TOPES-CONFIG declara `.agent-relay/config.toml`
del repo ([topes]) y la gestión tiene su propio archivo en la misma ruta ([roles.po]);
`_sin_copias_de_gestion` comparaba solo la existencia y rechazaba la entrega.

Candados (unitarios, `git` inyectado):
1. Misma ruta y mismo blob: sigue rechazada como copia.
2. Misma ruta y blob distinto: no es copia.
3. Ruta borrada en la rama (ls-tree vacío): no es copia.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from dw import entrega  # noqa: E402

RUTA = ".agent-relay/config.toml"


class CopiaPorHashTest(unittest.TestCase):
    def entregar(self, blob_rama):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp, "gestion") / RUTA).parent.mkdir(parents=True)
            (Path(tmp, "gestion") / RUTA).write_text("[roles.po]\n")
            respuestas = {"diff": RUTA, "ls-tree": blob_rama, "hash-object": "b" * 40}
            with mock.patch.object(entrega, "git", lambda _p, cmd, *a: respuestas[cmd]):
                return entrega._sin_copias_de_gestion(
                    {"project": os.path.join(tmp, "repo"), "gestion": os.path.join(tmp, "gestion"),
                     "base": "c" * 40}, "d" * 40)

    def test_mismo_blob_es_copia(self):
        with self.assertRaisesRegex(ValueError, "copias de archivos de gestión"):
            self.entregar("b" * 40)

    def test_blob_distinto_no_es_copia(self):
        self.assertIsNone(self.entregar("a" * 40))

    def test_borrado_en_la_rama_no_es_copia(self):
        self.assertIsNone(self.entregar(""))


if __name__ == "__main__":
    unittest.main()
