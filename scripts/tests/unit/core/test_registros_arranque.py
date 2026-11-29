"""PANEL-ARRANQUE: el arranque en frío lee solo la ventana, no el historial.

Candado D4 (determinista, en bytes y sin medir tiempo): con un registro de
varios días, el primer `leer()` de un `Cursor` con `desde` lee solo la cola
desde el ancla (la última fila anterior a la ventana) hasta el final: los
bytes de hoy más un bloque de holgura de 64 KB, nunca los días anteriores.
Se mide con abridor inyectable. Equivalencia: entrega TODOS los eventos de la
ventana, sin perder el primero de la medianoche, y el segundo `leer()` no
vuelve a abrir el archivo. Tests unitarios: sin procesos, sin reloj real.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../.."))
import registros  # noqa: E402

HOY = datetime.datetime(2026, 11, 25, 16, 0, 0,
                        tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
LINEAS_POR_DIA = 1000
RELLENO = 40
DESDE = HOY.replace(hour=0, minute=0, second=0, microsecond=0).timestamp()


class AbridorContado:
    """Abridor inyectable: cuenta bytes leídos, sin medir tiempo."""

    def __init__(self):
        self.bytes_leidos = 0
        self.aperturas = 0

    def __call__(self, path, modo="rb", *args, **kwargs):
        self.aperturas += 1
        real = open(path, modo, *args, **kwargs)
        padre = self

        class Contador:
            def read(self, n=-1):
                datos = real.read(n)
                padre.bytes_leidos += len(datos)
                return datos

            def seek(self, *a, **k):
                return real.seek(*a, **k)

            def __enter__(self):
                real.__enter__()
                return self

            def __exit__(self, *a):
                return real.__exit__(*a)

        return Contador()


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.path = registros.ruta(self.gestion, "gates")

    def fila(self, ts, dia, i):
        # Longitud fija: `i` siempre de 3 cifras, sello ISO de ancho constante.
        return json.dumps({"inicio": ts, "etapa": "entrega",
                           "ticket": f"{dia}-{i:03d}",
                           "relleno": "R" * RELLENO}, sort_keys=True)

    def escribir(self, dias):
        """Escribe los últimos `dias` días (el último es hoy).

        Devuelve (tamano_total, ancho_linea, offset_de_la_primera_fila_de_hoy).
        """
        inicio = HOY.replace(hour=0, minute=0, second=0, microsecond=0)
        lineas, pos, hoy_off, ancho = [], 0, None, None
        for dia in range(dias):
            dia_dt = inicio - datetime.timedelta(days=(dias - 1 - dia))
            if dia == dias - 1:
                hoy_off = pos
            for i in range(LINEAS_POR_DIA):
                ts = (dia_dt + datetime.timedelta(seconds=i)).isoformat()
                linea = self.fila(ts, dia, i)
                lineas.append(linea)
                ancho = len(linea.encode("utf-8")) + 1  # + salto de línea
                pos += ancho
        with open(self.path, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")
        return pos, ancho, hoy_off

    def arranque(self):
        abridor = AbridorContado()
        cur = registros.Cursor(self.gestion, "gates", desde=DESDE, abrir=abridor)
        return cur, abridor, cur.leer()


class ArranqueTest(Base):
    def test_lee_solo_la_ventana_mas_un_bloque(self):
        tamano, ancho, hoy_off = self.escribir(7)
        bytes_hoy = tamano - hoy_off
        _, abridor, lec = self.arranque()

        # Equivalencia: las 1000 filas de hoy, incluida la de medianoche.
        tickets = [e["ticket"] for e in lec.eventos]
        self.assertEqual(len(tickets), LINEAS_POR_DIA)
        self.assertEqual(tickets[0], "6-000")
        self.assertEqual(tickets[-1], f"6-{LINEAS_POR_DIA - 1:03d}")
        self.assertTrue(all(t.startswith("6-") for t in tickets))

        # Costo: la ventana más un bloque de holgura; nunca los 7 días.
        self.assertLessEqual(abridor.bytes_leidos, bytes_hoy + registros.BLOQUE)
        self.assertLess(abridor.bytes_leidos, tamano // 4)

    def test_cinco_dias_extra_no_cuestan_un_byte(self):
        # 2 y 7 días tienen ancla anterior a la ventana a la misma distancia
        # del final: los cinco días intermedios no cambian los bytes leídos.
        _, _, _ = self.escribir(2)
        _, corto, lec_corto = self.arranque()
        self.escribir(7)
        _, largo, lec_largo = self.arranque()

        self.assertEqual(lec_corto.eventos[0]["inicio"],
                         lec_largo.eventos[0]["inicio"])
        self.assertEqual(len(lec_corto.eventos), len(lec_largo.eventos))
        self.assertEqual(corto.bytes_leidos, largo.bytes_leidos)

    def test_segundo_refresco_no_relee(self):
        self.escribir(7)
        cur, abridor, _ = self.arranque()
        leidos = abridor.bytes_leidos
        self.assertEqual(cur.leer().eventos, [])
        self.assertEqual(abridor.bytes_leidos, leidos)
        self.assertEqual(abridor.aperturas, 1)

    def test_ultima_fila_vieja_no_ciega_la_ventana(self):
        # Una sesión escrita al cerrar con `inicio` de ayer se agrega al final
        # de hoy. El ancla debe caer antes de la primera fila de hoy, no en
        # esa cola: se entregan las 1000 de hoy y no se leen los dos días.
        tamano, ancho, hoy_off = self.escribir(2)
        bytes_hoy = tamano - hoy_off
        ayer = (HOY.replace(hour=0, minute=0, second=0, microsecond=0)
                - datetime.timedelta(days=1)).timestamp()
        vieja = json.dumps({"inicio": ayer, "etapa": "vieja",
                            "ticket": "vieja", "relleno": "R" * RELLENO})
        with open(self.path, "a", encoding="utf-8") as f:
            f.write(vieja + "\n")

        _, abridor, lec = self.arranque()
        tickets = [e["ticket"] for e in lec.eventos]
        self.assertEqual(tickets, [f"1-{i:03d}" for i in range(LINEAS_POR_DIA)])
        self.assertLessEqual(abridor.bytes_leidos, bytes_hoy + 2 * registros.BLOQUE)


if __name__ == "__main__":
    unittest.main()
