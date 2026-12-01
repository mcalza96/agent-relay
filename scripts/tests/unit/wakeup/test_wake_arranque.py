"""WAKE-ARRANQUE: confirmación de arranque con harness ficticio.

Los tres candados de la técnica (decisiones/wake-agnostico-2026-11-21.md,
§«Confirmación de arranque»): arranca al primer intento (un envío), arranca
al segundo (dos envíos), no arranca nunca (`no-arranco`, dos envíos y aviso
al PO). El adapter solo implementa `estado()`: el núcleo confirma con esa
primitiva y reintenta `enviar` una sola vez. M-913: la decisión es por
capacidad (`estado()` callable), no por `isinstance` contra la clase del
puerto, para sobrevivir a un `importlib.reload(harness)` ajeno.

Unitario: todo corre en memoria contra `adapters/ficticio/harness.py`, sin
procesos ni base real (protocolo M-49). El reloj y el sueño se controlan
poniendo a 0 los umbrales en `umbrales.py`, no con literales en el núcleo.
"""
import importlib
import importlib.util
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


def _cargar_ficticio():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_wake_arranque", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


FICTICIO = _cargar_ficticio()


class ArranqueFicticio(FICTICIO.Falso):
    """Harness ficticio con arranque controlado.

    `arranca_en=None` nunca arranca. Solo cambia el momento en que el turno
    pasa a `ocupada`; `estado()` sigue siendo la única primitiva que el
    núcleo consulta para confirmar.
    """

    def __init__(self, root, arranca_en=1, capacidades=None):
        super().__init__(root, capacidades)
        self.arranca_en = arranca_en
        self.enviados = 0

    def enviar(self, sid, texto):
        puerto.exigir(self._capacidades, puerto.BASICA, "enviar")
        ses = self._viva(sid)
        self.enviados += 1
        if self.arranca_en is not None and self.enviados >= self.arranca_en:
            ses["ocupada"] = True
            ses["cambio"] = FICTICIO._ahora_iso()
        return True


class ArranqueTest(unittest.TestCase):
    def preparar(self, arranca_en):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        for buzon in ("PO", "PM-arranque"):
            with open(os.path.join(self.root, buzon + ".md"), "w", encoding="utf-8") as f:
                f.write("# " + buzon + "\n")
        self.h = ArranqueFicticio(self.root, arranca_en)
        self.sid = self.h.lanzar({
            "buzon": "PM-arranque", "rol": "pm", "ticket": "WAKE-ARRANQUE",
            "directorio": self.tmp.name, "prompt": "x"})
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records["PM-arranque"] = {"harness": "ficticio", "id": self.sid}
            pm_sessions.save(self.root, records)
        inbox.send(self.root, "PM-arranque", "PO", "[encargo] M-1 prueba arranque")
        # Sin espera real: el test unitario no duerme 60 s.
        for nombre, valor in (("arranque_espera_s", 0), ("arranque_poll_s", 0)):
            parche = mock.patch.object(umbrales, nombre, valor)
            parche.start()
            self.addCleanup(parche.stop)

    def crear(self, harness, root):
        self.assertEqual(harness, "ficticio")
        return self.h

    def despierta(self):
        return despertar.despertar(self.root, "PM-arranque", crear=self.crear)

    def log(self):
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            return f.read()

    def test_arranca_al_primer_intento(self):
        self.preparar(1)
        rc, _ = self.despierta()
        self.assertEqual(rc, 0)
        self.assertEqual(self.h.enviados, 1)
        self.assertIn(f"woke {self.sid}", self.log())
        self.assertNotIn("no-arranco", self.log())

    def test_arranca_al_segundo_intento(self):
        self.preparar(2)
        rc, _ = self.despierta()
        self.assertEqual(rc, 0)
        self.assertEqual(self.h.enviados, 2)
        self.assertIn(f"woke {self.sid}", self.log())
        self.assertNotIn("no-arranco", self.log())

    def test_no_arranca_nunca(self):
        self.preparar(None)
        with mock.patch.object(wake_nucleo, "_notify_po_bloqueo") as avisar:
            rc, _ = self.despierta()
        self.assertEqual(rc, 0)
        self.assertEqual(self.h.enviados, 2)
        self.assertIn(f"no-arranco {self.sid}", self.log())
        self.assertNotIn(f"woke {self.sid}", self.log())
        avisar.assert_called_once()
        self.assertEqual(avisar.call_args.args[1], "PM-arranque")
        self.assertIn("no-arranco", avisar.call_args.args[3])

    def test_la_espera_sale_de_umbrales(self):
        self.preparar(None)
        reloj = iter([0.0, 5.0, 10.0])
        with mock.patch.object(umbrales, "arranque_espera_s", 7):
            arranco = despertar.esperar_arranque(
                self.h, self.sid, dormir=lambda _: None, ahora=lambda: next(reloj))
        self.assertFalse(arranco)
        with self.assertRaises(StopIteration):
            next(reloj)  # consulto hasta pasar el limite de 7 s del umbral

    def test_los_topes_viven_en_el_archivo_de_umbrales(self):
        self.assertEqual(umbrales.arranque_espera_s, 60)
        self.assertEqual(umbrales.arranque_poll_s, 2)

    def test_doble_minimo_sigue_con_el_recibo(self):
        """Sin capacidad BASICA declarada no se confirma: el recibo basta.

        Candado del chokepoint: si la decision se ensancha a
        `callable(h.estado)`, los dobles minimos de otros modulos esperarian
        un arranque que no pueden observar.
        """
        self.preparar(None)

        class Minimo:
            def __init__(self, sid):
                self.sid = sid
                self.enviados = 0

            def encontrar(self, root, buzon):
                return self.sid

            def estado(self, sid):
                return {"estado": "inactiva", "desde": ""}

            def enviar(self, sid, texto):
                self.enviados += 1
                return True

        minimo = Minimo(self.sid)
        rc, _ = despertar.despertar(self.root, "PM-arranque",
                                    crear=lambda h, r: minimo)
        self.assertEqual(rc, 0)
        self.assertEqual(minimo.enviados, 1)
        self.assertIn(f"woke {self.sid}", self.log())
        self.assertNotIn("no-arranco", self.log())

    def test_confirma_tras_recargar_el_puerto(self):
        """M-913: `test_merge_auto_robusto` recarga `harness` en el mismo proceso.

        Ese reload reemplaza `puerto.Harness` por una clase nueva; el doble
        sigue siendo subclase de la vieja. Con `isinstance` la confirmación
        daba False y los 2 candados fallaban (1 != 2 envíos) solo al correr
        ambos módulos juntos. La decisión por capacidad sobrevive al reload.
        Se reproduce el ESTADO posterior al reload con un doble de la clase,
        sin depender del orden de discovery ni dejar el puerto modificado.
        """
        self.preparar(2)

        class HarnessRecargado:
            """Clase nueva, como la que deja `importlib.reload(harness)`."""

        with mock.patch.object(puerto, "Harness", HarnessRecargado):
            self.assertFalse(isinstance(self.h, puerto.Harness))
            self.assertTrue(callable(getattr(self.h, "estado", None)))
            self.assertIn(puerto.BASICA, self.h.capacidades)
            rc, _ = self.despierta()
        self.assertEqual(rc, 0)
        self.assertEqual(self.h.enviados, 2)
        self.assertIn(f"woke {self.sid}", self.log())
        self.assertNotIn("no-arranco", self.log())


if __name__ == "__main__":
    unittest.main()
