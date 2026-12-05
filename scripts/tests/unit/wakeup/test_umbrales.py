"""Candado UMBRALES-UNICO (dueno M-406, parte 1): un solo archivo de umbrales.

- Los defaults globales valen exactamente los literales anteriores
  (movimiento puro: mismo valor, distinta direccion).
- Ningun lector (los 3 wake.py, despertar_nucleo, pr_watch) construye un
  umbral de tiempo con literales: todo numero de tiempo sale de umbrales.py.
- El archivo del proyecto (<gestion>/umbrales.json) sobrescribe por parcial;
  sin archivo rigen los defaults; el contenido invalido avisa en voz alta
  por stderr y cae a los defaults (nunca tumba wakes).
- Los lectores honran el archivo del proyecto (punta a punta con el harness).

Fuera del candado por diseno: los tests (fixtures con tiempos fijos),
presupuestos de ejecucion (`budget`, `older`, `timeout`) y defaults de CLI
que solo repiten la clave ya centralizada.
"""
import importlib.util
import contextlib
import io
import json
import os
import re
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from core import receipt_contract as contrato  # noqa: E402

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

def _cargar_wake_claude():
    _spec = importlib.util.spec_from_file_location(
        "wake_claude_umbrales", os.path.join(HERE, "../../adapters/claude/wake.py"))
    wake_claude = importlib.util.module_from_spec(_spec)
    sys.modules["wake_claude_umbrales"] = wake_claude
    _spec.loader.exec_module(wake_claude)
    return wake_claude


wake_claude = _cargar_wake_claude()

RAIZ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))))
UMBRALES_PY = script("umbrales")
# El candado recorre todo scripts/ y adapters/ (GATE): un tope como
# `TOPE_GATE = 900` vivia en dev_worktree.py y la lista corta LECTORES no
# lo veia. Fuera del candado: umbrales.py (el archivo unico) y los tests
# (fixtures con tiempos fijos). Solo .py: ningun TOML define topes.
# Construir un umbral con literales: `10 * 60`, `30 * 60 * 1000`, `12 * 3600`
# o ms pelados. Las divisiones de despliegue (`/ 60`) y los presupuestos
# (`= 30.0`) no definen umbrales y quedan fuera a proposito.
LITERAL = re.compile(r"\b\d[\d_]*\s*\*\s*(60|3600|1000)\b|\b(60000|3600000)\b")
# Nombres de umbrales anteriores: no pueden volver como asignacion.
# TOPE_GATE/GATE_TOPE/gate_tope: el tope del gate vivia en dev_worktree.py
# (GATE lo absorbe a gate_tope_s); TOPE_LINEA y TOPE_SERVIDORES son conteos,
# no tiempos, y quedan fuera a proposito.
NOMBRES_VIEJOS = ("ESPERA", "WAIT", "RECENT_MS", "JOB_TOPE_MS",
                  "BLOQUEO_STALE_MIN", "INACTIVIDAD_MIN", "IDLE", "STALE",
                  "PAUSE_IDLE", "PAUSE_ALERT", "POLL", "INTERVALO",
                  "OCUPADA_FRESCURA_S", "GRACIA_CIERRE_MIN",
                  "TOPE_GATE", "GATE_TOPE", "gate_tope")
ASIGNACION = re.compile(r"^\s*(?:%s)\s*=" % "|".join(NOMBRES_VIEJOS))

ESPERADOS = {
    "ocupada_frescura_s": 900,
    "idle_s": 1200, "stale_s": 43200,
    "recent_ms": 1800000, "job_tope_ms": 1800000,
    "inactividad_min": 60, "bloqueo_stale_min": 10,
    # DEV-DETENIDO-DESPIERTA: clave nueva, mismo valor que el default histórico
    # que fija el ticket; sin reemplazos, solo se agrega al candado literal.
    "detenido_min": 30,
    "pausa_idle_s": 300, "pausa_alerta_s": 900,
    "gracia_cierre_min": 30, "activos_min": 10,
    "pt_fallos_max": 0, "pt_test_max_s": 10,
    "gate_tope_s": 900,
    "reglas_entrega_s": 120,
    "frontera_lineas": 0,
    "aviso_ventana_s": 120,
    # WAKE-AGRUPADO: el ticket manda el umbral a umbrales (300 s por defecto).
    "ventana_wake_s": 300,
    "ticket_p90_s": 0, "gate_p90_s": 0, "cita_minima": 20,
    "dp_stop_min": 30, "dp_po_tecnica_min": 60, "dp_enjambre_min": 10,
    "dp_atasco_min": 15, "dp_atasco_wakes": 3, "dp_tope_reenvios": 5,
    "dp_aviso_max_mensajes": 10, "dp_aviso_max_chars": 8000,
    "pm_compactar_tokens": 120_000,
    # PM-SESION-ROTA (M-2330): R11 agrego la clave a POR_DEFECTO; ningun
    # historico cambia, solo se refleja aqui.
    "pm_rotar_tokens": 150_000_000,
    "al_dueno_min": 10,
    "main_rojo_min": 10,
    # CAZA-BUGS-MUSE: dos claves nuevas, sin cambiar ningún histórico.
    "caza_max_dia": 1,
    "delta_max_filas": 200,
    "dp_turno_sin_tokens_s": 300,
    "po_espera_min": 10,
    "cupo_ocioso_min": 10,
    "busy_largo_min": 20,
    # Enmienda M-1474: refleja las 2 claves que VIGIA-MEMORIA agrega a
    # POR_DEFECTO (point 6 del ticket); ningun historico cambia.
    # RECIBOS-SIN-BARRIDO-CUADRATICO punto 0: el dueno autorizo 60 s.
    "vigia_intervalo_s": 60,
    "vigia_huella_mb": 2048,
    # AVISOS-SOLO-CON-ACCION: umbrales nuevos, sin cambiar ningún histórico.
    "aviso_pm_sin_leer_min": 30,
    "pm_vivo_min": 10,
    "vigia_lento_s": 2,
    # PULSO-RELOJES (enmienda 19:4x): los relojes viven en POR_DEFECTO.
    "barrido_intervalo_s": 120,
    "kick_intervalo_s": 300,
    # GUARDA-RECURSOS: piso de GB libres para lanzar y tope de procesos relay
    # para la alarma; el dueño fijó ambos 2026-12-05.
    "gate_disco_min_gb": 20,
    "relay_procesos_alarma": 200,
}


class UmbralesTest(unittest.TestCase):
    def test_defaults_son_los_valores_historicos(self):
        self.assertEqual(umbrales.POR_DEFECTO, ESPERADOS)

    def test_sin_literales_de_tiempo_fuera_del_archivo(self):
        hallados = []
        for base in ("scripts", "adapters"):
            for dirpath, dirnames, filenames in os.walk(os.path.join(RAIZ, base)):
                dirnames.sort()
                if "tests" in os.path.relpath(dirpath, RAIZ).split(os.sep):
                    dirnames[:] = []
                    continue
                for nombre in sorted(filenames):
                    if not nombre.endswith(".py"):
                        continue
                    if os.path.abspath(os.path.join(dirpath, nombre)) == os.path.abspath(UMBRALES_PY):
                        continue
                    rel = os.path.relpath(os.path.join(dirpath, nombre), RAIZ)
                    with open(os.path.join(RAIZ, rel), encoding="utf-8") as f:
                        for i, linea in enumerate(f, 1):
                            if LITERAL.search(linea):
                                hallados.append(f"{rel}:{i}: {linea.strip()}")
                            if ASIGNACION.match(linea):
                                hallados.append(f"{rel}:{i}: {linea.strip()}")
        self.assertEqual(hallados, [])

    def test_sin_archivo_rigen_defaults_en_silencio(self):
        with tempfile.TemporaryDirectory() as tmp:
            with contextlib.redirect_stderr(io.StringIO()) as ruido:
                self.assertEqual(umbrales.leer(tmp), umbrales.POR_DEFECTO)
            self.assertEqual(ruido.getvalue(), "")

    def test_proyecto_sobrescribe_parcial(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = os.path.join(tmp, "g")
            os.makedirs(os.path.join(gestion, "inbox"))
            with open(os.path.join(gestion, "umbrales.json"), "w") as f:
                json.dump({"dp_po_tecnica_min": 42, "dp_stop_min": 7}, f)
            u = umbrales.leer(os.path.join(gestion, "inbox"))
            self.assertEqual(u["dp_po_tecnica_min"], 42)
            self.assertEqual(u["dp_stop_min"], 7)
            self.assertEqual(u["ocupada_frescura_s"],
                             umbrales.POR_DEFECTO["ocupada_frescura_s"])

    def test_invalido_cae_a_defaults_con_aviso(self):
        casos = ('{"dp_po_tecnica_min": "mucho"}', '{"inexistente": 1}',
                 '{"ocupada_frescura_s": -5}', '[1, 2]',
                 '{"dp_atasco_wakes": true}',
                 '{"dp_po_tecnica_min": 42', '', 'basura sin json')
        for texto in casos:
            with tempfile.TemporaryDirectory() as tmp:
                with open(os.path.join(tmp, "umbrales.json"), "w") as f:
                    f.write(texto)
                with contextlib.redirect_stderr(io.StringIO()) as ruido:
                    self.assertEqual(umbrales.leer(tmp), umbrales.POR_DEFECTO,
                                     msg=texto)
                aviso = ruido.getvalue()
                self.assertIn("umbrales.json", aviso, msg=texto)
                self.assertIn("[bloqueo]", aviso, msg=texto)

    def test_leer_devuelve_copias(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = umbrales.leer(tmp)
            a["idle_s"] = -1
            self.assertEqual(umbrales.leer(tmp)["idle_s"],
                             umbrales.POR_DEFECTO["idle_s"])

    def test_driver_sin_espera_aunque_el_proyecto_tenga_umbrales(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = os.path.join(tmp, "g")
            root = os.path.join(gestion, "inbox")
            os.makedirs(root)
            with open(os.path.join(gestion, "umbrales.json"), "w") as f:
                json.dump({"dp_po_tecnica_min": 0,
                           "ocupada_frescura_s": 0}, f)
            inbox.send(root, "PM-cc", "dev", '[encargo] hola')  # DESPERTAR-CON-MENSAJES: [aviso] ya no despierta
            # El bucle ya vive en el núcleo; el driver solo aporta su puerto.
            import wakeup.wake as despertar

            class PuertoOcupado:
                def encontrar(self, _root, _pm):
                    return "sid-x"

                def estado(self, _sid):
                    return {"estado": "ocupada", "desde": ""}

            with mock.patch.object(despertar, "_crear_puerto",
                                   return_value=PuertoOcupado()), \
                    mock.patch.object(despertar, "migrar"), \
                    mock.patch("wakeup.sessions.registry",
                               return_value={"PM-cc": {"harness": "claude",
                                                       "id": "sid-x"}}):
                rc, r = despertar.despertar(root, "PM-cc")
            # DESPERTAR-SIN-ESPERA: ocupada nunca duerme, registra busy y vuelve.
            self.assertEqual(rc, 0)
            self.assertIn("busy: sid-x", r)


class ConfigUnicaTopesTest(unittest.TestCase):
    """Enmienda 19:4x: `[topes]` se lee via `contrato.leer`, nunca a mano."""

    def test_topes_del_config_sobrescriben_el_default(self):
        with tempfile.TemporaryDirectory() as tmp:
            os.makedirs(os.path.join(tmp, ".agent-relay"))
            with open(os.path.join(tmp, contrato.RUTA_CONFIG), "w") as f:
                f.write("[topes]\ndp_po_tecnica_min = 42\nbarrido_intervalo_s = 7\n")
            u = umbrales.leer(tmp)
            self.assertEqual(u["dp_po_tecnica_min"], 42)
            self.assertEqual(u["barrido_intervalo_s"], 7)
            self.assertEqual(u["ocupada_frescura_s"],
                             umbrales.POR_DEFECTO["ocupada_frescura_s"])

    def test_topes_invalidos_caen_a_defaults_con_aviso(self):
        casos = ("[topes]\ndp_po_tecnica_min = 'mucho'\n",
                 "[topes]\ninexistente = 1\n",
                 "[topes]\nocupada_frescura_s = -5\n",
                 "[topes]\nbarrido_intervalo_s = true\n")
        for texto in casos:
            with tempfile.TemporaryDirectory() as tmp:
                os.makedirs(os.path.join(tmp, ".agent-relay"))
                with open(os.path.join(tmp, contrato.RUTA_CONFIG), "w") as f:
                    f.write(texto)
                with contextlib.redirect_stderr(io.StringIO()) as ruido:
                    self.assertEqual(umbrales.leer(tmp),
                                     umbrales.POR_DEFECTO, msg=texto)
                aviso = ruido.getvalue()
                self.assertIn("proyecto.toml", aviso, msg=texto)
                self.assertIn("[bloqueo]", aviso, msg=texto)

    def test_sin_seccion_topes_rigen_defaults_en_silencio(self):
        with tempfile.TemporaryDirectory() as tmp:
            os.makedirs(os.path.join(tmp, ".agent-relay"))
            with open(os.path.join(tmp, contrato.RUTA_CONFIG), "w") as f:
                f.write("[project]\njunit = 'x.xml'\n")
            with contextlib.redirect_stderr(io.StringIO()) as ruido:
                self.assertEqual(umbrales.leer(tmp), umbrales.POR_DEFECTO)
            self.assertEqual(ruido.getvalue(), "")

    def test_topes_del_proyecto_real_validan_sin_aviso(self):
        """Una clave de [topes] sin declarar en POR_DEFECTO anula el bloque entero.

        Pasó el 2026-12-01 con `frontera_lineas`: de 00:51 a 12:0x rigieron los
        defaults (detenido_min, vigia_intervalo_s, main_rojo_min…) sin que nada fallara.
        """
        raiz = os.path.dirname(HERE)  # HERE es scripts/
        with contextlib.redirect_stderr(io.StringIO()) as ruido:
            umbrales.leer(raiz)
        self.assertNotIn("[bloqueo]", ruido.getvalue())

    def test_relojes_tienen_un_solo_registro_en_por_defecto(self):
        self.assertEqual(umbrales.POR_DEFECTO["barrido_intervalo_s"], 120)
        self.assertEqual(umbrales.POR_DEFECTO["kick_intervalo_s"], 300)
        self.assertEqual(umbrales.barrido_intervalo_s,
                         umbrales.POR_DEFECTO["barrido_intervalo_s"])


if __name__ == "__main__":
    unittest.main()
