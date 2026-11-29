"""REANCLAR-POR-COLA: el cursor reancla leyendo solo la cola nueva.

Candado de rendimiento: con `ultimo_t` reciente, el reanclaje cuesta un bloque
(64 KB) más la cola, nunca el archivo entero. Candado de equivalencia: las
mismas entradas sobre recorte, rename y reescritura en el lugar. Tests unitarios:
sin procesos, solo archivos temporales.
"""
import inspect
import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../.."))
import registros  # noqa: E402


class AbridorContado:
    """Abridor inyectado: cuenta los bytes leídos sin medir tiempo."""

    def __init__(self):
        self.bytes_leidos = 0

    def __call__(self, path, modo="rb", *args, **kwargs):
        f = open(path, modo, *args, **kwargs)
        padre = self

        class Contador:
            def read(self, n=-1):
                datos = f.read(n)
                padre.bytes_leidos += len(datos)
                return datos

            def seek(self, *a, **k):
                return f.seek(*a, **k)

            def __enter__(self):
                f.__enter__()
                return self

            def __exit__(self, *a):
                return f.__exit__(*a)

        return Contador()


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.path = registros.ruta(self.gestion, "costo-fondo")

    def fila(self, ts, tag="x", relleno=0):
        return json.dumps({"inicio_s": float(ts), "tag": tag,
                           "relleno": "R" * relleno}, sort_keys=True)

    def escribir(self, filas, path=None):
        with open(path or self.path, "w", encoding="utf-8") as f:
            f.write("\n".join(filas) + "\n")

    def entrega(self, lec):
        return [(e["inicio_s"], e["tag"]) for e in lec.eventos]

    def cursor(self, abrir=None):
        return registros.Cursor(self.gestion, "costo-fondo", abrir=abrir)


class EquivalenciaTest(Base):
    """Mismos eventos en los tres disparadores del reanclaje."""

    def test_recorte(self):
        self.escribir([self.fila(t, "a", relleno=40) for t in (100, 101, 102)])
        cur = self.cursor()
        self.assertEqual(cur.ultimo_t, 102.0)
        self.escribir([self.fila(t, "b") for t in (101, 102, 103, 104)])
        self.assertLess(os.path.getsize(self.path), cur.offset)  # recorte real
        self.assertEqual(self.entrega(cur.leer()),
                         [(103.0, "b"), (104.0, "b")])

    def test_rename(self):
        self.escribir([self.fila(t, "a", relleno=40) for t in (100, 101, 102)])
        cur = self.cursor()
        tmp = self.path + ".tmp"
        self.escribir([self.fila(t, "b") for t in (101, 102, 103, 104)],
                      path=tmp)
        os.replace(tmp, self.path)  # inodo nuevo
        self.assertEqual(self.entrega(cur.leer()),
                         [(103.0, "b"), (104.0, "b")])

    def test_reescritura_en_el_lugar(self):
        self.escribir([self.fila(t, "a") for t in (100, 101)])
        cur = self.cursor()
        antes = os.path.getsize(self.path)
        self.escribir([self.fila(t, "b") for t in (100, 102)])
        self.assertEqual(os.path.getsize(self.path), antes)  # mismo tamaño
        os.utime(self.path, ns=(cur.mtime_ns + 1_000_000,
                                cur.mtime_ns + 1_000_000))
        self.assertEqual(self.entrega(cur.leer()), [(102.0, "b")])

    def test_sin_ancla_lee_el_archivo_completo(self):
        self.escribir([self.fila(t, "a") for t in (100, 101)])
        abridor = AbridorContado()
        cur = self.cursor(abrir=abridor)
        self.escribir([self.fila(t, "b") for t in (200, 201)])
        os.utime(self.path, ns=(cur.mtime_ns + 1_000_000,
                                cur.mtime_ns + 1_000_000))
        abridor.bytes_leidos = 0
        self.assertEqual(self.entrega(cur.leer()),
                         [(200.0, "b"), (201.0, "b")])
        self.assertEqual(abridor.bytes_leidos, os.path.getsize(self.path))


class BytesTest(Base):
    """El reanclaje con ancla reciente no lee 5 MB, solo un bloque + cola."""

    def test_cola_reciente_cuesta_un_bloque(self):
        plantilla = self.fila(1700000000, "x", relleno=70) + "\n"
        with open(self.path, "w", encoding="utf-8") as f:
            f.write(plantilla * (5 * 1024 * 1024 // len(plantilla)))
        abridor = AbridorContado()
        cur = self.cursor(abrir=abridor)
        self.assertEqual(cur.ultimo_t, 1700000000.0)
        nuevas = [self.fila(1700000001, "n"), self.fila(1700000002, "n")]
        annex = "\n".join(nuevas) + "\n"
        tmp = self.path + ".tmp"
        shutil.copyfile(self.path, tmp)
        with open(tmp, "a", encoding="utf-8") as f:
            f.write(annex)
        os.replace(tmp, self.path)  # rename: dispara _reanclar
        abridor.bytes_leidos = 0
        self.assertEqual(self.entrega(cur.leer()),
                         [(1700000001.0, "n"), (1700000002.0, "n")])
        self.assertLessEqual(abridor.bytes_leidos,
                             registros.BLOQUE + len(annex.encode("utf-8")))
        self.assertLess(abridor.bytes_leidos, os.path.getsize(self.path))

    def test_reanclar_delega_en_el_ayudante_por_bloques(self):
        self.assertIn("_leer_cola",
                      inspect.getsource(registros.Cursor._reanclar))
        self.assertIn("BLOQUE",
                      inspect.getsource(registros.Cursor._leer_cola))


if __name__ == "__main__":
    unittest.main()
