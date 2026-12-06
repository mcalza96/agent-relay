"""PULSO-CONTRATO: contrato único de métricas por ventanas.

Candados:
- rojo sin el fix: conteos en 1h/hoy con reloj inyectado; fila de 61 min
  sale de 1h; retención corta declara cobertura y no entrega total de hoy.
- una devolución por entrega: 5 `rojo-sin-fix` del mismo ticket sin sha dan 1;
  rojo con `fallos` vacío/None o motivo de gate es infra y no baja la 1.ª
  pasada; mismo test en otro ticket a 10 min es infra, a 2 h es dev; test
  único es dev; la ventana sale de `umbrales`, no de un literal del pulso.
- costo: sin eventos nuevos, 0 bytes leídos y 0 buzones reparseados.
- punto único: los cinco nombres del gate se definen solo en `pulso`.
- agnóstico y privacidad: sin harness/proyecto en el código ni rutas, títulos
  o texto de mensajes en la foto serializada.
- esquema: el conjunto de claves de `foto()` está fijado.
"""
import ast
import datetime
import json
import os
import re
import sys
import tempfile
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52
from pathlib import Path
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.pulse as pulso  # noqa: E402
import core.records as registros  # noqa: E402

NOMBRES_GATE = ("_es_rojo_real", "_ROJOS_REALES", "_NO_ROJO",
                "_corridas_gate", "_rojo_sin_fix_estado")
AHORA = datetime.datetime(2026, 11, 24, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
def _etapas_del_gate(texto: str) -> set:
    """Etapas que `dw/gate.py` escribe o comprueba, leídas de su fuente (AST).

    Solo lectura: el test no importa el gate, para no compartir archivo con él.
    Un renombre de etapa cambia este conjunto y rompe el contrato.
    """
    etapas = set()
    for nodo in ast.walk(ast.parse(texto)):
        if isinstance(nodo, ast.Dict):
            for clave, valor in zip(nodo.keys, nodo.values):
                if (isinstance(clave, ast.Constant) and clave.value == "etapa"
                        and isinstance(valor, ast.Constant)
                        and isinstance(valor.value, str)):
                    etapas.add(valor.value)
        elif isinstance(nodo, ast.keyword) and nodo.arg == "etapa":
            if isinstance(nodo.value, ast.Constant) and isinstance(nodo.value.value, str):
                etapas.add(nodo.value.value)
        elif isinstance(nodo, ast.Compare) and isinstance(nodo.left, ast.Name) \
                and nodo.left.id == "etapa":
            for cmp in nodo.comparators:
                if isinstance(cmp, ast.Constant) and isinstance(cmp.value, str):
                    etapas.add(cmp.value)
                elif isinstance(cmp, (ast.Tuple, ast.List)):
                    etapas.update(e.value for e in cmp.elts
                                  if isinstance(e, ast.Constant)
                                  and isinstance(e.value, str))
    return etapas


CLAVES = {
    "raiz": {"esquema", "t", "ventanas", "ahora", "cobertura"},
    "ventana": {"flujo", "gate", "fondo", "devs"},
    "flujo": {"entregas", "merges", "devoluciones", "primera_pasada"},
    "gate": {"espera", "duracion", "rojos", "flaky",
             "incremental", "completa", "cache"},
    "fondo": {"despertares", "ticks_omitidos", "cpu"},
    "devs": {"sesiones", "duracion", "modelos"},
    "ahora": {"carga", "atascos"},
    "cobertura": set(pulso.Pulso.FUENTES),
}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        self.ahora = AHORA
        self.ts = AHORA.timestamp()

    def iso(self, minutos):
        t = self.ts - minutos * 60
        return datetime.datetime.fromtimestamp(t, self.ahora.tzinfo).isoformat()

    def escribir(self, nombre, filas):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def escribir_lineas(self, nombre, lineas):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def gate(self, minutos, **campos):
        return dict({"inicio": self.iso(minutos)}, **campos)

    def foto(self, abrir=None):
        return pulso.foto(self.gestion, ahora=self.ahora, abrir=abrir)

    def fixtures(self, *, costo_desde=5):
        """Gestión con todas las fuentes; `costo_desde` controla retención.

        Cada fuente lleva una fila de ancla del día anterior para que «hoy» esté
        cubierta hasta la medianoche (D3); el ancla no altera los conteos que
        se verifican salvo los declarados.
        """
        ancla = self.iso(970)
        self.escribir("gates", [
            self.gate(970, etapa="fusionado", resultado="ok-incremental"),
            self.gate(30, etapa="entrega", ticket="A", resultado="ok"),
            self.gate(61, etapa="entrega", ticket="B", resultado="rojo"),
            self.gate(10, etapa="mergear-total", ticket="C", pr=7, resultado="ok"),
            self.gate(5, etapa="fusionado", tree="t1", resultado="ok",
                      modo="completo", espera_s=10, duracion_s=60),
            self.gate(15, etapa="fusionado", tree="t2", resultado="rojo",
                      espera_s=20, duracion_s=120),
            self.gate(20, etapa="fusionado", tree="t2", resultado="ok",
                      espera_s=8, duracion_s=55),
            self.gate(25, etapa="fusionado", tree="t3", resultado="cache",
                      modo="cache"),
            self.gate(12, etapa="rojo-sin-fix", resultado="ok"),
            self.gate(18, etapa="mergear-total", resultado="error",
                      motivo="compartidos"),
        ])
        self.escribir("metricas", [
            dict(self.gate(970), rol="pm", fin=ancla),
            self.gate(20, rol="dev", **{"gen_ai.request.model": "modelo-x",
                                        "duracion_s": 600,
                                        "titulo": "TITULO SECRETO"}),
        ])
        filas = [{"inicio_s": self.ts - 5 * 60, "cpu_ms": 100, "tarea": "tick"}]
        filas.append(
            {"inicio_s": self.ts - 970 * 60, "cpu_ms": 0, "tarea": "tick"}
            if costo_desde == 5 else
            {"inicio_s": self.ts - costo_desde * 60, "cpu_ms": 50, "tarea": "reap"})
        self.escribir("costo-fondo", filas)
        self.escribir("carga", [
            {"ts": ancla, "devs": 0, "suites": 0, "carga_1m": 1.0},
            {"ts": self.iso(2), "devs": 2, "suites": 1, "carga_1m": 5.5,
             "buzon": "/Users/mcalzadilla/agent-relay-gestion/inbox"},
        ])
        # M-993: `devs` sale del cupo (`wake_nucleo.vivos_en`), no del evento de
        # carga: dos reservas reclamadas en `.lanzar` mantienen el `devs == 2`
        # del aserto sin tocar el candado (un `.json` en cola no cuenta).
        for id_ in ("dev-1", "dev-2"):
            with open(os.path.join(self.gestion, "inbox", ".lanzar", id_ + ".json.claim"),
                      "w", encoding="utf-8") as f:
                json.dump({"id": id_, "ticket": "T-" + id_}, f)
        self.escribir_lineas("wakes", [
            f"{ancla.replace('T', ' ')[:16]} -0300 archivo PM-x: 1 filas leídas",
            f"{self.iso(10).replace('T', ' ')[:16]} -0300 PM-x woke ses_1 for M-1",
        ])
        self.escribir_lineas("ticks", [f"{ancla} tick omitido: otro tick",
                                       f"{self.iso(4)} tick omitido: otro tick"])


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class VentanasTest(Base):
    def test_conteos_1h_y_hoy_con_reloj_inyectado(self):
        self.fixtures()
        f = self.foto()
        uno, hoy = f["ventanas"]["1h"], f["ventanas"]["hoy"]
        # La fila de hace 61 min sale de 1h y sigue en hoy.
        self.assertEqual(uno["flujo"]["entregas"], 1)
        self.assertEqual(hoy["flujo"]["entregas"], 2)
        self.assertEqual(uno["flujo"]["devoluciones"]["por_causa"]["rojo-dev"], 0)
        self.assertEqual(hoy["flujo"]["devoluciones"]["por_causa"]["rojo-dev"], 0)
        # El rojo de entrega sin `fallos` es infra: no es devolución ni pasada.
        self.assertEqual(hoy["flujo"]["devoluciones"]["por_causa"]["rojo-infra"], 1)
        self.assertEqual(hoy["flujo"]["devoluciones"]["por_causa"]["sin-rojo"], 1)
        self.assertEqual(hoy["flujo"]["primera_pasada"],
                         {"n": 1, "ok": 1, "tasa": 1.0})
        # Rojo real: solo corridas de gate; rojo-sin-fix no cuenta.
        self.assertEqual(hoy["gate"]["rojos"], 1)
        self.assertEqual(hoy["gate"]["flaky"], 1)
        self.assertEqual(hoy["gate"]["cache"], 1)
        self.assertEqual(hoy["gate"]["completa"], 3)
        self.assertEqual(hoy["gate"]["incremental"], 0)
        self.assertEqual(hoy["gate"]["espera"],
                         {"p50": 10, "p90": 20})
        self.assertEqual(hoy["gate"]["duracion"],
                         {"p50": 60.0, "p90": 120})
        self.assertEqual(hoy["flujo"]["merges"], 1)
        self.assertEqual(hoy["flujo"]["devoluciones"]["total"], 1)
        self.assertEqual(hoy["devs"]["sesiones"], 1)
        self.assertEqual(hoy["devs"]["modelos"], {"modelo-x": 1})
        self.assertEqual(hoy["fondo"]["despertares"]["total"], 1)
        self.assertEqual(hoy["fondo"]["despertares"]["por_buzon"], {"PM-x": 1})
        self.assertEqual(hoy["fondo"]["ticks_omitidos"]["total"], 1)
        self.assertEqual(hoy["fondo"]["cpu"]["total"], 100)
        self.assertEqual(f["ahora"]["carga"]["devs"], 2)
        self.assertEqual(f["ahora"]["carga"]["suites"], 1)
        self.assertEqual(f["ahora"]["carga"]["carga_1m"], 5.5)
        self.assertTrue(all(f["cobertura"][x]["cubre_hoy"]
                            for x in pulso.Pulso.FUENTES))

    def test_retencion_corta_no_entrega_total_de_hoy(self):
        self.fixtures(costo_desde=120)
        f = self.foto()
        self.assertFalse(f["cobertura"]["costo-fondo"]["cubre_hoy"])
        self.assertEqual(f["cobertura"]["costo-fondo"]["registro"], "costo-fondo")
        hoy = f["ventanas"]["hoy"]["fondo"]["cpu"]
        self.assertIsNone(hoy["total"])
        self.assertFalse(hoy["cubierto"])
        self.assertEqual(hoy["registro"], "costo-fondo")
        # 1h sí la cubre: el total se entrega.
        self.assertEqual(f["ventanas"]["1h"]["fondo"]["cpu"]["total"], 100)

    def test_fuente_ausente_sale_ciega_con_nombre(self):
        self.fixtures()
        os.remove(registros.ruta(self.gestion, "ticks"))
        f = self.foto()
        c = f["cobertura"]["ticks"]
        self.assertTrue(c["ciego"])
        self.assertEqual(c["registro"], "ticks")
        self.assertIn("ticks", c["motivo"])
        self.assertIsNone(f["ventanas"]["hoy"]["fondo"]["ticks_omitidos"]["total"])


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class EntregasTest(Base):
    """PULSO-ENTREGAS: la etapa que escribe el gate de hoy también cuenta."""

    def test_etapa_incremental_cuenta_entregas_y_primera_pasada(self):
        self.escribir("gates", [
            self.gate(970, etapa="fusionado", resultado="ok-incremental"),
            self.gate(30, etapa="incremental", ticket="D-1",
                      resultado="ok-incremental"),
            self.gate(20, etapa="incremental", ticket="D-2", resultado="rojo"),
        ])
        flujo = self.foto()["ventanas"]["hoy"]["flujo"]
        self.assertEqual(flujo["entregas"], 2)
        # D-2 es rojo sin `fallos`: infra, la decide la siguiente corrida.
        self.assertEqual(flujo["primera_pasada"],
                         {"n": 1, "ok": 1, "tasa": 1.0})

    def test_etapa_historica_sigue_contando(self):
        self.escribir("gates", [
            self.gate(30, etapa="entrega", ticket="A", resultado="ok"),
        ])
        flujo = self.foto()["ventanas"]["hoy"]["flujo"]
        self.assertEqual(flujo["entregas"], 1)
        self.assertEqual(flujo["primera_pasada"]["n"], 1)


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class DevolucionesTest(Base):
    """PULSO-DEVUELTAS: una entrega, una devolución; el rojo de infra aparte."""

    def devoluciones(self):
        return self.foto()["ventanas"]["hoy"]["flujo"]["devoluciones"]

    def test_cinco_rojo_sin_fix_son_una_devolucion(self):
        self.escribir("gates", [
            self.gate(m, etapa="rojo-sin-fix", ticket="T-1", resultado="ok")
            for m in (5, 10, 15, 20, 25)
        ])
        d = self.devoluciones()
        self.assertEqual(d["total"], 1)
        self.assertEqual(d["por_causa"]["sin-rojo"], 1)

    def test_misma_causa_en_misma_entrega_no_suma(self):
        self.escribir("gates", [
            self.gate(40, etapa="entrega", ticket="T-1", sha="s",
                      resultado="rojo", fallos=["test_x.T.test_a"]),
            self.gate(39, etapa="entrega", ticket="T-1", sha="s",
                      resultado="rojo", fallos=["test_x.T.test_a"]),
        ])
        d = self.devoluciones()
        self.assertEqual(d["total"], 1)
        self.assertEqual(d["por_causa"]["rojo-dev"], 1)

    def test_fallos_none_es_infra_y_no_baja_la_primera_pasada(self):
        self.escribir("gates", [
            self.gate(40, etapa="entrega", ticket="T-2", sha="s1",
                      resultado="rojo", fallos=None),
            self.gate(10, etapa="entrega", ticket="T-2", sha="s2",
                      resultado="ok", fallos=[]),
        ])
        flujo = self.foto()["ventanas"]["hoy"]["flujo"]
        d = flujo["devoluciones"]
        self.assertEqual(d["por_causa"]["rojo-infra"], 1)
        self.assertEqual(d["total"], 0)
        self.assertEqual(flujo["primera_pasada"],
                         {"n": 1, "ok": 1, "tasa": 1.0})

    def test_motivo_de_gate_es_infra(self):
        self.escribir("gates", [
            self.gate(40 - 10 * i, etapa="entrega", ticket=f"T-{i}",
                      sha=f"s{i}", resultado="rojo",
                      fallos=[f"test_{i}.T.test_a"], motivo=motivo)
            for i, motivo in enumerate(("sin-conteo", "conteo-ambiguo",
                                        "tope", "error"))
        ])
        d = self.devoluciones()
        self.assertEqual(d["por_causa"]["rojo-infra"], 4)
        self.assertEqual(d["por_causa"]["rojo-dev"], 0)
        self.assertEqual(d["total"], 0)

    def test_mismo_test_en_otro_ticket_a_10_min_es_infra_a_2h_es_dev(self):
        self.escribir("gates", [
            self.gate(60, etapa="entrega", ticket="T-1", sha="a1",
                      resultado="rojo", fallos=["FAIL: test_x.T.test_a"]),
            self.gate(50, etapa="entrega", ticket="T-2", sha="b1",
                      resultado="rojo", fallos=["ERROR: test_x.T.test_a"]),
            self.gate(150, etapa="entrega", ticket="T-3", sha="c1",
                      resultado="rojo", fallos=["test_y.T.test_b"]),
            self.gate(30, etapa="entrega", ticket="T-4", sha="d1",
                      resultado="rojo", fallos=["test_y.T.test_b"]),
        ])
        d = self.devoluciones()
        self.assertEqual(d["por_causa"]["rojo-infra"], 2)
        self.assertEqual(d["por_causa"]["rojo-dev"], 2)
        self.assertEqual(d["total"], 2)

    def test_test_unico_es_rojo_dev(self):
        self.escribir("gates", [
            self.gate(20, etapa="entrega", ticket="T-1", sha="a",
                      resultado="rojo", fallos=["test_unico.T.test_ok"]),
        ])
        d = self.devoluciones()
        self.assertEqual(d["por_causa"]["rojo-dev"], 1)
        self.assertEqual(d["por_causa"]["rojo-infra"], 0)
        self.assertEqual(d["total"], 1)

    def test_ventana_de_infra_viene_de_umbrales(self):
        import core.thresholds as umbrales
        self.escribir("gates", [
            self.gate(60, etapa="entrega", ticket="T-1", sha="a",
                      resultado="rojo", fallos=["test_x.T.test_a"]),
            self.gate(50, etapa="entrega", ticket="T-2", sha="b",
                      resultado="rojo", fallos=["test_x.T.test_a"]),
        ])
        self.assertEqual(self.devoluciones()["por_causa"]["rojo-infra"], 2)
        # Acortar la ventana en `umbrales` (sin tocar el pulso) rompe el
        # compartido: los mismos dos rojos pasan a ser rojo-dev.
        with patch.object(umbrales, "rojo_infra_ventana_s", 60):
            d = self.devoluciones()
        self.assertEqual(d["por_causa"]["rojo-infra"], 0)
        self.assertEqual(d["por_causa"]["rojo-dev"], 2)
        src = (Path(HERE).resolve().parents[1] / "scripts" / "observe/pulse.py").read_text()
        self.assertIn("umbrales.rojo_infra_ventana_s", src)
        self.assertNotIn("30 * 60", src)

    def test_refrescos_repetidos_no_duplican_devoluciones(self):
        self.fixtures()
        estado = pulso.Pulso(self.gestion, ahora=self.ahora)
        primera = estado.foto()["ventanas"]["hoy"]["flujo"]["devoluciones"]
        segunda = estado.foto()["ventanas"]["hoy"]["flujo"]["devoluciones"]
        self.assertEqual(segunda, primera)


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class CostoTest(Base):
    def test_sin_eventos_nuevos_no_lee_bytes_ni_reparsea_buzones(self):
        class AbridorContado:
            def __init__(self):
                self.aperturas = 0
                self.bytes_leidos = 0

            def __call__(self, path, modo="rb", *a, **k):
                self.aperturas += 1
                real = open(path, modo, *a, **k)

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

                    def __exit__(self, *x):
                        return real.__exit__(*x)

                return Contador()

        self.fixtures()
        with open(os.path.join(self.gestion, "inbox", "PM-x.md"), "w",
                  encoding="utf-8") as f:
            f.write("| M-1 | PM-y | 2026-11-24 15:00 -0300 | [aviso] texto | unread |\n")
        # El filtro de atascos exige sesión registrada (`inbox.py check`):
        # sin este registro el buzón es «sin sesion» y ni se parsea.
        with open(os.path.join(self.gestion, "inbox", ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            f.write('{"PM-x": "ses-1"}\n')
        import messaging.mailbox as inbox
        abrir = AbridorContado()
        estado = pulso.Pulso(self.gestion, ahora=self.ahora, abrir=abrir)
        with patch.object(inbox, "messages", wraps=inbox.messages) as mensajes:
            estado.foto()
            primera = (abrir.bytes_leidos, abrir.aperturas, mensajes.call_count)
            estado.foto()
            self.assertGreater(primera[0], 0)      # la primera lee el historial
            self.assertEqual(primera[2], 1)        # y parsea el buzón cambiado
            self.assertEqual(abrir.bytes_leidos, primera[0], "0 bytes nuevos")
            self.assertEqual(abrir.aperturas, primera[1], "0 aperturas nuevas")
            self.assertEqual(mensajes.call_count, 1, "buzón no reparseado")


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class EstructuraTest(Base):
    def test_punto_unico_de_clasificacion_del_gate(self):
        raiz = Path(HERE).resolve().parents[1] / "scripts"

        def definiciones(nombre):
            arbol = ast.parse((raiz / nombre).read_text(encoding="utf-8"))
            encontradas = set()
            for nodo in ast.walk(arbol):
                if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    if nodo.name in NOMBRES_GATE:
                        encontradas.add(nodo.name)
                elif isinstance(nodo, (ast.Assign, ast.AnnAssign)):
                    objetivos = nodo.targets if isinstance(nodo, ast.Assign) else [nodo.target]
                    for objetivo in objetivos:
                        if isinstance(objetivo, ast.Name) and objetivo.id in NOMBRES_GATE:
                            encontradas.add(objetivo.id)
            return encontradas

        self.assertEqual(definiciones("observe/pulse.py"), set(NOMBRES_GATE))
        self.assertEqual(definiciones("observe/observe.py"), set())
        self.assertEqual(definiciones("observe/dream.py"), set())

    def test_toda_etapa_que_escribe_el_gate_esta_en_la_constante_del_pulso(self):
        raiz = Path(HERE).resolve().parents[1] / "scripts"
        etapas = _etapas_del_gate((raiz / "gate/runner.py").read_text(encoding="utf-8"))
        # GATE-FULL-NATIVE: entrega y suite completa escriben su fila desde Rust.
        rust = (raiz.parent / "crates/relay-gate/src/delivery.rs").read_text(encoding="utf-8")
        etapas |= set(re.findall(r'"etapa":\s*"([\w-]+)"', rust))
        # El gate con comando declarado escribe `entrega` con `modo=incremental`;
        # la etapa `incremental` queda solo en el camino sin declarado. `pulso`
        # reconoce ambas (test de abajo), así que el contrato exige la que hoy se
        # escribe de verdad, sin inventar una etapa nueva.
        self.assertIn("entrega", etapas, "el gate de hoy debe escribir `entrega`")
        self.assertLessEqual(etapas, set(pulso.ETAPAS),
                             f"fuera de pulso.ETAPAS: {sorted(etapas - set(pulso.ETAPAS))}")

    def test_reconocimiento_de_entregas_es_unico_y_acepta_ambas_etapas(self):
        self.assertTrue(pulso._es_entrega({"etapa": "incremental"}))
        self.assertTrue(pulso._es_entrega({"etapa": "entrega"}))
        self.assertFalse(pulso._es_entrega({"etapa": "fusionado"}))
        self.assertFalse(pulso._es_entrega({"etapa": "mergear-total"}))
        self.assertIn(pulso.ETAPA_ENTREGA_HOY, pulso.ETAPAS)

    def test_pulso_no_nombra_harness_ni_proyecto(self):
        src = (Path(HERE).resolve().parents[1] / "scripts" / "observe/pulse.py").read_text()
        # ESTRUCTURA-ENTRADA-UNICA: `worktree` es ahora el nombre de un paquete del
        # núcleo; importarlo no nombra al harness. Las líneas de import no cuentan.
        src = "\n".join(l for l in src.splitlines()
                        if not l.lstrip().startswith(("import ", "from ")))
        for marcador in ("opencode", "session_v2", "claude", "codex",
                         "antigravity", "agent-relay", "worktree"):
            self.assertNotIn(marcador, src.lower())

    def test_foto_sin_rutas_titulos_ni_texto_de_mensajes(self):
        self.fixtures()
        with open(os.path.join(self.gestion, "inbox", "PM-x.md"), "w",
                  encoding="utf-8") as f:
            f.write("| M-1 | PM-y | 2026-11-24 15:00 -0300 | [aviso] MENSAJE PRIVADO | unread |\n")
        texto = json.dumps(self.foto(), ensure_ascii=False)
        for secreto in ("/Users", "/tmp", "TITULO SECRETO", "MENSAJE PRIVADO",
                        "agent-relay-gestion"):
            self.assertNotIn(secreto, texto)
        self.assertIsNone(re.search(r"(?:/Users|/home|/private/tmp)[^\s\"]*", texto))

    def test_esquema_fijado(self):
        self.fixtures()
        f = self.foto()
        self.assertEqual(set(f), CLAVES["raiz"])
        for ventana in ("1h", "hoy"):
            v = f["ventanas"][ventana]
            self.assertEqual(set(v), CLAVES["ventana"])
            for clave in ("flujo", "gate", "fondo", "devs"):
                self.assertEqual(set(v[clave]), CLAVES[clave])
        self.assertEqual(set(f["ahora"]), CLAVES["ahora"])
        self.assertEqual(set(f["cobertura"]), CLAVES["cobertura"])


if __name__ == "__main__":
    unittest.main()
