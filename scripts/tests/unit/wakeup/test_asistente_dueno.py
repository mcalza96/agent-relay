"""Candados ASISTENTE-DUENO: toda pregunta al dueño llega a su asistente.

1. Configuración, una sola fuente: `asistente_dueno = "<buzón>"` en
   `.scrum.toml`, leída por `gestion`; sin la clave rige `claude`.
2. `[al-dueño]` es etiqueta válida y se entrega SIEMPRE en el buzón del
   asistente, venga de quien venga y vaya a quien vaya (igual que
   `[decisión-dueño]`). Con `asistente_dueno = "otro"`, un `[al-dueño]` del
   PO a un PM llega a `otro` y no a `claude`.
3. Sin la clave, `[decisión-dueño]` y los avisos de check siguen en `claude`.
4. Alarma: un `[al-dueño]` sin `[decisión-dueño]` que cite su M-NNN a los
   11 min genera un aviso al asistente, y uno solo; con respuesta que lo
   cita, ninguno. El umbral (`al_dueno_min`) es dato en umbrales, no literal.
5. Modo asistente: el despertar del asistente por un `[al-dueño]` entrega la
   instrucción explícita (canal directo, M-NNN y opciones).
6. Ningún literal `"claude"` como destino de `send` en `scripts/` fuera de la
   lectura de la clave (test de grep, como `harness-menciones`).
"""

import ast
import datetime
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")

# Candado global: recorre scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

import core.config as gestion  # noqa: E402
import messaging.to_owner as al_dueno  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)
T0 = "2026-11-19 10:00 -0300"


class AsistenteDuenoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": "2026-11-19 00:00 -0300"}, f)

    def tearDown(self):
        self.tmp.cleanup()

    def con_asistente(self, buzon):
        with open(str(config_local(self.tmp.name)), "w", encoding="utf-8") as f:
            f.write(f'gestion = "x"\nasistente_dueno = "{buzon}"\n')

    def avisos_asistente(self, buzon="claude"):
        return [m for m in inbox.messages(self.root, buzon)
                if m.sender == "check" and "pregunta al dueño sin respuesta" in m.text]

    def test_sin_clave_el_default_es_claude(self):
        self.assertIsNone(gestion.asistente_dueno(self.tmp.name))
        self.assertEqual(al_dueno.asistente(self.root), "claude")
        inbox.send(self.root, "PM-a", "PO", "[decisión-dueño] subir el cupo", T0)
        self.assertTrue(any("[decisión-dueño]" in m.text
                            for m in inbox.messages(self.root, "claude")))

    def test_al_dueno_es_etiqueta_valida(self):
        self.assertIn("al-dueño", inbox.ETIQUETAS)
        self.assertTrue(al_dueno.AL_DUENO_RE.search("[al-dueño] ¿descartamos?"))
        mid = inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?", T0)
        self.assertEqual(mid, "M-1")

    def test_al_dueno_llega_al_buzon_configurado_y_no_a_claude(self):
        self.con_asistente("otro")
        self.assertEqual(gestion.asistente_dueno(self.tmp.name), "otro")
        self.assertEqual(al_dueno.asistente(self.root), "otro")
        inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?", T0)
        otro = inbox.messages(self.root, "otro")
        self.assertEqual(len(otro), 1)
        self.assertIn("[al-dueño]", otro[0].text)
        self.assertEqual(inbox.messages(self.root, "claude"), [])
        # [decisión-dueño] también va al asistente configurado
        inbox.send(self.root, "PM-a", "PO", "[decisión-dueño] aprobado", T0)
        self.assertTrue(any("[decisión-dueño]" in m.text
                            for m in inbox.messages(self.root, "otro")))
        self.assertEqual(inbox.messages(self.root, "claude"), [])

    def test_sin_clave_decision_y_avisos_siguen_en_claude(self):
        # AVISOS-SOLO-CON-ACCION: sin '?' el [bloqueo] no escala; con él, sí.
        inbox.send(self.root, "PO", "PM-a", "[bloqueo] espero la base, ¿cuál?",
                   "2026-11-19 10:00 -0300")
        inbox.diagnostico(self.root, today=HOY, db_path=None)
        escalados = [m for m in inbox.messages(self.root, "claude")
                     if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(len(escalados), 1)
        self.assertIn("PO M-1", escalados[0].text)

    def test_alarma_a_los_11_min_un_solo_aviso(self):
        inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?", T0)
        inbox.diagnostico(self.root, today=HOY, db_path=None)
        avisos = self.avisos_asistente()
        self.assertEqual(len(avisos), 1)
        self.assertIn("PM-a M-1", avisos[0].text)
        # segunda corrida: sin duplicar
        inbox.diagnostico(self.root, today=HOY, db_path=None)
        self.assertEqual(len(self.avisos_asistente()), 1)

    def test_alarma_antes_del_umbral_no_avisa(self):
        inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?",
                   "2026-11-19 11:55 -0300")  # 5 min antes de HOY
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=None)
        self.assertTrue(any("pregunta pendiente: PM-a M-1 " in l for l in lineas))
        self.assertEqual(self.avisos_asistente(), [])

    def test_respuesta_con_cita_levanta_la_pregunta(self):
        inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?", T0)
        inbox.diagnostico(self.root, today=HOY, db_path=None)
        self.assertEqual(len(self.avisos_asistente()), 1)
        inbox.send(self.root, "claude", "PO", "[decisión-dueño] respondo PM-a M-1: sí", T0)
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=None)
        self.assertEqual([l for l in lineas if "pregunta pendiente:" in l], [])
        self.assertEqual(len(self.avisos_asistente()), 1)

    def test_respuesta_sin_cita_no_levanta_ni_duplica(self):
        inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?", T0)
        inbox.diagnostico(self.root, today=HOY, db_path=None)
        inbox.send(self.root, "claude", "PO", "[decisión-dueño] aprobado", T0)
        lineas, _ = inbox.diagnostico(self.root, today=HOY, db_path=None)
        self.assertTrue(any("pregunta pendiente: PM-a M-1 " in l for l in lineas))
        self.assertEqual(len(self.avisos_asistente()), 1)

    def test_umbral_es_dato_no_literal(self):
        self.assertEqual(umbrales.POR_DEFECTO["al_dueno_min"], 10)

    def test_despertar_del_asistente_entrega_instruccion(self):
        inbox.send(self.root, "claude", "PO", "[al-dueño] ¿descartamos A o B?", T0)
        aviso = inbox.resumen_wake(self.root, "claude")
        self.assertIsNotNone(aviso)
        self.assertIn("lleva esta pregunta al dueño ahora por el canal directo", aviso)
        self.assertIn("M-1", aviso)
        self.assertIn("A o B", aviso)
        # otro buzón sin tope: entrega normal
        inbox.send(self.root, "PM-a", "PO", "[al-dueño] ¿descartamos?", T0)
        self.assertIsNone(inbox.resumen_wake(self.root, "PM-a"))

    def test_cuota_avisa_al_asistente_configurado(self):
        enviados = []

        def enviar(root, to, sender, texto):
            enviados.append(to)
        ahora = datetime.datetime(2026, 11, 23, 10, 0, tzinfo=datetime.timezone.utc)
        hasta = ahora + datetime.timedelta(hours=1)
        self.assertTrue(wake_nucleo.atender_cuota(
            self.root, "codex", hasta, ["sid-1"], ahora=ahora, enviar=enviar))
        self.assertEqual(set(enviados), {"claude", "PO"})
        self.con_asistente("otro")
        enviados.clear()
        os.remove(wake_nucleo.ruta_cuota(self.root, "codex"))
        self.assertTrue(wake_nucleo.atender_cuota(
            self.root, "codex", hasta, ["sid-1"], ahora=ahora, enviar=enviar))
        self.assertEqual(set(enviados), {"otro", "PO"})

    def test_sin_literal_claude_como_destino_de_send(self):
        """Ningún `send`/`enviar` lleva `"claude"` como destino, ni una
        constante de destinos la nombra; solo el default en la lectura de
        la clave (`gestion.asistente_dueno`)."""
        hallados = []
        for dirpath, dirnames, nombres in os.walk(SCRIPTS):
            dirnames[:] = sorted(d for d in dirnames
                                 if d != "tests" and not d.startswith(".")
                                 and d != "__pycache__")
            for nombre in sorted(nombres):
                if not nombre.endswith(".py"):
                    continue
                ruta = os.path.join(dirpath, nombre)
                with open(ruta, encoding="utf-8") as f:
                    arbol = ast.parse(f.read(), filename=ruta)
                for nodo in ast.walk(arbol):
                    if (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Name)
                            and nodo.func.id == "enviar" and len(nodo.args) >= 2):
                        dest = nodo.args[1]
                    elif (isinstance(nodo, ast.Call) and isinstance(nodo.func, ast.Attribute)
                          and nodo.func.attr == "send" and len(nodo.args) >= 2):
                        dest = nodo.args[1]
                    else:
                        dest = None
                    if (isinstance(dest, ast.Constant) and dest.value in ("claude", "PO")):
                        hallados.append(f"{os.path.relpath(ruta, SCRIPTS)}: destino {dest.value!r}")
                for nodo in arbol.body:
                    if (isinstance(nodo, ast.Assign)
                            and any(isinstance(t, ast.Name) and t.id.isupper()
                                    for t in nodo.targets)
                            and isinstance(nodo.value, (ast.Tuple, ast.List))
                            and any(isinstance(e, ast.Constant) and e.value == "claude"
                                    for e in nodo.value.elts)):
                        hallados.append(f"{os.path.relpath(ruta, SCRIPTS)}: constante con 'claude'")
        self.assertEqual(hallados, [])


if __name__ == "__main__":
    unittest.main()
