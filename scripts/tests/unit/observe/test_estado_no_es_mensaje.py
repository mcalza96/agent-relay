"""ESTADO-NO-ES-MENSAJE: el estado se consulta; solo la alarma sostenida avisa.

Candados (rojos sin el fix):
1. `ruteo.enviar(clase="estado")` no escribe en buzones y anota una fila.
2. La misma clave 5 veces: una fila, con `desde` del primer envío.
3. Aviso de estado: no se llama a `despierta` ni a `inbox.send`.
4. `relay estado` lista el aviso activo y no el vencido.
5. Clave activa 14 min: 0 `[al-dueño]`; 16 min: exactamente uno al asistente.
6. 40 min y 10 pasadas: sigue habiendo un solo `[al-dueño]`.
7. Se apaga, vuelve y dura 16 min: segundo `[al-dueño]`.
8. El `[al-dueño]` no entra en `_decisiones_pendientes`.
9. Estructural: ni `estado_avisos.py` ni `ruteo.py` nombran un puerto;
   ningún adapter los importa.
10. `al_dueno.escala` al buzón que debe responder: no escribe mensaje.
11. PR sin UI con `po` sin firma: el PO no recibe fila ni firma pendiente.
12. El aviso de despertar del PO empieza con la línea de salud.

Todo con dobles: sin gh, sin subprocesos y sin buzones reales.
"""
import contextlib
import datetime
import io
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import tests  # noqa: E402,F401 — aísla el candado global, el turno y los procesos
import messaging.to_owner as al_dueno  # noqa: E402
import observe.role_status as estado  # noqa: E402
import messaging.state_notices as estado_avisos  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.roles as roles  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

CANDADO_GLOBAL = True  # el candado 9 recorre `adapters/`

T0 = 1_800_000_000.0
MIN = umbrales.SEG_POR_MIN
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def _cuando(ts: float) -> str:
    return datetime.datetime.fromtimestamp(ts, datetime.timezone.utc).strftime(inbox.FMT)


class PuertoDoble:
    """Puerto mínimo: entrega los avisos a una lista, sin procesos."""

    def __init__(self, sid="sid-estado"):
        self.sid = sid
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "inactiva", "despertable": True}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True


class EstadoNoEsMensajeTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir(parents=True)
        (self.gestion / "epic-A").mkdir(parents=True)
        (self.gestion / "epic-A" / "STATUS.md").write_text(CABECERA, encoding="utf-8")
        vivos = mock.patch.object(wake_nucleo, "vivos_en", return_value=(2, []))
        vivos.start()
        self.addCleanup(vivos.stop)
        decisiones = mock.patch.object(inbox, "_decisiones_pendientes", return_value=[])
        decisiones.start()
        self.addCleanup(decisiones.stop)

    def filas(self):
        return estado_avisos.filas(str(self.root))

    def anota(self, remitente, texto, *, ahora=T0, pr=None, ticket=None):
        return estado_avisos.anotar(str(self.root), remitente, texto,
                                    ahora=ahora, pr=pr, ticket=ticket)

    def avisos_al_dueno(self):
        return [m for m in inbox.messages(str(self.root), al_dueno.asistente(str(self.root)))
                if m.sender == "check" and "[al-dueño]" in (m.text or "")]

    def estado_cli(self, rol="po"):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = estado.main([str(self.root), "--rol", rol])
        self.assertEqual(rc, 0)
        return salida.getvalue()

    # 1
    def test_01_estado_no_escribe_buzones_y_anota_una_fila(self):
        inbox.send(str(self.root), "PO", "PM-x", "[encargo] previo en el PO")
        antes = {pm: [m.row() for m in inbox.messages(str(self.root), pm)]
                 for pm in inbox.mailboxes(str(self.root))}
        ruteo.enviar(str(self.root), "estado", "check", "[aviso] sin leer > 10 min")
        despues = {pm: [m.row() for m in inbox.messages(str(self.root), pm)]
                   for pm in inbox.mailboxes(str(self.root))}
        self.assertEqual(despues, antes)
        self.assertEqual(len(self.filas()), 1)

    # 2
    def test_02_misma_clave_cinco_veces_una_fila_con_desde_del_primero(self):
        for n in range(5):
            self.anota("check", "[aviso] sin leer > 10 min", ahora=T0 + n * 10)
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["desde"], T0)
        self.assertEqual(filas[0]["ultimo"], T0 + 40)

    # 3
    def test_03_aviso_de_estado_no_despierta_ni_envia(self):
        with mock.patch.object(inbox, "despierta", side_effect=AssertionError("despierta")), \
                mock.patch.object(inbox, "send", side_effect=AssertionError("send")):
            ruteo.enviar(str(self.root), "estado", "check", "[aviso] cupo ocioso")
        self.assertEqual(len(self.filas()), 1)
        self.assertEqual(ruteo.modo_de("estado"), "consultable")

    # 4
    def test_04_estado_lista_activo_y_no_el_vencido(self):
        ahora = time.time()
        self.anota("check", "[aviso] clave-activa-viva", ahora=ahora - 10)
        self.anota("check", "[aviso] clave-vencida", ahora=ahora - 10 * umbrales.barrido_intervalo_s)
        salida = self.estado_cli()
        self.assertIn("clave-activa-viva", salida)
        self.assertNotIn("clave-vencida", salida)

    # 5
    def test_05_catorce_minutos_cero_diecesiseis_uno(self):
        for minuto in (0, 3, 6, 9, 12, 14):
            self.anota("check", "[aviso] fondo sin pasada", ahora=T0 + minuto * MIN)
        self.assertEqual(estado_avisos.revisar_alarma(
            str(self.root), ahora=T0 + 14 * MIN), [])
        self.assertEqual(self.avisos_al_dueno(), [])
        self.anota("check", "[aviso] fondo sin pasada", ahora=T0 + 16 * MIN)
        emitidas = estado_avisos.revisar_alarma(str(self.root), ahora=T0 + 16 * MIN)
        self.assertEqual(len(emitidas), 1)
        avisos = self.avisos_al_dueno()
        self.assertEqual(len(avisos), 1)
        self.assertEqual(avisos[0].sender, "check")
        self.assertIn("fondo sin pasada", avisos[0].text)

    # 6
    def test_06_una_sola_alarma_en_cuarenta_minutos_y_diez_pasadas(self):
        for minuto in range(0, 41, 4):
            self.anota("check", "[aviso] reap lento", ahora=T0 + minuto * MIN)
            estado_avisos.revisar_alarma(str(self.root), ahora=T0 + minuto * MIN)
        for _ in range(10):
            estado_avisos.revisar_alarma(str(self.root), ahora=T0 + 40 * MIN)
        self.assertEqual(len(self.avisos_al_dueno()), 1)

    # 7
    def test_07_apagada_vuelve_y_cuenta_de_nuevo(self):
        for minuto in (0, 3, 6, 9, 12, 15, 16):
            self.anota("check", "[aviso] fondo sin pasada", ahora=T0 + minuto * MIN)
            estado_avisos.revisar_alarma(str(self.root), ahora=T0 + minuto * MIN)
        self.assertEqual(len(self.avisos_al_dueno()), 1)
        self.assertEqual(estado_avisos.revisar_alarma(
            str(self.root), ahora=T0 + 30 * MIN), [])
        for minuto in (30, 33, 36, 39, 42, 45, 46):
            self.anota("check", "[aviso] fondo sin pasada", ahora=T0 + minuto * MIN)
            estado_avisos.revisar_alarma(str(self.root), ahora=T0 + minuto * MIN)
        self.assertEqual(len(self.avisos_al_dueno()), 2)

    # 8
    def test_08_alarma_no_es_pregunta_pendiente(self):
        self.anota("check", "[aviso] fondo sin pasada", ahora=T0)
        self.anota("check", "[aviso] fondo sin pasada", ahora=T0 + 16 * MIN)
        estado_avisos.revisar_alarma(str(self.root), ahora=T0 + 16 * MIN)
        corte = datetime.datetime.fromtimestamp(T0, datetime.timezone.utc)
        self.assertEqual(inbox._decisiones_pendientes(str(self.root), corte), [])
        self.assertEqual(al_dueno.preguntas_pendientes(str(self.root), corte), [])

    # 9
    def test_09_sin_puertos_en_el_nucleo_ni_import_en_adapters(self):
        raiz = Path(__file__).resolve().parents[4]
        nombres = ("messaging/state_notices.py", "messaging/routing.py")
        prohibidos = ("claude", "codex", "opencode", "cursor")
        for nombre in nombres:
            texto = (raiz / "scripts" / nombre).read_text(encoding="utf-8")
            for prohibido in prohibidos:
                self.assertNotIn(prohibido, texto.lower(), (nombre, prohibido))
        for archivo in (raiz / "adapters").rglob("*.py"):
            texto = archivo.read_text(encoding="utf-8")
            self.assertNotIn("import estado_avisos", texto, str(archivo))
            self.assertNotIn("import ruteo", texto, str(archivo))

    # 10
    def test_10_escala_al_buzon_que_debe_responder_no_escribe(self):
        cuando = _cuando(time.time() - 2 * 3600)
        inbox.send(str(self.root), "claude", "PM-x", "[bloqueo] sin respuesta", cuando)
        pendientes = [(pm, m) for pm in inbox.mailboxes(str(self.root))
                      for m in inbox.messages(str(self.root), pm)]
        al_dueno.escala(str(self.root), pendientes,
                        datetime.datetime.now().astimezone(), "claude")
        # OBLIGACION-ABIERTA: antes el obligado era el propio buzón y no se
        # escribía nada; ahora ese caso va por [al-dueño] (push al teléfono),
        # nunca por un [encargo] de resumen a uno mismo.
        propios = [m for m in inbox.messages(str(self.root), "claude")
                   if m.sender == "check" and "escalar a claude" in m.text]
        duenos = [m for m in inbox.messages(str(self.root), "claude")
                  if m.sender == "check" and "[al-dueño] obligación vencida" in m.text]
        self.assertEqual(propios, [])
        self.assertEqual(len(duenos), 1)

    # 11
    def test_11_pr_sin_ui_no_da_fila_ni_firma_al_po(self):
        inbox.send(str(self.root), "PO", "PM-x", "[encargo] previo")
        antes = len(inbox.messages(str(self.root), "PO"))
        ruteo.enviar(str(self.root), "estado", "registrar-pr",
                     "[aviso] PR #9 registrado sin UI head abcdef123456): sin acción requerida.",
                     pr=9)
        self.assertEqual(len(inbox.messages(str(self.root), "PO")), antes)
        firmas = self.estado_cli().split("Firmas pendientes:")[1].split(
            "Autorizaciones y decisiones pendientes:")[0]
        self.assertNotIn("PR #9", firmas)

    # 12
    def test_12_despertar_del_po_empieza_con_la_linea_de_salud(self):
        import wakeup.wake as despertar  # perezoso: fija `lanzar` tarde, como en el resto de la suite
        pm_sessions.save(str(self.root), {
            roles.po(str(self.root)): {"harness": "doble", "id": "sid-estado"}})
        inbox.send(str(self.root), roles.po(str(self.root)), "PM-x", "[encargo] M-1 haz X")
        puerto = PuertoDoble()
        with mock.patch.object(despertar, "_texto_ancla", return_value=""), \
                mock.patch.object(estado, "linea_salud", return_value="salud:centinela"):
            rc, _ = despertar.despertar(str(self.root), roles.po(str(self.root)),
                                        crear=lambda h, r: puerto)
        self.assertEqual(rc, 0)
        self.assertEqual(len(puerto.enviados), 1)
        self.assertTrue(puerto.enviados[0][1].startswith("salud:centinela"),
                        puerto.enviados[0][1])


if __name__ == "__main__":
    unittest.main()
