"""Candado de COMPARAR-HARNESS: tabla esperada sobre una gestión falsa.

Sin red, sin procesos y sin datos reales: dos harness inventados, tickets
conocidos y una fuente de tokens ausente que debe imprimir exactamente
``sin dato``. También verifica que solo cuentan pedidos de dev, que los
filtros funcionan y que el módulo no abre red ni lanza procesos.
"""
import ast
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import comparar_harness as ch  # noqa: E402


def _escribir(ruta, texto):
    os.makedirs(os.path.dirname(ruta), exist_ok=True)
    with open(ruta, "w", encoding="utf-8") as fh:
        fh.write(texto)


def _jsonl(filas):
    return "\n".join(json.dumps(f, ensure_ascii=False) for f in filas) + "\n"


class CompararHarnessTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        self.proyecto = os.path.join(tmp.name, "proyecto")
        os.makedirs(os.path.join(self.proyecto, "adapters"), exist_ok=True)

        pedidos = [
            {"pm": "PM-x", "ticket": "DELTA", "id": "DELTA--PM-x--1",
             "title": "dev DELTA [DELTA--PM-x--1]", "harness": "alfa", "session": "s1",
             "ts": "2026-11-01T00:00:00-03:00", "retry": False, "project": self.proyecto,
             "modelo": "modelo-a", "clase": "mejora", "diff": "pequeño"},
            {"pm": "PM-x", "ticket": "EPSILON", "id": "EPSILON--PM-x--2",
             "title": "dev EPSILON [EPSILON--PM-x--2]", "harness": "alfa", "session": "s2",
             "ts": "2026-11-02T00:00:00-03:00", "retry": True, "project": self.proyecto,
             "modelo": "modelo-a", "clase": "bug", "diff": "grande"},
            {"pm": "PM-x", "ticket": "ZETA", "id": "ZETA--PM-x--3",
             "title": "dev ZETA [ZETA--PM-x--3]", "harness": "beta", "session": "s3",
             "ts": "2026-11-03T00:00:00-03:00", "retry": False, "project": self.proyecto,
             "modelo": "modelo-b", "clase": "mejora", "diff": "pequeño"},
            {"pm": "PM-x", "ticket": "ETA", "id": "ETA--PM-x--4",
             "title": "dev ETA [ETA--PM-x--4]", "harness": "beta", "session": "s4",
             "ts": "2026-11-04T00:00:00-03:00", "retry": False, "project": self.proyecto,
             "modelo": "modelo-b", "clase": "mejora", "diff": "mediano"},
            # un pedido que NO es de dev: nunca debe entrar en la tabla
            {"pm": "PM-x", "ticket": "NODEV", "id": "NODEV--PM-x--5",
             "title": "PM-x en su línea [NODEV--PM-x--5]", "harness": "alfa", "session": "s5",
             "ts": "2026-11-05T00:00:00-03:00", "retry": False, "project": self.proyecto},
        ]
        _escribir(os.path.join(self.root, "inbox", ".lanzar", "log"), _jsonl(pedidos))

        status = """# STATUS falso

| Ticket | Lane | Depends on | State | Agent | Report | Updated |
|---|---|---|---|---|---|---|
| DELTA | x | — | reported 2026-11-01T01:00:00-03:00 (entregado por DELTA--PM-x--1) | dev-1 | r | 2026-11-01 |
| EPSILON | x | — | closed 2026-11-02T02:00:00-03:00 (PR 5 mergeado en main; sin devolución técnica; EPSILON--PM-x--2) | dev-2 | r | 2026-11-02 |
| ZETA | x | — | deferred 2026-11-03 (bloqueado; ZETA--PM-x--3) | dev-3 | r | 2026-11-03 |
| ETA | x | — | returned 2026-11-04 (devolución técnica; ETA--PM-x--4) | dev-4 | r | 2026-11-04 |
"""
        _escribir(os.path.join(self.root, "epic-falso", "STATUS.md"), status)

        gates = [
            {"ticket": "DELTA", "inicio": "2026-11-01T01:00:00-03:00", "etapa": "entrega",
             "resultado": "ok", "clase": "mejora", "tests": {"corridos": 10, "fallidos": 0, "errores": 0}},
            {"ticket": "EPSILON", "inicio": "2026-11-02T02:00:00-03:00", "etapa": "entrega",
             "resultado": "ok", "clase": "bug", "tests": {"corridos": 20, "fallidos": 0, "errores": 0}},
            {"ticket": "ZETA", "inicio": "2026-11-03T03:00:00-03:00", "etapa": "entrega",
             "resultado": "rojo", "clase": "mejora", "tests": {"corridos": 4, "fallidos": 2, "errores": 0}},
            {"ticket": "ETA", "inicio": "2026-11-04T04:00:00-03:00", "etapa": "entrega",
             "resultado": "rojo", "clase": "mejora", "tests": {"corridos": 4, "fallidos": 1, "errores": 0}},
        ]
        _escribir(os.path.join(self.root, ".sesiones", "gates.jsonl"), _jsonl(gates))

        metricas = [
            {"gen_ai.conversation.id": "s1", "gen_ai.request.model": "modelo-a",
             "gen_ai.usage.input_tokens": 100, "gen_ai.usage.output_tokens": 20},
            {"gen_ai.conversation.id": "s2", "gen_ai.request.model": "modelo-a",
             "gen_ai.usage.input_tokens": 200, "gen_ai.usage.output_tokens": 30},
            {"gen_ai.conversation.id": "s3", "gen_ai.request.model": "modelo-b"},
            {"gen_ai.conversation.id": "s4", "gen_ai.request.model": "modelo-b"},
        ]
        _escribir(os.path.join(self.root, ".sesiones", "metricas.jsonl"), _jsonl(metricas))

        for ticket, clase, diff in (("DELTA", "mejora", "pequeño"), ("EPSILON", "bug", "grande"),
                                    ("ZETA", "mejora", "pequeño"), ("ETA", "mejora", "mediano")):
            _escribir(os.path.join(self.root, "epic-falso", "tickets", ticket + ".md"),
                      f"# {ticket}\n\n**clase:** {clase}\n**diff:** {diff}\n")

    def test_tabla_esperada_incluye_sin_dato(self):
        esperado = "\n".join([
            "harness  modelo    entrega                    aceptacion_1ra                gate_verde_1ro             a_main_sin_dev                tiempo_reported_s         tokens                 intervenciones",
            "-------  --------  -------------------------  ----------------------------  -------------------------  ----------------------------  ------------------------  ---------------------  ------------------",
            "alfa     modelo-a  tasa=1.00 med=1 [1-1] n=2  tasa=0.50 med=0.50 [0-1] n=2  tasa=1.00 med=1 [1-1] n=2  tasa=0.50 med=0.50 [0-1] n=2  med=5400 [3600-7200] n=2  med=175 [120-230] n=2  med=0.50 [0-1] n=2",
            "beta     modelo-b  tasa=0.00 med=0 [0-0] n=2  tasa=0.00 med=0 [0-0] n=2     tasa=0.00 med=0 [0-0] n=2  tasa=0.00 med=0 [0-0] n=2     sin dato                  sin dato               med=0.50 [0-1] n=2",
            "",
            "pedidos de dev considerados: 4",
            "tiempos_reported descartados (sin reported válido posterior al lanzamiento): 0",
            "filtros: ninguno",
            "",
            "## Conclusión",
            "- entrega: sin diferencia concluyente (n<10)",
            "- aceptacion_1ra: sin diferencia concluyente (n<10)",
            "- gate_verde_1ro: sin diferencia concluyente (n<10)",
            "- a_main_sin_dev: sin diferencia concluyente (n<10)",
            "- tiempo_reported_s: sin diferencia concluyente (menos de dos grupos con dato)",
            "- tokens: sin diferencia concluyente (menos de dos grupos con dato)",
            "- intervenciones: sin diferencia concluyente (n<10)",
        ]) + "\n"
        self.assertEqual(esperado, ch.informe(self.root))

    def test_solo_pedidos_de_dev(self):
        grupos, _ = ch.tabla(self.root)
        self.assertEqual([("alfa", "modelo-a"), ("beta", "modelo-b")], grupos)
        self.assertEqual(4, len(ch.filas(self.root)))

    def test_filtros_por_clase_y_diff(self):
        self.assertEqual(["EPSILON"], [f["ticket"] for f in ch.filas(self.root, clases=["bug"])])
        self.assertEqual(["DELTA", "ZETA"],
                         sorted(f["ticket"] for f in ch.filas(self.root, diffs=["pequeño"])))
        grupos, _ = ch.tabla(self.root, clases=["bug"])
        self.assertEqual([("alfa", "modelo-a")], grupos)
        grupos, _ = ch.tabla(self.root, diffs=["pequeño"])
        self.assertEqual([("alfa", "modelo-a"), ("beta", "modelo-b")], grupos)
        self.assertEqual([], ch.tabla(self.root, clases=["inexistente"])[0])

    def test_tokens_sin_ejecutar_adapter(self):
        # Un tokens.py bajo el project del pedido no debe ejecutarse: los tokens
        # salen solo del índice de sesiones (superficie de ejecución = 0).
        proveedor = os.path.join(self.proyecto, "adapters", "beta", "tokens.py")
        _escribir(proveedor,
                  "raise RuntimeError('tokens.py no debe ejecutarse')\n")
        _, celdas = ch.tabla(self.root)
        self.assertEqual(175, celdas[("alfa", "modelo-a")]["tokens"]["med"])
        self.assertEqual(0, celdas[("beta", "modelo-b")]["tokens"]["n"])

    def test_main_imprime_informe_sobre_gestion_falsa(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            codigo = ch.main([self.root])
        self.assertEqual(0, codigo)
        self.assertIn("pedidos de dev considerados: 4", buf.getvalue())
        self.assertIn("sin dato", buf.getvalue())

    def test_sin_red_y_sin_procesos(self):
        with open(os.path.join(HERE, "..", "observe/compare_harness.py"), encoding="utf-8") as fh:
            arbol = ast.parse(fh.read())
        prohibidos = {"socket", "urllib", "http", "requests", "subprocess", "asyncio"}
        importados = set()
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                importados.update(a.name.split(".")[0] for a in nodo.names)
            elif isinstance(nodo, ast.ImportFrom) and nodo.module:
                importados.add(nodo.module.split(".")[0])
        self.assertFalse(prohibidos & importados, prohibidos & importados)


class CompararHarnessCruceTest(unittest.TestCase):
    """E1 (tiempos negativos) y E2 (grupos partidos / n incoherente)."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        pedidos = [
            # reported sin hora en el STATUS; el recibo .delivery empareja el gate
            {"pm": "PM-x", "ticket": "T1", "id": "T1--PM-x--1",
             "title": "dev T1 [T1--PM-x--1]", "harness": "opencode", "session": "sess-a",
             "ts": "2026-11-22T10:00:00-03:00", "retry": False, "project": tmp.name},
            # mismo (harness, modelo) que T1, pero sin STATUS: no es evaluable
            {"pm": "PM-x", "ticket": "T3", "id": "T3--PM-x--3",
             "title": "dev T3 [T3--PM-x--3]", "harness": "opencode", "session": "sess-c",
             "ts": "2026-11-22T08:00:00-03:00", "retry": False, "project": tmp.name},
            # reported solo con fecha, anterior al lanzamiento: se descarta y cuenta
            {"pm": "PM-x", "ticket": "T2", "id": "T2--PM-x--2",
             "title": "dev T2 [T2--PM-x--2]", "harness": "codex", "session": "sess-b",
             "ts": "2026-11-22T09:00:00-03:00", "retry": False, "project": tmp.name},
        ]
        _escribir(os.path.join(self.root, "inbox", ".lanzar", "log"), _jsonl(pedidos))
        status = """# STATUS falso

| Ticket | Lane | Depends on | State | Agent | Report | Updated |
|---|---|---|---|---|---|---|
| T1 | x | — | reported 2026-11-22 (entregado; T1--PM-x--1) | dev-1 | r | 2026-11-22 |
| T2 | x | — | reported 2026-11-22 (entregado; T2--PM-x--2) | dev-2 | r | 2026-11-22 |
"""
        _escribir(os.path.join(self.root, "epic-cruce", "STATUS.md"), status)
        gates = [
            {"ticket": "T1", "inicio": "2026-11-22T11:00:00-03:00", "sha": "sha1",
             "etapa": "entrega", "resultado": "ok",
             "tests": {"corridos": 10, "fallidos": 0, "errores": 0}},
            {"ticket": "T3", "inicio": "2026-11-22T08:30:00-03:00", "sha": "sha3",
             "etapa": "entrega", "resultado": "ok",
             "tests": {"corridos": 10, "fallidos": 0, "errores": 0}},
        ]
        _escribir(os.path.join(self.root, ".sesiones", "gates.jsonl"), _jsonl(gates))
        metricas = [
            {"gen_ai.conversation.id": "sess-a", "gen_ai.request.model": "modelo-x",
             "gen_ai.usage.input_tokens": 50},
            {"gen_ai.conversation.id": "sess-c", "gen_ai.request.model": "modelo-x",
             "gen_ai.usage.input_tokens": 70},
            {"gen_ai.conversation.id": "sess-b", "gen_ai.request.model": "modelo-y",
             "gen_ai.usage.input_tokens": 90},
        ]
        _escribir(os.path.join(self.root, ".sesiones", "metricas.jsonl"), _jsonl(metricas))
        _escribir(os.path.join(self.root, "inbox", ".lanzar", "T1--PM-x--1.delivery"),
                  json.dumps({"id": "T1--PM-x--1", "commit": "sha1"}))

    def test_reported_sin_hora_se_empareja_y_negativo_se_descarta(self):
        stats = {}
        filas = ch.filas(self.root, stats=stats)
        por_ticket = {f["ticket"]: f["valores"] for f in filas}
        self.assertEqual(3600, por_ticket["T1"]["tiempo_reported_s"])
        self.assertIsNone(por_ticket["T2"]["tiempo_reported_s"])
        self.assertEqual(1, stats["tiempos_descartados"])
        self.assertFalse(any((f["valores"]["tiempo_reported_s"] or 0) < 0 for f in filas))

    def test_un_pedido_una_fila_y_n_cuadra(self):
        grupos, celdas = ch.tabla(self.root)
        self.assertEqual([("codex", "modelo-y"), ("opencode", "modelo-x")], sorted(grupos))
        self.assertNotIn(("sin dato", "modelo-x"), grupos)
        self.assertNotIn(("opencode", "sin dato"), grupos)
        g = ("opencode", "modelo-x")
        self.assertEqual(1, celdas[g]["entrega"]["n"])
        self.assertEqual(celdas[g]["entrega"]["n"], celdas[g]["gate_verde_1ro"]["n"])
        self.assertIn("tiempos_reported descartados (sin reported válido posterior al lanzamiento): 1",
                      ch.informe(self.root))


if __name__ == "__main__":
    unittest.main()
