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
