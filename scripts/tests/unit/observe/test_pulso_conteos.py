"""PULSO-CONTEOS: candados de fuentes vivas para los conteos del enjambre.

Rojo sin el fix (ticket PULSO-CONTEOS):
- 3 `mergear-total` ok sin `main-post-merge` dan `merges == 3`;
- un `mergear-total` con error no suma devoluciones;
- 3 devs vivos en el doble de procesos o de recibos dan `devs == 3`;
- sin recibos ni procesos, `devs == 0` aunque el evento de carga diga 2;
- los buzones sin sesión registrada no salen en atascos, un PM con correo
  viejo sin leer sí;
- todo evento que pulso consume tiene productor vivo en `scripts/`.

Tests unitarios: dobles de archivos y de funciones, sin git ni CLI reales.
"""
import ast
import re
import datetime
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = Path(HERE).resolve().parents[1]
import messaging.mailbox as inbox  # noqa: E402
import observe.pulse as pulso  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import core.records as registros  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

AHORA = datetime.datetime(2026, 11, 24, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))

# (fuente, etapa) -> (archivo del productor, función que escribe, marca en el código).
# `None` en etapa = la fuente completa, no una etapa particular.
PRODUCTORES = {
    ("gates", None): ("worktree/origin.py", "_registrar_gate", "_puerta.GATES"),
    ("gates", "entrega"): ("worktree/delivery.py", "deliver", 'etapa="entrega"'),
    ("gates", "mergear-total"): ("gate/runner.py", "_registrar_total", '"mergear-total"'),
    ("metricas", None): (script("archivo_sesiones"), "archivar", '"metricas.jsonl"'),
    ("costo-fondo", None): (script("costo_fondo"), "anotar", "ruta(root)"),
    ("carga", None): (script("carga"), "registrar", "ruta(root)"),
    ("ticks", None): (script("lanzar"), "_tick_skip", "TICK_LOG"),
}
# GATE-FULL-NATIVE: la fila de la suite completa la escribe `relay gate full`;
# GATE-RED-NATIVE: la del rojo sin el fix, `relay gate red`.
# RUST-54: `.wakes.log` lo escribe el motor (op `despertar.registrar`).
PRODUCTORES_RUST = {
    ("gates", "fusionado"): ("crates/relay-gate/src/delivery.rs", "pub fn full", "record(&req.gestion"),
    ("gates", "rojo-sin-fix"): ("crates/relay-gate/src/red.rs", "fn write(&self, result", 'Value::from("rojo-sin-fix")'),
    ("wakes", None): ("crates/relay-engine/src/despertar_log.rs", "pub fn registrar(", "ruta_log(root)"),
}
ESCRITURA = ("_registrar_gate", "_append_atomico", "open", "gate",
             "abrir_estado", "crear_dir_estado")


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        self.inbox = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.inbox, ".lanzar"))
        self.ts = AHORA.timestamp()

    def iso(self, minutos):
        t = self.ts - minutos * 60
        return datetime.datetime.fromtimestamp(t, AHORA.tzinfo).isoformat()

    def gate(self, minutos, **campos):
        return dict({"inicio": self.iso(minutos)}, **campos)

    def escribir(self, nombre, filas):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def foto(self):
        return pulso.foto(self.gestion, ahora=AHORA)


class ConteosTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tres_mergear_total_ok_son_tres_merges(self):
        self.escribir("gates", [
            self.gate(50, etapa="mergear-total", ticket="A", pr=1, resultado="ok"),
            self.gate(40, etapa="mergear-total", ticket="B", pr=2, resultado="ok"),
            self.gate(30, etapa="mergear-total", ticket="C", pr=3, resultado="ok"),
            self.gate(20, etapa="main-post-merge", sha="muerta", resultado="ok"),
            self.gate(10, etapa="mergear-total", ticket="D", pr=4,
                      resultado="error", motivo="error"),
        ])
        uno = self.foto()["ventanas"]["1h"]["flujo"]
        self.assertEqual(uno["merges"], 3)
        self.assertEqual(uno["devoluciones"]["total"], 0)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_merge_rechazado_no_es_devolucion(self):
        self.escribir("gates", [
            self.gate(5, etapa="mergear-total", ticket="A", pr=1,
                      resultado="error", motivo="error"),
            self.gate(6, etapa="merge", resultado="error"),
            self.gate(7, etapa="main-post-merge", sha="s", resultado="error"),
        ])
        devoluciones = self.foto()["ventanas"]["1h"]["flujo"]["devoluciones"]
        self.assertEqual(devoluciones["total"], 0)
        self.assertNotIn("merge", devoluciones["por_causa"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tres_devs_vivos_en_recibos_son_tres(self):
        # Decisión 3: solo reservan los `.json.claim`; un `.json` en cola no
        # cuenta como dev vivo.
        for i in range(3):
            with open(os.path.join(self.inbox, ".lanzar", f"p{i}.json.claim"), "w",
                      encoding="utf-8") as f:
                json.dump({"id": f"p{i}", "ticket": f"T-{i}"}, f)
        self.escribir("carga", [
            {"ts": self.iso(2), "devs": 1, "suites": 0, "carga_1m": 1.0}])
        self.assertEqual(self.foto()["ahora"]["carga"]["devs"], 3)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_recibos_ni_procesos_devs_cero_aunque_carga_diga_dos(self):
        self.escribir("carga", [
            {"ts": self.iso(2), "devs": 2, "suites": 1, "carga_1m": 5.5}])
        carga = self.foto()["ahora"]["carga"]
        self.assertEqual(carga["devs"], 0)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_suites_cola_cuenta_los_corriendo_aunque_no_haya_procesos(self):
        # Enmienda 2 (M-1540, RUST-80): `suites_cola` sale de la cola leída,
        # no del evento de carga; el puente la prefiere en `resumen`.
        self.escribir("gate-cola", [
            {"id": f"ped-{n}", "ticket": f"T-{n}", "estado": "corriendo"}
            for n in range(3)])
        self.escribir("carga", [
            {"ts": self.iso(2), "devs": 0, "suites": 0, "carga_1m": 0.0}])
        carga = self.foto()["ahora"]["carga"]
        self.assertEqual(carga["suites"], 0)  # sin procesos
        self.assertEqual(carga["suites_cola"], 3)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tres_devs_vivos_en_procesos_son_tres(self):
        procesos = [{"id": f"p{i}", "session": f"ses-{i}",
                     "ticket": f"T-{i}"} for i in range(3)]
        with open(os.path.join(self.inbox, ".lanzar", "log"), "w",
                  encoding="utf-8") as f:
            f.write("\n".join(json.dumps(p) for p in procesos) + "\n")
        self.escribir("carga", [
            {"ts": self.iso(2), "devs": 1, "suites": 0, "carga_1m": 1.0}])
        with patch.object(inbox, "launch_records", return_value=procesos), \
                patch.object(wake_nucleo, "estado_pedido", return_value="vivo"):
            carga = self.foto()["ahora"]["carga"]
        self.assertEqual(carga["devs"], 3)


class AtascosTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_solo_buzones_con_sesion_son_atasco(self):
        viejo = self.iso(60)
        for buzon in ("PM-vivo", "PO", "dev-cerrado", "pr-watch"):
            with open(os.path.join(self.inbox, f"{buzon}.md"), "w",
                      encoding="utf-8") as f:
                f.write(f"| M-1 | check | {viejo} | [aviso] viejo | unread |\n")
        with open(os.path.join(self.inbox, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-vivo": "ses-1", "PO": "ses-2"}, f)
        atascos = self.foto()["ahora"]["atascos"]
        self.assertEqual([b["buzon"] for b in atascos["buzones"]],
                         ["PM-vivo", "PO"])
        self.assertEqual([q["linea"] for q in atascos["lineas_quietas"]],
                         ["PM-vivo", "PO"])


class ContratoTest(Base):
    def test_todo_evento_consumido_tiene_productor_vivo(self):
        codigo = (RAIZ / "scripts" / "observe/pulse.py").read_text(encoding="utf-8")
        arbol = ast.parse(codigo)
        etapas = {"fusionado"}  # rama por defecto de `_corridas_gate`
        for nodo in ast.walk(arbol):
            if not isinstance(nodo, ast.Compare):
                continue
            izq = nodo.left
            es_etapa = (
                (isinstance(izq, ast.Call) and isinstance(izq.func, ast.Attribute)
                 and izq.func.attr == "get" and izq.args
                 and isinstance(izq.args[0], ast.Constant)
                 and izq.args[0].value == "etapa")
                or (isinstance(izq, ast.Name) and izq.id == "etapa"))
            if not es_etapa:
                continue
            for cmp in nodo.comparators:
                if isinstance(cmp, ast.Constant) and isinstance(cmp.value, str):
                    etapas.add(cmp.value)
                elif isinstance(cmp, (ast.Tuple, ast.List)):
                    etapas.update(e.value for e in cmp.elts
                                  if isinstance(e, ast.Constant)
                                  and isinstance(e.value, str))
        # RUST-81/#1234: the pulse consumers moved to relay-observe; their
        # `get("etapa") ... Some("X")` comparisons count as consumption too.
        for rs in sorted((RAIZ / "crates" / "relay-observe" / "src" / "pulso").glob("*.rs")):
            etapas.update(re.findall(
                r'get\("etapa"\)\.and_then\(Value::as_str\)\s*[!=]=\s*Some\("([^"]+)"\)',
                rs.read_text(encoding="utf-8")))
        consumidos = ({("gates", e) for e in etapas}
                      | {(f, None) for f in pulso.Pulso.FUENTES})
        self.assertEqual(consumidos, set(PRODUCTORES) | set(PRODUCTORES_RUST))
        for (fuente, etapa), (archivo, firma, marca) in PRODUCTORES_RUST.items():
            texto = (RAIZ / archivo).read_text(encoding="utf-8")
            self.assertIn(firma, texto, f"{fuente}/{etapa}: falta {archivo}:{firma}")
            cuerpo = texto.split(firma, 1)[1].split("\npub fn ", 1)[0]
            self.assertIn(marca, cuerpo, f"{fuente}/{etapa}: {firma} no escribe")
        self.assertNotIn("main-post-merge", etapas)

        for (fuente, etapa), (archivo, funcion, marca) in PRODUCTORES.items():
            texto = (RAIZ / "scripts" / archivo).read_text(encoding="utf-8")
            prod = ast.parse(texto)
            fn = next((n for n in ast.walk(prod)
                       if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                       and n.name == funcion), None)
            self.assertIsNotNone(fn, f"{fuente}/{etapa}: falta {archivo}:{funcion}")
            self.assertIn(marca, ast.get_source_segment(texto, fn) or "",
                          f"{fuente}/{etapa}: falta {marca} en {funcion}")
            escribe = any(
                isinstance(n, ast.Call) and (
                    (isinstance(n.func, ast.Name) and n.func.id in ESCRITURA)
                    or (isinstance(n.func, ast.Attribute)
                        and n.func.attr in ESCRITURA))
                for n in ast.walk(fn))
            self.assertTrue(escribe, f"{fuente}/{etapa}: {funcion} no escribe")


if __name__ == "__main__":
    unittest.main()
