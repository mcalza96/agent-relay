"""WAKE-AGRUPADO: criterios 1 y 2 del ticket, sin procesos ni harness real.

1. Un [aviso]/[oportunidades] que llega dentro de `ventana_wake_s` tras el
   último despertar del buzón espera; [encargo]/[bloqueo]/[decisión-dueño]/
   [urgente] despiertan al tiro. El despertar posterior lleva todos los ids.
2. El aviso de skill va solo a buzones con pedido vivo o mensaje propio en
   24 h, y los avisos sin leer previos se reemplazan por el más nuevo.

Todos los dobles son el log y el buzón en un temporal: determinista.
"""
import datetime
import os
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from sweep import skill_sync  # noqa: E402 -- módulo dueño, no el alias skill_al_dia
import wakeup.wake_core as nucleo  # noqa: E402 -- núcleo real del despertar
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.thresholds as umbrales  # noqa: E402


class Msg:
    def __init__(self, mid, texto=""):
        self.id = mid
        self.text = texto


class BaseAgrupacion(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def sembrar_woke(self, hace_s):
        """Escribe un `woke` del buzón hace `hace_s` segundos."""
        self.escribir_woke(hace_s)

    def escribir_woke(self, hace_s):
        when = datetime.datetime.now().astimezone() - datetime.timedelta(seconds=hace_s)
        with open(nucleo.ruta_log(self.root), "w", encoding="utf-8") as f:
            f.write(f"{when.strftime(nucleo.FORMATO)} PM-x woke ses-1 for M-0\n")

    def bucle(self, mensajes, entregados, registro):
        anunciados = set()

        def entregar(sid, texto):
            entregados.append((sid, texto))
            anunciados.update(m.id for m in mensajes)
            return True

        def registrar(what):
            registro.append(what)
            if what.startswith("woke "):
                nucleo.registrar(self.root, "PM-x", what)  # como el driver

        return nucleo.bucle_despertar(
            self.root, "PM-x",
            no_leidos=lambda: list(mensajes),
            anunciados=lambda sid: anunciados,
            encontrar_sesion=lambda: "ses-1",
            ocupada=lambda sid: False,
            construir_aviso=lambda ids: " ".join(ids),
            entregar=entregar,
            registrar_decision=registrar,
            mensaje_sin_sesion=lambda: "skipped",
            ventana_s=float(umbrales.leer(self.root).get("ventana_wake_s", 0)))


class VentanaAgrupacionTest(BaseAgrupacion):
    def test_umbral_vive_en_umbrales(self):
        self.assertEqual(umbrales.leer(self.root).get("ventana_wake_s"), 300)

    def test_dos_avisos_a_60s_dan_un_solo_despertar(self):
        self.sembrar_woke(60)  # último despertar hace 60 s: dentro de la ventana
        mensajes = [Msg("M-1", "[aviso] skill actualizada"),
                    Msg("M-2", "[aviso] tercera entrega")]
        entregados, registro = [], []
        primera = self.bucle(mensajes, entregados, registro)
        self.assertEqual(entregados, [],
                         f"el primer [aviso] despertó dentro de la ventana: {primera}")
        self.assertIn("agrupado:", primera)
        self.assertIn("M-1", registro[-1])
        # 60 s después, el segundo [aviso] sigue dentro de la ventana.
        segunda = self.bucle(mensajes, entregados, registro)
        self.assertEqual(entregados, [],
                         f"el segundo [aviso] despertó dentro de la ventana: {segunda}")
        # Vencida la ventana, un solo despertar lleva los dos mensajes juntos.
        self.escribir_woke(400)
        tercera = self.bucle(mensajes, entregados, registro)
        self.assertEqual(len(entregados), 1,
                         f"esperaba 1 despertar, hubo {len(entregados)}: {tercera}")
        self.assertEqual(entregados[0][1], "M-1 M-2")

    def test_secuencia_del_ticket_aviso_aviso_uno_y_aviso_encargo_dos(self):
        # Sin despertar previo, el primer [aviso] despierta; el segundo, 60 s
        # después, se absorbe: 1. Si el segundo es [encargo]: 2.
        for segundo, esperado in (("[aviso] segundo", 1), ("[encargo] segundo", 2)):
            with self.subTest(segundo=segundo, esperado=esperado):
                with tempfile.TemporaryDirectory() as tmp:
                    self.root = os.path.join(tmp, "inbox")
                    os.makedirs(self.root)
                    entregados, registro = [], []
                    self.bucle([Msg("M-1", "[aviso] primero")], entregados, registro)
                    self.assertEqual(len(entregados), 1, "el primer aviso despierta")
                    # 60 s después: el log ya tiene el `woke` del primer turno.
                    self.bucle([Msg("M-1", "[aviso] primero"),
                                Msg("M-2", segundo)], entregados, registro)
                    self.assertEqual(len(entregados), esperado,
                                     f"{segundo}: esperaba {esperado} despertares, "
                                     f"hubo {len(entregados)}")

    def test_oportunidades_tambien_entra_en_la_ventana(self):
        self.sembrar_woke(60)
        entregados, registro = [], []
        linea = self.bucle([Msg("M-1", "[oportunidades] mirar T-1")],
                           entregados, registro)
        self.assertEqual(entregados, [], f"[oportunidades] despertó: {linea}")
        self.assertIn("agrupado:", linea)

    def test_encargo_bloqueo_decision_y_urgente_despiertan_al_tiro(self):
        for etiqueta in ("encargo", "bloqueo", "decisión-dueño", "urgente"):
            with self.subTest(etiqueta=etiqueta):
                self.escribir_woke(60)
                entregados, registro = [], []
                linea = self.bucle([Msg("M-1", f"[{etiqueta}] abre turno")],
                                   entregados, registro)
                self.assertEqual(len(entregados), 1,
                                 f"[{etiqueta}] no despertó al tiro: {linea}")

    def test_sin_despertar_previo_no_agrupa(self):
        entregados, registro = [], []
        linea = self.bucle([Msg("M-1", "[aviso] sin historial")],
                           entregados, registro)
        self.assertEqual(len(entregados), 1, f"sin log no debía agrupar: {linea}")

    def test_ultimo_despertar_no_lee_desde_el_principio(self):
        """R2: con un log grande solo se lee la cola, nunca desde el inicio."""
        ruta = nucleo.ruta_log(self.root)
        futuro = datetime.datetime.now().astimezone() + datetime.timedelta(days=1)
        # FORMATO es a minuto: sin segundos para que el timestamp escrito y el
        # esperado sean exactamente el mismo.
        reciente = (datetime.datetime.now().astimezone() - datetime.timedelta(minutes=1))
        reciente = reciente.replace(second=0, microsecond=0)
        with open(ruta, "w", encoding="utf-8") as f:
            # Trampa al principio: fuera de la cola de 256 KB. El código viejo
            # la lee y gana al ser el timestamp mayor; el nuevo no la ve.
            f.write(f"{futuro.strftime(nucleo.FORMATO)} PM-x woke ses-vieja for M-viejo\n")
            f.write("[relleno] " * 30000 + "\n")
            f.write(f"{reciente.strftime(nucleo.FORMATO)} PM-x woke ses-nueva for M-nuevo\n")

        seeks = []
        real_open = open

        class ConEspia:
            def __init__(self, f):
                self._f = f

            def __enter__(self):
                self._f.__enter__()
                return self

            def __exit__(self, *args):
                return self._f.__exit__(*args)

            def seek(self, *args, **kwargs):
                seeks.append(args)
                return self._f.seek(*args, **kwargs)

            def tell(self):
                return self._f.tell()

            def read(self, *args, **kwargs):
                return self._f.read(*args, **kwargs)

            def __iter__(self):
                return iter(self._f)

        def abrir(nombre, *args, **kwargs):
            f = real_open(nombre, *args, **kwargs)
            return ConEspia(f) if nombre == ruta else f

        with mock.patch("builtins.open", side_effect=abrir):
            ultimo = nucleo.ultimo_despertar(self.root, "PM-x")

        self.assertGreaterEqual(
            len(seeks), 2, f"el log se leyó desde el principio, sin seek a la cola: {seeks}")
        self.assertIsNotNone(ultimo)
        self.assertAlmostEqual(ultimo, reciente.timestamp(), delta=2,
                               msg="se usó el woke del principio, fuera de la cola")


class InterfazPublicaTest(unittest.TestCase):
    def test_reemplazar_es_publico_en_routing(self):
        from messaging import routing
        self.assertTrue(callable(getattr(routing, "reemplazar", None)),
                        "routing no expone reemplazar; skill_sync tendría que usar _reemplazar")


GIT_MD = lambda skill, *args: "SKILL.md\n"  # noqa: E731 -- doble de `git diff --name-only`


class AvisoSkillTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def test_buzon_sin_pedido_ni_mensaje_no_recibe_el_aviso(self):
        with open(os.path.join(self.root, "PM-vacio.md"), "w", encoding="utf-8"):
            pass
        inbox.send(self.root, "PM-activo", "PM-otro", "[encargo] M-1 haz X")
        registro = {"PM-activo": {"id": "s-activo"}, "PM-vacio": {"id": "s-vacio"}}
        enviados = []

        def enviar(raiz, to, texto):
            enviados.append(to)
            return "M-99"

        with mock.patch.object(inbox, "mailboxes",
                               return_value=["PM-activo", "PM-vacio"]), \
                mock.patch.object(pm_sessions, "registry", return_value=registro):
            skill_sync._avisar_actualizada(
                enviar, None, self.root, GIT_MD, "/skill", "viejo", "nuevo")
        self.assertEqual(enviados, ["PM-activo"],
                         f"el buzón inactivo recibió el aviso: {enviados}")

    def test_tres_avisos_seguidos_dejan_uno_sin_leer(self):
        inbox.send(self.root, "PM-activo", "PM-otro", "[encargo] M-1 haz X")
        registro = {"PM-activo": {"id": "s-activo"}}
        with mock.patch.object(inbox, "mailboxes", return_value=["PM-activo"]), \
                mock.patch.object(pm_sessions, "registry", return_value=registro):
            for sha in ("aaa", "bbb", "ccc"):
                skill_sync._avisar_actualizada(
                    skill_sync._enviar, None, self.root, GIT_MD, "/skill", "viejo", sha)
        sin_leer = [m for m in inbox.messages(self.root, "PM-activo")
                    if m.unread and m.text.startswith("[aviso] skill actualizada")]
        self.assertEqual(len(sin_leer), 1,
                         f"quedaron {len(sin_leer)} avisos de skill sin leer")
        self.assertIn("ccc", sin_leer[0].text)


if __name__ == "__main__":
    unittest.main()
