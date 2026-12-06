"""GATE-ESTADO-UNA-LINEA: candados 1-8 de la línea de estado de un gate.

Un solo formateador (`linea_estado`) alimenta la CLI, `seccion_check`, el aviso
del PM/PO y el `[bloqueo]` del merge rojo. Sin suites ni procesos reales: cola y
gates.jsonl temporales, `inbox.send` doblado.
"""
import contextlib
import datetime
import io
import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import tests  # noqa: E402,F401 — aísla el turno de suite y la gestión real
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from worktree import origin as origen  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

SHA = "19507bd376084f7a1e2d3c4b5a69788776655443"
FALLO = "test_fondo_a_eventos.FondoUnaVezTest > test_sin_lider"
LOG = "/sesiones/gate-logs/19507bd37608-20261127115114.log"


class EstadoBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gest = base / "gestion"
        (self.gest / ".sesiones").mkdir(parents=True)
        self.root = self.gest / "inbox"
        (self.root / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (self.root / ".agent-relay" / "proyecto.toml").write_text(
            '[roles.po]\nbuzon = "PO"\n[roles.tecnica]\nbuzon = "claude"\n',
            encoding="utf-8")
        config_local(self.project).write_text(
            f'gestion = "{self.gest}"\ngate = "python3 -m unittest"\n',
            encoding="utf-8")
        for parche in (mock.patch.object(gate_cola, "_despertar", lambda g: None),
                       # Frozen clock: real time and awake-minutes drift under load (G-2872, G-2875, G-2890).
                       mock.patch("gate.gate_status.time.time", return_value=time.time()),
                       mock.patch("gate.gate_status.reposo.minutos_despierto",
                                  lambda desde, hasta: (hasta - desde) / 60)):
            parche.start()
            self.addCleanup(parche.stop)

    def encolar(self, sha, tipo, **kw):
        kw.setdefault("etapa", "entrega" if tipo == "entrega" else tipo)
        kw.setdefault("root", str(self.root))
        return gate_cola.encolar(str(self.project), sha=sha, tipo=tipo, **kw)

    def terminar(self, pedido, estado):
        return gate_cola._terminar(str(self.gest), pedido["id"], estado)

    def fila(self, **campos):
        fila = {"proyecto": "app", "inicio": gate_cola._ahora_iso(),
                "sha": SHA, "resultado": "rojo"}
        fila.update(campos)
        ruta = self.gest / ".sesiones" / "gates.jsonl"
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def rojo(self, ticket="PULSO-RELOJES", quien="PM-ejecutable", sha=SHA):
        pedido = self.encolar(sha, "entrega", ticket=ticket, quien=quien)
        final = self.terminar(pedido, "rojo")
        self.fila(gate_id=pedido["id"], sha=sha, ticket=ticket,
                  tests={"corridos": 1298, "fallidos": 1, "errores": 0,
                         "saltados": 0},
                  fallos=[FALLO], duracion_s=78, espera_s=57, log=LOG)
        return final


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado1Test(EstadoBase):
    def test_una_linea_con_estado_tests_fallo_duracion_espera_sha_y_log(self):
        final = self.rojo()
        linea = gate_cola.linea_estado(str(self.root), final)
        self.assertEqual(len(linea.splitlines()), 1)
        for trozo in ("G-1 entrega PULSO-RELOJES (PM-ejecutable): rojo",
                      "1298 tests, 1 fallo:", FALLO, "78 s (espera 57 s)",
                      SHA[:12], f"log {LOG}"):
            self.assertIn(trozo, linea)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado2Test(EstadoBase):
    def test_fila_vieja_sin_gate_id_se_encuentra_por_sha_y_hora(self):
        pedido = self.encolar(SHA, "entrega", ticket="VIEJA", quien="PM-x")
        final = self.terminar(pedido, "rojo")
        self.fila(sha=SHA, tests={"corridos": 7, "fallidos": 1, "errores": 0},
                  fallos=[FALLO], duracion_s=3, espera_s=2)
        linea = gate_cola.linea_estado(str(self.gest), final)
        self.assertIn("G-1 entrega VIEJA (PM-x): rojo", linea)
        self.assertIn("7 tests, 1 fallo:", linea)
        self.assertIn(FALLO, linea)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado3Test(EstadoBase):
    def test_encolado_lugar_y_espera_y_corriendo_hace(self):
        en_marcha = self.encolar("c" * 40, "entrega", ticket="T-1", quien="PM-x", pr=1)
        en_cola = self.encolar("d" * 40, "entrega", ticket="T-2", quien="PM-y")
        ahora = time.time()
        with gate_cola._bloqueo(str(self.gest)):
            pedidos = gate_cola._leer(str(self.gest))
            for p in pedidos:
                p["encolado_ts"] = ahora - 40
            for p in pedidos:
                if p["id"] == en_marcha["id"]:
                    p.update(estado="corriendo", inicio_ts=ahora - 35,
                             inicio=datetime.datetime.fromtimestamp(
                                 ahora - 35).astimezone().isoformat(timespec="seconds"),
                             espera_s=12)
            gate_cola._escribir(str(self.gest), pedidos)
        vivos = gate_cola._leer(str(self.gest))
        linea_espera = gate_cola.linea_estado(str(self.gest), vivos[1])
        linea_corre = gate_cola.linea_estado(str(self.gest), vivos[0])
        self.assertIn("lugar 2 de 2, espera 40 s", linea_espera)
        self.assertIn("encolado", linea_espera)
        self.assertIn("corriendo hace 35 s (espera 12 s)", linea_corre)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado4Test(EstadoBase):
    def _cli(self, *argv):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = gate_cola.main(["estado", str(self.gest), *argv])
        return rc, salida.getvalue()

    def test_cli_por_id_por_pr_y_sin_clave_y_codigo_2_si_falta(self):
        final = self.rojo()
        esperada = gate_cola.linea_estado(str(self.gest), final)
        rc, salida = self._cli("G-1")
        self.assertEqual(rc, 0)
        self.assertEqual(salida.strip(), esperada)
        rc, salida = self._cli("G-999")
        self.assertEqual(rc, 2)
        self.assertIn("G-999: sin gate", salida)
        self.rojo(ticket="PR-NUEVO", sha="e" * 40)
        rc, salida = self._cli("PR-1")
        self.assertEqual(rc, 2)  # este gate no tiene PR
        pr_viejo = self.encolar("f" * 40, "entrega", ticket="VIEJO", quien="PM-x", pr=9)
        pr_nuevo = self.encolar("0" * 40, "entrega", ticket="NUEVO", quien="PM-x", pr=9)
        rc, salida = self._cli("PR-9")
        self.assertEqual(rc, 0)
        self.assertIn("NUEVO", salida)
        self.assertNotIn("VIEJO", salida)
        rc, salida = self._cli()
        self.assertEqual(rc, 0)
        lineas = salida.strip().splitlines()
        self.assertEqual(len(lineas), 4)
        self.assertIn(esperada, lineas)
        self.assertIn(gate_cola.linea_estado(str(self.gest), pr_nuevo), lineas)

    def test_relay_delega_el_subcomando_estado(self):
        import cli.relay as relay
        final = self.rojo()
        esperada = gate_cola.linea_estado(str(self.gest), final)
        salida = io.StringIO()
        with mock.patch("sweep.skill_sync.verificar", return_value=None), \
                contextlib.redirect_stdout(salida):
            rc = relay.main(["gate_cola", "estado", str(self.gest), "G-1"])
        self.assertEqual(rc, 0)
        self.assertEqual(salida.getvalue().strip(), esperada)


class Candado5Test(EstadoBase):
    def test_el_hijo_deja_gate_id_en_la_fila_del_registrador(self):
        antes = {nombre: getattr(mod, "_registrar_gate", None)
                 for nombre, mod in list(sys.modules.items())
                 if nombre.startswith("worktree.")}
        marcado = getattr(antes.get("worktree.origin"), "_medido", False)
        if marcado:  # otra corrida ya decoró: se fuerza una capa nueva y se restaura
            delattr(antes["worktree.origin"], "_medido")

        def restaurar():
            for nombre, original in antes.items():
                mod = sys.modules.get(nombre)
                if mod is not None and getattr(mod, "_registrar_gate", None) is not original:
                    mod._registrar_gate = original
            if marcado:
                antes["worktree.origin"]._medido = True
        self.addCleanup(restaurar)
        with mock.patch.object(sys, "argv",
                               ["queue.py", "ejecutar", str(self.gest), "G-7"]):
            gate_cola._instalar_registrador()
        fila = {"proyecto": "app", "inicio": gate_cola._ahora_iso(),
                "sha": SHA, "resultado": "ok"}
        origen._registrar_gate(str(self.project), fila)
        escritas = [json.loads(l) for l in
                    (self.gest / ".sesiones" / "gates.jsonl").read_text(
                        encoding="utf-8").splitlines() if l.strip()]
        self.assertEqual(escritas[-1]["gate_id"], "G-7")

    def test_reinstalar_no_apila_capas_y_gana_el_ultimo_gate(self):
        """CANDADO5-ORDEN: si otro test (o gate) ya decoró el escritor, la capa
        nueva envuelve al original; con dos capas la interna pisaba el gate_id."""
        previo = origen._registrar_gate
        self.addCleanup(lambda: setattr(origen, "_registrar_gate", previo))
        for gid in ("G-1", "G-8"):
            with mock.patch.object(sys, "argv", ["queue.py", "ejecutar", str(self.gest), gid]):
                gate_cola._instalar_registrador()
        self.assertIs(origen._registrar_gate._original, getattr(previo, "_original", previo))
        origen._registrar_gate(str(self.project), {"proyecto": "app", "inicio": gate_cola._ahora_iso(),
                                                   "sha": SHA, "resultado": "ok"})
        escritas = [json.loads(l) for l in
                    (self.gest / ".sesiones" / "gates.jsonl").read_text(
                        encoding="utf-8").splitlines() if l.strip()]
        self.assertEqual(escritas[-1]["gate_id"], "G-8")


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado6Test(EstadoBase):
    def test_aviso_de_rojo_lleva_la_linea_y_merge_ok_avisa_a_pm_y_po(self):
        final = self.rojo(ticket="T-6", quien="PM-x")
        enviados = []
        with mock.patch.object(inbox, "send",
                               side_effect=lambda r, to, src, txt: enviados.append(
                                   (r, to, src, txt)) or "M-1"):
            gate_cola._avisar(str(self.root), final, "rojo", SHA)
        self.assertEqual([e[1] for e in enviados], ["PM-x"])
        self.assertEqual(enviados[0][2], "gate-cola")
        self.assertEqual(enviados[0][3].removesuffix(" {clase:resultado}"),
                         "[encargo] " + gate_cola.linea_estado(str(self.root), final))
        self.assertIn("1 fallo:", enviados[0][3])
        merge = self.encolar("1" * 40, "merge", ticket="T-6M", quien="PM-x", pr=7)
        fin_merge = self.terminar(merge, "ok")
        enviados.clear()
        with mock.patch.object(inbox, "send",
                               side_effect=lambda r, to, src, txt: enviados.append(
                                   (r, to, src, txt)) or "M-2"):
            gate_cola._avisar(str(self.root), fin_merge, "ok", "1" * 40)
        # ESTADO-NO-ES-MENSAJE: el resultado silencioso al PO pasa a aviso
        # consultable; solo el PM de la línea recibe mensaje.
        self.assertEqual([e[1] for e in enviados], ["PM-x"])
        self.assertEqual(len({e[3].split(" {clase:")[0] for e in enviados}), 1)
        self.assertTrue(all(e[3].startswith("[aviso] ") for e in enviados))


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado7Test(EstadoBase):
    def test_merge_rojo_un_solo_bloqueo_con_la_linea(self):
        pedido = self.encolar("2" * 40, "merge", ticket="T-7", quien="PM-x", pr=8)
        enviados = []
        with mock.patch.object(gate_cola, "continuar_merge",
                               side_effect=ValueError("boom")), \
                mock.patch.object(inbox, "send",
                                  side_effect=lambda r, to, src, txt: enviados.append(
                                      (r, to, src, txt)) or "M-3"):
            estado, _detalle = gate_cola._ejecutar_merge(pedido)
        self.assertEqual(estado, "rojo")
        # RUTEO-POR-CLASE: el rojo de merge va al PM de la línea, no a los firmantes.
        self.assertEqual([e[1] for e in enviados], ["PM-x"])
        self.assertEqual(len({e[3] for e in enviados}), 1)
        for _root, _buzon, _src, texto in enviados:
            self.assertIn("[bloqueo]", texto)
            self.assertIn(pedido["id"], texto)
            self.assertIn(f"{pedido['id']} merge PR #8 T-7 (PM-x): rojo", texto)
            self.assertIn("boom", texto)
        with mock.patch.object(inbox, "send") as enviar:
            self.assertIsNone(gate_cola._avisar(str(self.root), pedido,
                                                "rojo", "2" * 40))
        enviar.assert_not_called()


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class Candado8Test(EstadoBase):
    def test_check_da_para_los_vivos_el_mismo_texto_que_linea_estado(self):
        self.encolar("3" * 40, "entrega", ticket="T-8", quien="PM-x", pr=2)
        self.encolar("4" * 40, "entrega", ticket="T-8B", quien="PM-y")
        vivos = gate_cola._leer(str(self.gest))
        esperadas = ["  " + gate_cola.linea_estado(str(self.gest), p) for p in vivos]
        with mock.patch.object(inbox.umbrales, "leer",
                               return_value={"gate_tope_s": 900}), \
                mock.patch.object(inbox, "send", return_value="M-4"):
            lineas, _flags = gate_cola.seccion_check(
                "/root", str(self.gest), datetime.datetime.now().astimezone())
        self.assertEqual([l for l in lineas if l.startswith("  ")], esperadas)


if __name__ == "__main__":
    unittest.main()
