"""REGISTROS-LECTOR-UNICO: catálogo, lectura completa e incremental de registros.

Candados:
- rojo sin el fix: `resumir` con línea rota (en test_costo_fondo) y zombis en
  `inbox` (en test_dream_observa) viven en sus archivos de origen.
- acá: catálogo único, línea rota que no vacía el resto, tres zonas horarias,
  cursor por bytes (0 aperturas/0 bytes sin cambios; solo lo nuevo al crecer),
  reanclaje tras recorte/rename/compactado, línea a medio escribir y `desde`.
- punto único: los lectores migrados no abren archivos por nombre; la lista de
  pendientes (lectores congelados fuera de alcance) solo puede achicarse.
"""
import ast
import inspect
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.records as registros  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

NOMBRES = frozenset({
    "gates", "gate-cola", "metricas", "tokens", "costo-fondo", "carga", "reap",
    "aprobaciones", "wakes", "ticks", "bloqueos", "wake-bloqueos",
    "zombis", "vigilante",
})
# Lectores de registros congelados (Fuera de alcance del ticket). Esta lista
# SOLO puede achicarse: retirar una fila exige migrar ese lector a `registros`.
PENDIENTES = frozenset({
    "scripts/messaging/mailbox.py", "scripts/wakeup/wake_core.py", "scripts/wakeup/sessions.py",
    "scripts/observe/compare_harness.py", "adapters/opencode/harness.py",
})


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox"))

    def escribir(self, nombre, texto):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(texto)
        return path

    def jsonl(self, nombre, filas, rota=None):
        lineas = [json.dumps(f) for f in filas]
        if rota:
            lineas.insert(rota, "{linea rota")
        return self.escribir(nombre, "\n".join(lineas) + "\n")


class AbridorContado:
    """Abridor inyectado: cuenta aperturas y bytes leídos (sin medir tiempo)."""

    def __init__(self):
        self.aperturas = 0
        self.bytes_leidos = 0

    def __call__(self, path, modo="rb", *args, **kwargs):
        self.aperturas += 1
        f = open(path, modo, *args, **kwargs)

        class Contador:
            def __init__(self, real, padre):
                self._real, self._padre = real, padre

            def read(self, n=-1):
                datos = self._real.read(n)
                self._padre.bytes_leidos += len(datos)
                return datos

            def seek(self, *a, **k):
                return self._real.seek(*a, **k)

            def __enter__(self):
                self._real.__enter__()
                return self

            def __exit__(self, *a):
                return self._real.__exit__(*a)

        return Contador(f, self)


class CatalogoTest(unittest.TestCase):
    def test_catalogo_es_el_unico_y_tiene_los_14(self):
        self.assertEqual(set(registros.REGISTROS), NOMBRES)

    def test_rutas_relativas_a_la_gestion(self):
        esperado = {
            "gates": ".sesiones/gates.jsonl",
            "gate-cola": ".sesiones/gate-cola.jsonl",
            "metricas": ".sesiones/metricas.jsonl",
            "tokens": ".sesiones/tokens.jsonl",
            "costo-fondo": ".sesiones/costo-fondo.jsonl",
            "carga": ".sesiones/carga.jsonl",
            "reap": ".sesiones/reap.jsonl",
            "aprobaciones": ".sesiones/aprobaciones.jsonl",
            "wakes": "inbox/.wakes.log",
            "ticks": "inbox/.lanzar/tick.log",
            "bloqueos": "inbox/.bloqueos.log",
            "wake-bloqueos": "inbox/.wake-bloqueos.log",
            "zombis": "inbox/.zombis-pty.log",
            "vigilante": "inbox/.vigilante-turnos.log",
        }
        for nombre, ruta in esperado.items():
            self.assertEqual(registros.REGISTROS[nombre].ruta, ruta)

    def test_retencion_declarada(self):
        self.assertEqual(registros.REGISTROS["costo-fondo"].retencion, "recorte")
        self.assertEqual(registros.REGISTROS["wakes"].retencion, "recorte")
        self.assertEqual(registros.REGISTROS["gates"].retencion, "append")

    def test_zombis_y_vigilante_estan_en_inbox(self):
        for nombre in ("zombis", "vigilante"):
            self.assertTrue(
                registros.REGISTROS[nombre].ruta.startswith("inbox/"))

    def test_cada_jsonl_declara_el_sello_que_escribe_su_productor(self):
        # (archivo del productor, campo del sello, fila de muestra que escribe).
        # La muestra es la forma real de la fila: `gate-cola` trae
        # `encolado_ts` y `aprobaciones` trae `fecha`, no `ts`. Rojo sin el fix.
        muestras = {
            "gates": ("gate/runner.py", "inicio",
                      {"inicio": "2026-11-25T10:00:00-03:00"}),
            "gate-cola": ("gate/queue.py", "encolado_ts",
                          {"encolado_ts": 1_700_000_000.0}),
            "metricas": (script("archivo_sesiones"), "fin",
                         {"inicio": "2026-11-25T10:00:00-03:00",
                          "duracion_s": 42,
                          "fin": "2026-11-25T10:00:42-03:00"}),
            "tokens": ("observe/observe_devs.py", "ts",
                       {"ts": "2026-11-25T10:00:00-03:00"}),
            "costo-fondo": (script("costo_fondo"), "inicio_s",
                            {"inicio_s": 1_700_000_000.0}),
            "carga": (script("carga"), "ts",
                      {"ts": "2026-11-25T10:00:00-03:00"}),
            "reap": (script("wake_nucleo"), "ts", {"ts": 1_700_000_000.0}),
            "aprobaciones": ("worktree/approvals.py", "fecha",
                             {"fecha": "2026-11-25T10:00:00-03:00"}),
        }
        for nombre, esp in registros.REGISTROS.items():
            if esp.formato != "jsonl":
                continue
            self.assertIn(nombre, muestras, nombre)
            productor, campo, fila = muestras[nombre]
            self.assertEqual(esp.sello, campo, nombre)
            self.assertIn(campo, fila, nombre)
            with open(os.path.join(HERE, "..", productor),
                      encoding="utf-8") as f:
                self.assertIn('"%s"' % campo, f.read(), productor)


class LecturaTest(Base):
    def test_linea_rota_no_vacia_el_resto(self):
        filas = [{"tarea": "tick", "inicio_s": 1_700_000_000.0 + i}
                 for i in range(10)]
        self.jsonl("costo-fondo", filas, rota=5)
        lec = registros.leer(self.gestion, "costo-fondo")
        self.assertEqual(len(lec.eventos), 10)
        self.assertEqual(lec.rotas, 1)

    def test_evento_normalizado(self):
        self.jsonl("gates", [{"inicio": "2026-11-19T17:24:07-03:00",
                              "resultado": "ok"}])
        evt = registros.leer(self.gestion, "gates").eventos[0]
        self.assertEqual(evt["fuente"], "gates")
        self.assertEqual(evt["resultado"], "ok")
        self.assertIsInstance(evt["t"], float)
        self.assertGreater(evt["t"], 0)

    def test_gestion_inexistente_falla_en_voz_alta(self):
        with self.assertRaises(ValueError):
            registros.leer(os.path.join(self.tmp.name, "no-existe"), "gates")

    def test_registro_ausente_es_vacio_y_no_falla(self):
        lec = registros.leer(self.gestion, "gates")
        self.assertTrue(lec.ausente)
        self.assertEqual(lec.eventos, [])
        self.assertEqual(lec.rotas, 0)

    def test_tres_zonas_horarias_mismo_epoch(self):
        a = registros.epoch("2026-11-18T14:54:00Z")
        b = registros.epoch("2026-11-18 11:54 -0300")
        c = registros.epoch("2026-11-18T11:54:00-03:00")
        self.assertIsNotNone(a)
        self.assertEqual(a, b)
        self.assertEqual(b, c)

    def test_texto_de_registro_de_lineas(self):
        self.escribir("zombis", "2026-11-20T10:00:00-03:00 zombis=15\n")
        texto = registros.texto(self.gestion, "zombis")
        self.assertIn("zombis=15", texto)
        self.assertIsNone(registros.texto(self.gestion, "vigilante"))

    def test_filas_jsonl_es_la_base_del_alias(self):
        self.jsonl("gates", [{"inicio": "2026-11-19T17:24:07-03:00"}])
        self.assertEqual(len(registros.filas_jsonl(self.gestion, "gates")), 1)

    def test_fila_vieja_sin_fin_usa_inicio_mas_duracion(self):
        inicio = "2026-11-25T10:00:00-03:00"
        self.jsonl("metricas", [
            {"inicio": inicio, "duracion_s": 42, "rol": "dev"},
            {"inicio": inicio, "duracion_s": 42, "rol": "dev",
             "fin": "2026-11-25T11:00:00-03:00"},
        ])
        eventos = registros.leer(self.gestion, "metricas").eventos
        self.assertEqual(eventos[0]["t"], registros.epoch(inicio) + 42)
        # La fila que ya trae `fin` usa el cierre escrito, no la suma vieja.
        self.assertEqual(eventos[1]["t"],
                         registros.epoch("2026-11-25T11:00:00-03:00"))


class WakesTest(Base):
    def test_parser_de_wakes_compartido(self):
        texto = ("2026-11-18 11:53 -0300 PO woke ses_a for M-1 M-2\n"
                 "2026-11-18 11:54 -0300 claude skipped: x\n"
                 "rota\n")
        evs = registros.analizar_wakes(texto)
        self.assertEqual([e["buzon"] for e in evs if e["woke"]], ["PO"])
        self.assertEqual([e["ids"] for e in evs if e["woke"]][0], ["M-1", "M-2"])
        self.assertEqual([e["tipo"] for e in evs if e["valida"] and not e["woke"]],
                         ["claude/skipped:"])
        self.assertEqual(sum(1 for e in evs if not e["valida"]), 1)

    def test_wakes_incluye_el_archivo(self):
        self.escribir("wakes", "2026-11-18 11:53 -0300 PO woke s for M-1\n")
        archivo = os.path.join(self.gestion, "inbox", "archivo")
        os.makedirs(archivo, exist_ok=True)
        with open(os.path.join(archivo, "wakes-2026-10.log"), "w",
                  encoding="utf-8") as f:
            f.write("2026-10-01 11:53 -0300 PM-a woke s2 for M-9\n")
        pares = [(e["buzon"], e["ids"])
                 for e in registros.wakes(self.gestion) if e["woke"]]
        self.assertEqual(pares, [("PM-a", ["M-9"]), ("PO", ["M-1"])])


class CursorTest(Base):
    def _lineas(self, base=1_700_000_000.0, n=5):
        return [{"tarea": "tick", "inicio_s": base + i, "duracion_ms": 100.0,
                 "resultado": "hizo"} for i in range(n)]

    def test_refresco_sin_cambios_no_abre_ni_lee(self):
        self.jsonl("costo-fondo", self._lineas())
        abridor = AbridorContado()
        cur = registros.Cursor(self.gestion, "costo-fondo", abrir=abridor)
        abridor.aperturas = abridor.bytes_leidos = 0
        lec = cur.leer()
        self.assertEqual(lec.eventos, [])
        self.assertEqual(abridor.aperturas, 0)
        self.assertEqual(abridor.bytes_leidos, 0)

    def test_con_k_lineas_nuevas_solo_lee_esos_bytes(self):
        self.jsonl("costo-fondo", self._lineas(n=3))
        abridor = AbridorContado()
        cur = registros.Cursor(self.gestion, "costo-fondo", abrir=abridor)
        ruta = registros.ruta(self.gestion, "costo-fondo")
        nuevas = [{"tarea": "tick", "inicio_s": 1_700_000_010.0 + i,
                   "duracion_ms": 1.0, "resultado": "hizo"} for i in range(2)]
        annex = "\n".join(json.dumps(f) for f in nuevas) + "\n"
        with open(ruta, "a", encoding="utf-8") as f:
            f.write(annex)
        abridor.aperturas = abridor.bytes_leidos = 0
        lec = cur.leer()
        self.assertEqual(len(lec.eventos), 2)
        self.assertEqual(abridor.bytes_leidos, len(annex.encode("utf-8")))

    def test_linea_a_medio_escribir_no_se_entrega(self):
        ruta = self.jsonl("costo-fondo", self._lineas(n=2))
        cur = registros.Cursor(self.gestion, "costo-fondo")
        nueva = json.dumps({"tarea": "tick", "inicio_s": 1_700_000_020.0,
                            "duracion_ms": 1.0, "resultado": "hizo"})
        with open(ruta, "a", encoding="utf-8") as f:
            f.write(nueva)  # sin \n final
        self.assertEqual(cur.leer().eventos, [])
        with open(ruta, "a", encoding="utf-8") as f:
            f.write("\n")
        self.assertEqual(len(cur.leer().eventos), 1)

    def test_reanclar_tras_recorte(self):
        ruta = self.jsonl("bloqueos", [], rota=None)
        lineas = ["2026-11-20T10:00:0%02d-03:00 ses_a \"x\" sleep-umbral\n" % i
                  for i in range(6)]
        with open(ruta, "w", encoding="utf-8") as f:
            f.writelines(lineas)
        cur = registros.Cursor(self.gestion, "bloqueos")
        self.assertEqual(cur.leer().eventos, [])
        nuevas = ["2026-11-20T10:01:0%02d-03:00 ses_b \"y\" sleep-umbral\n" % i
                  for i in range(3)]
        with open(ruta, "w", encoding="utf-8") as f:
            f.writelines(lineas[-2:] + nuevas)  # recorte + nuevas
        entrega = [e["texto"] for e in cur.leer().eventos]
        self.assertEqual(entrega, [l.rstrip("\n") for l in nuevas])

    def test_reanclar_tras_rename(self):
        ruta = self.jsonl("bloqueos", [], rota=None)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("2026-11-20T10:00:00-03:00 ses_a \"x\" sleep-umbral\n")
        cur = registros.Cursor(self.gestion, "bloqueos")
        tmp = ruta + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            f.write("2026-11-20T10:00:00-03:00 ses_a \"x\" sleep-umbral\n"
                    "2026-11-20T10:01:00-03:00 ses_b \"y\" kill-ajeno\n")
        os.replace(tmp, ruta)
        entrega = [e["texto"] for e in cur.leer().eventos]
        self.assertEqual(entrega,
                         ["2026-11-20T10:01:00-03:00 ses_b \"y\" kill-ajeno"])

    def test_reanclar_tras_compactado_en_el_lugar(self):
        ruta = self.jsonl("bloqueos", [], rota=None)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("2026-11-20T10:00:00-03:00 ses_a \"x\" sleep-umbral\n"
                    "2026-11-20T10:00:01-03:00 ses_a \"x\" sleep-umbral\n")
        cur = registros.Cursor(self.gestion, "bloqueos")
        with open(ruta, "w", encoding="utf-8") as f:  # mismo tamaño, otra firma
            f.write("2026-11-20T10:00:01-03:00 ses_a \"x\" sleep-umbral\n"
                    "2026-11-20T10:02:00-03:00 ses_b \"y\" kill-ajeno\n")
        entrega = [e["texto"] for e in cur.leer().eventos]
        self.assertEqual(entrega,
                         ["2026-11-20T10:02:00-03:00 ses_b \"y\" kill-ajeno"])

    def test_desde_entrega_la_ventana_fria(self):
        self.escribir("bloqueos", "\n".join([
            "2026-11-20T09:00:00-03:00 ses_a \"x\" sleep-umbral",
            "2026-11-20T10:00:00-03:00 ses_b \"y\" kill-ajeno",
            "2026-11-20T11:00:00-03:00 ses_c \"z\" question",
        ]) + "\n")
        desde = registros.epoch("2026-11-20T10:00:00-03:00")
        cur = registros.Cursor(self.gestion, "bloqueos", desde=desde)
        entrega = [e["texto"] for e in cur.leer().eventos]
        self.assertEqual(len(entrega), 2)
        self.assertIn("kill-ajeno", entrega[0])
        self.assertIn("question", entrega[1])
        self.assertEqual(cur.leer().eventos, [])

    def test_fila_vieja_al_final_no_deja_ciego_el_desde(self):
        # Tres filas dentro de la ventana y una última anterior a `desde`:
        # el ancla no puede caer en la cola desordenada. Rojo hoy: entrega 0.
        base = 1_700_000_000.0
        filas = [
            {"tarea": "tick", "inicio_s": base + 2, "resultado": "a"},
            {"tarea": "tick", "inicio_s": base + 3, "resultado": "b"},
            {"tarea": "tick", "inicio_s": base + 4, "resultado": "c"},
            {"tarea": "tick", "inicio_s": base - 3600, "resultado": "vieja"},
        ]
        self.jsonl("costo-fondo", filas)
        cur = registros.Cursor(self.gestion, "costo-fondo", desde=base + 1)
        self.assertEqual([e["resultado"] for e in cur.leer().eventos],
                         ["a", "b", "c"])
        self.assertEqual(cur.leer().eventos, [])


class PuntoUnicoTest(unittest.TestCase):
    def test_lectores_migrados_no_abren_registros_por_nombre(self):
        import launcher.background_cost as costo_fondo
        import observe.dream as dream
        import observe.observe as observa
        import observe.dream_board as tablero_dream

        objetivo = [
            observa._contexto, dream._leer_filas, dream.gates_pmpo,
            dream.wakes_pmpo, costo_fondo.resumir, tablero_dream.recientes,
            tablero_dream.bloqueos,
        ]
        for fn in objetivo:
            src = inspect.getsource(fn)
            self.assertNotIn("open(", src, fn.__qualname__)
            self.assertNotIn("os.path.join", src, fn.__qualname__)
            self.assertTrue("registros" in src or "recientes" in src,
                            fn.__qualname__)

    def test_alias_de_firmas_es_el_punto_unico(self):
        import core.signatures as firmas
        self.assertIs(firmas._filas_jsonl, registros.filas_jsonl)

    def test_lista_de_pendientes_solo_achica(self):
        # Subconjunto estricto de los cinco lectores congelados del ticket.
        self.assertTrue(PENDIENTES <= frozenset({
            "scripts/messaging/mailbox.py", "scripts/wakeup/wake_core.py",
            "scripts/wakeup/sessions.py", "scripts/observe/compare_harness.py",
            "adapters/opencode/harness.py",
        }))
        for modulo in ("firmas", "observa", "dream", "tablero_dream",
                       "costo_fondo"):
            self.assertNotIn("scripts/%s.py" % modulo, PENDIENTES)

    def test_catalogo_no_nombre_al_harness(self):
        with open(registros.__file__, encoding="utf-8") as f:
            src = f.read()
        arbol = ast.parse(src)
        cadenas = {n.value for n in ast.walk(arbol)
                   if isinstance(n, ast.Constant) and isinstance(n.value, str)}
        self.assertFalse(any("harness" in s.lower() for s in cadenas))


if __name__ == "__main__":
    unittest.main()
