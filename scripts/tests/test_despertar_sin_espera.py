"""DESPERTAR-SIN-ESPERA: con la sesion ocupada el despertar registra busy y termina.

Candados del ticket (dueno 2026-11-24: lanzar y terminar):
- con la sesion ocupada, `bucle_despertar` NO llama a `dormir` y devuelve `busy: <sid>`;
- con la sesion libre, el despertar entrega igual que antes;
- un buzon con no-leidos cuya sesion estaba ocupada se despierta en la
  siguiente pasada (doble del barrido, sin `sleep`): nada se marca como
  anunciado en la pasada `busy`.
- tope anti-cuelgue (M-85): con el doble estancado el bucle corta con
  `error: tope de rondas` en vez de entregar en infinito.

Determinista, sin procesos ni base real: el nucleo con dobles en memoria y
`despertar.despertar` contra un puerto falso.
"""
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import despertar  # noqa: E402
import despertar_nucleo as nucleo  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402


class Msg:
    def __init__(self, id):
        self.id = id


def bucle(buzon, ocupada, entregados, registro, dormir):
    anunciadas = set()  # como ids_anunciados sobre .wakes.log: lo entregado no reintenta
    # Tope del test (M-85): si el doble no avanza, fallar explicito en vez
    # de colgar con memoria creciente. Un turno sano entrega 1 vez.
    llamadas = []

    def entregar(sid, texto):
        llamadas.append((sid, texto))
        assert len(llamadas) <= 5, (
            f"el doble no avanza: {len(llamadas)} entregas sin marcar anunciado")
        entregados.append((sid, texto))
        anunciadas.update(m.id for m in buzon)
        return True

    return nucleo.bucle_despertar(
        "/tmp", "PM-x",
        no_leidos=lambda: list(buzon),
        anunciados=lambda sid: set(anunciadas),
        encontrar_sesion=lambda: "ses-1",
        ocupada=ocupada,
        construir_aviso=lambda ids: f"aviso {','.join(ids)}",
        entregar=entregar,
        registrar_decision=registro.append,
        mensaje_sin_sesion=lambda: "skipped",
        espera=1800, intervalo=20, dormir=dormir)


class NucleoSinEsperaTest(unittest.TestCase):
    def test_ocupada_no_duerme_devuelve_busy_y_no_entrega(self):
        """Rojo sin el fix: el bucle llamaba a dormir ante ocupada."""
        buzon = [Msg("M-1")]
        entregados, registro = [], []
        llamadas = []

        def dormir(s):
            llamadas.append(s)
            raise AssertionError("no debe dormir ante ocupada")

        self.assertEqual(
            bucle(buzon, lambda sid: True, entregados, registro, dormir),
            "busy: ses-1")
        self.assertEqual(llamadas, [])
        self.assertEqual(entregados, [])
        self.assertEqual(registro, ["busy: ses-1"])

    def test_ocupada_no_marca_nada_como_anunciado(self):
        """La pasada busy deja los no-leidos intactos: la siguiente lo intenta."""
        buzon = [Msg("M-1")]
        entregados, registro = [], []
        estado = {"ocupada": True}

        def prohibido(s):
            raise AssertionError("no debe dormir ante ocupada")

        bucle(buzon, lambda sid: estado["ocupada"], entregados, registro,
              dormir=prohibido)
        estado["ocupada"] = False
        self.assertEqual(
            bucle(buzon, lambda sid: estado["ocupada"], entregados, registro,
                  dormir=lambda s: None),
            "nothing new unread")
        self.assertEqual(entregados, [("ses-1", "aviso M-1")])

    def test_libre_entrega_igual_que_antes(self):
        buzon = [Msg("M-1")]
        entregados, registro = [], []
        self.assertEqual(
            bucle(buzon, lambda sid: False, entregados, registro,
                  dormir=lambda s: None),
            "nothing new unread")
        self.assertEqual(entregados, [("ses-1", "aviso M-1")])
        self.assertIn("woke ses-1 for M-1", registro)


class Falso:
    """Doble del puerto con ocupada configurable (memoria, sin procesos)."""

    def __init__(self, sid="ses-1"):
        self.sid = sid
        self.ocupada = False
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "ocupada" if self.ocupada else "libre", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True


class BucleEstancadoTest(unittest.TestCase):
    """Candado M-85: con el doble estancado el bucle corta con fallo
    explicito, nunca cuelga ni crece sin cota. Sin sleeps: el tope esta en
    rondas, no en tiempo."""

    def test_doble_estancado_corta_con_error_y_acotado(self):
        import time
        buzon = [Msg("M-1")]
        entregados, registro = [], []
        t0 = time.monotonic()
        linea = nucleo.bucle_despertar(
            "/tmp", "PM-x",
            no_leidos=lambda: list(buzon),
            anunciados=lambda sid: set(),  # estancado: nunca avanza
            encontrar_sesion=lambda: "ses-1",
            ocupada=lambda sid: False,
            construir_aviso=lambda ids: f"aviso {','.join(ids)}",
            entregar=lambda sid, texto: entregados.append((sid, texto)) or True,
            registrar_decision=registro.append,
            mensaje_sin_sesion=lambda: "skipped",
            espera=0, intervalo=0, dormir=lambda s: None)
        dt = time.monotonic() - t0
        self.assertTrue(linea.startswith("error: tope de rondas"),
                        f"sin fallo explicito: {linea!r}")
        self.assertEqual(len(entregados), nucleo.TOPE_RONDAS)
        self.assertIn("error: tope de rondas", registro[-1])
        self.assertLess(dt, 5, f"tardo {dt:.1f}s: sin tope efectivo")


class ReintentoSiguientePasadaTest(unittest.TestCase):
    """Doble del barrido: dos pasadas de `despertar.despertar`, sin sleep."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.falso = Falso()
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {"PM-a": {"harness": "opencode", "id": "ses-1"}})
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")

    def crear(self, harness, root):
        return self.falso

    def log(self):
        try:
            with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def test_busy_termina_y_la_siguiente_pasada_despierta(self):
        import unittest.mock as mock
        with mock.patch("time.sleep",
                         side_effect=AssertionError("la pasada busy no debe dormir")):
            self.falso.ocupada = True
            rc, linea = despertar.despertar(self.root, "PM-a", crear=self.crear)
            self.assertEqual(rc, 0)
            self.assertEqual(linea, "busy: ses-1")
            self.assertEqual(self.falso.enviados, [])
            self.assertIn("busy: ses-1", self.log())
            # El correo sigue sin leer: el reintento lo encuentra.
            self.assertTrue(any(m.unread for m in inbox.messages(self.root, "PM-a")))
            # Segunda pasada del barrido, sesion ya libre: despierta.
            self.falso.ocupada = False
            rc, linea = despertar.despertar(self.root, "PM-a", crear=self.crear)
            self.assertEqual(rc, 0)
            self.assertEqual(linea, "nothing new unread")
            self.assertEqual([s for s, _ in self.falso.enviados], ["ses-1"])
            self.assertIn("woke ses-1", self.log())


if __name__ == "__main__":
    unittest.main()
