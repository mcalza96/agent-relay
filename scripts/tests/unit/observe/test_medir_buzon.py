"""MEDIR-BUZON: un lector, conteos exactos y solo lectura.

Candados: 6 mensajes de 3 emisores en 2 días (2 del archivo mensual) con
conteos exactos; 3acks en un minuto + 1 en otro = 2 lotes; 50 % citados;
rol sin buzón sale 2 sin tabla; archivos byte a byte iguales; observa_ack
sigue devolviendo lo mismo tras extraer el lector.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import observe.measure as medir  # noqa: E402
import observe.observe as observa  # noqa: E402

CABECERA = """# Inbox of {pm}

| Id | From | Sent | Message | Read |
|---|---|---|---|---|
"""


def fila(mid, sender, sent, text, read="unread"):
    return inbox.Message(mid, sender, sent, text, read).row() + "\n"


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = self.tmp.name
        self.raiz = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.raiz, "archivo"))
        self._escribir("claude.md", CABECERA.format(pm="claude") + "".join([
            fila("M-1", "check", "2026-11-25 09:00 -0300", "[aviso] uno",
                 "2026-11-25 09:01 -0300"),
            fila("M-2", "check", "2026-11-25 09:02 -0300", "[aviso] dos",
                 "2026-11-25 09:01 -0300"),
            fila("M-3", "PM-alpha", "2026-11-25 10:00 -0300", "[encargo] tres",
                 "2026-11-25 09:01 -0300"),
            fila("M-4", "PM-beta", "2026-11-26 11:00 -0300", "[reporte] cuatro",
                 "2026-11-26 11:07 -0300"),
        ]))
        self._escribir("archivo/claude-2026-11.md", CABECERA.format(pm="claude") + "".join([
            fila("M-5", "PM-alpha", "2026-11-26 12:00 -0300", "[encargo] cinco"),
            fila("M-6", "PM-beta", "2026-11-26 13:00 -0300", "[respuesta] seis"),
        ]))
        # Envío del buzón medido a OTRO buzón dentro de la ventana: cita 3 de 6.
        self._escribir("PM-alpha.md", CABECERA.format(pm="PM-alpha") +
                       fila("M-100", "claude", "2026-11-25 11:00 -0300",
                            "[encargo] mira M-1, M-3 y M-5", "2026-11-25 11:05 -0300"))

    def _escribir(self, rel, texto):
        with open(os.path.join(self.raiz, rel), "w", encoding="utf-8") as f:
            f.write(texto)

    def medir(self, **extra):
        return medir.medir_buzon(self.gestion, "claude", "2026-11-25", "2026-11-27", **extra)

    def archivos(self):
        return {os.path.relpath(os.path.join(r, f), self.raiz):
                open(os.path.join(r, f), "rb").read()
                for r, _, fs in os.walk(self.raiz) for f in fs}


class TestConteos(Base):
    def test_por_dia_emisor_y_etiqueta_suman_seis(self):
        r = self.medir()
        self.assertEqual({d: m["mensajes"] for d, m in r["por_dia"].items()},
                         {"2026-11-25": 3, "2026-11-26": 3})
        self.assertEqual(r["total"]["mensajes"], 6)
        filas = r["por_emisor_etiqueta_clase"]
        por_emisor = {}
        por_etiqueta = {}
        for f in filas:
            por_emisor[f["emisor"]] = por_emisor.get(f["emisor"], 0) + f["mensajes"]
            por_etiqueta[f["etiqueta"]] = por_etiqueta.get(f["etiqueta"], 0) + f["mensajes"]
        self.assertEqual(por_emisor, {"check": 2, "PM-alpha": 2, "PM-beta": 2})
        self.assertEqual(por_etiqueta,
                         {"aviso": 2, "encargo": 2, "reporte": 1, "respuesta": 1})
        self.assertEqual(sum(f["mensajes"] for f in filas), 6)

    def test_archivo_mensual_cuenta(self):
        msgs = observa.lee_buzon(self.gestion, "claude")
        self.assertEqual([m.id for m in msgs],
                         ["M-1", "M-2", "M-3", "M-4", "M-5", "M-6"])

    def test_caracteres_y_tokens(self):
        r = self.medir()
        esperado = sum(len(m.text) for m in observa.lee_buzon(self.gestion, "claude"))
        self.assertEqual(r["total"]["caracteres"], esperado)
        self.assertEqual(r["total"]["tokens"], esperado // 4)


class TestLotesYCitados(Base):
    def test_tres_acks_igual_minuto_y_uno_otro_son_dos_lotes(self):
        r = self.medir()
        self.assertEqual(r["total"]["lotes_ack"], 2)
        self.assertEqual([m["lotes_ack"] for m in r["por_dia"].values()], [1, 1])

    def test_citados_por_m_nnn_en_envio_a_otro_buzon(self):
        r = self.medir()
        self.assertEqual(r["citados"], {"n": 3, "de": 6, "pct": 50})

    def test_clase_sin_marca(self):
        r = self.medir()
        self.assertTrue(all(f["clase"] == "sin clase"
                            for f in r["por_emisor_etiqueta_clase"]))

    def test_clase_con_marca(self):
        self._escribir("claude.md", CABECERA.format(pm="claude") +
                       fila("M-7", "check", "2026-11-27 09:00 -0300",
                            "[aviso] clase=firma marcada"))
        r = self.medir()
        clases = {f["clase"] for f in r["por_emisor_etiqueta_clase"]}
        self.assertIn("firma", clases)
        self.assertIn("sin clase", clases)


class TestCli(Base):
    def test_rol_sin_buzon_sale_2_y_no_imprime_tabla(self):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = medir.main(["buzon", self.gestion, "--rol", "rol-inexistente",
                             "--desde", "2026-11-25"])
        self.assertEqual(rc, 2)
        self.assertEqual(out.getvalue(), "")
        self.assertIn("sin buzón declarado", err.getvalue())

    def test_buzon_explicito_y_json(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = medir.main(["buzon", self.gestion, "--buzon", "claude",
                             "--desde", "2026-11-25", "--hasta", "2026-11-27",
                             "--json"])
        self.assertEqual(rc, 0)
        r = json.loads(out.getvalue())
        self.assertEqual(r["buzon"], "claude")
        self.assertEqual(r["total"]["mensajes"], 6)
        self.assertEqual(r["citados"]["pct"], 50)

    def test_texto_incluye_tabla_y_total(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            medir.main(["buzon", self.gestion, "--buzon", "claude",
                        "--desde", "2026-11-25"])
        texto = out.getvalue()
        self.assertIn("buzón: claude", texto)
        self.assertIn("por emisor / etiqueta / clase:", texto)
        self.assertIn("citados: 3/6 (50%)", texto)


class TestSoloLectura(Base):
    def test_archivos_byte_a_byte_iguales(self):
        antes = self.archivos()
        self.medir()
        self.assertEqual(self.archivos(), antes)

    def test_cli_no_escribe(self):
        antes = self.archivos()
        with contextlib.redirect_stdout(io.StringIO()):
            medir.main(["buzon", self.gestion, "--buzon", "claude",
                        "--desde", "2026-11-25", "--json"])
        self.assertEqual(self.archivos(), antes)

    def test_observa_ack_tras_extraer_lector(self):
        r = observa.observa_ack(self.gestion)
        self.assertEqual(r["claude"]["n"], 4)  # 4 mensajes con sello de lectura
        self.assertEqual(r["PM-alpha"]["n"], 1)


if __name__ == "__main__":
    unittest.main()
