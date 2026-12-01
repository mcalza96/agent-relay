"""LANZAR-SIN-TURNO-PM: el barrido lanza sin turno del PM.

Con `motivo` None y cupo se encola siempre por `inbox.lanzar` (única vía): con
el `## Prompt dev` del ticket cuando trae su `TO:`, y si no lo trae con el
prompt propio de `prompts/` o el canónico de hoy. En ambos casos el PM recibe
solo `[aviso] lanzado solo: <pedido>` (informativo, no despierta). Doble
barrido = un solo pedido.
"""
import os
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree.state import lanzar_modulo  # noqa: E402

lanzar = lanzar_modulo()

TICKET = "QQ-SOLO"
PM = "PM-a"
PROMPT = ("TO: dev-QQ-SOLO\n\nLee QQ-SOLO.md, corre los tests y escribe "
          "epic-Q/reports/QQ-SOLO.md con el SHA (D-26b).\n")


class LanzarSinTurnoPMTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.gestion)
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.motivo = None
        self.encolados = []       # (pm, ticket, texto del prompt)
        self.avisos = []          # (clase, buzón, texto)
        parches = (
            mock.patch.object(lanzables, "lanzables",
                              side_effect=lambda *a, **k: self._filas()),
            mock.patch.object(inbox, "_gestion_de", return_value=self.gestion),
            mock.patch.object(wake_nucleo, "vivos_en", return_value=(0, "")),
            mock.patch.object(lanzar, "auto_apagado", return_value=None),
            mock.patch.object(inbox, "lanzar", side_effect=self._lanzar),
            mock.patch.object(ruteo, "enviar", side_effect=self._avisar),
        )
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def _filas(self):
        return [{"ticket": TICKET, "pm": PM, "files": ["scripts/a.py"],
                 "motivo": self.motivo}]

    def _lanzar(self, root, pm, ticket, prompt, **kw):
        """Doble de la única vía: rechaza el ticket ya pedido, como `inbox.lanzar`."""
        if any(t == ticket for _, t, _ in self.encolados):
            raise ValueError(f"en cola, no reintentes: {ticket}")
        with open(prompt, encoding="utf-8") as f:
            texto = f.read()
        self.encolados.append((pm, ticket, texto))
        return f"pedido-{len(self.encolados)}"

    def _avisar(self, root, clase, remitente, texto, **kw):
        self.avisos.append((clase, kw.get("pm"), texto))
        return "M-1"

    def _ticket(self, prompt=True, con_to=True):
        cuerpo = f"# {TICKET}\n\n## Files\n\n- `scripts/a.py`\n"
        if prompt:
            cuerpo += "\n## Prompt dev\n\n" + (PROMPT if con_to else PROMPT[4:])
        ruta = os.path.join(self.gestion, "epic-Q", "tickets", TICKET + ".md")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(cuerpo)
        return ruta

    def _barrer(self):
        return lanzar.lanzar_auto(self.root, project="/no/repo/real")

    def test_con_las_tres_condiciones_lanza_por_la_via_comun_y_solo_aviso_informativo(self):
        self._ticket()
        self.assertEqual(self._barrer(), ["pedido-1"])
        self.assertEqual(len(self.encolados), 1)
        self.assertEqual(self.encolados[0][:2], (PM, TICKET))
        # El dev recibe el prompt del TICKET, no el canónico generado por el lanzador.
        self.assertEqual(self.encolados[0][2], PROMPT)
        self.assertEqual([a[2] for a in self.avisos], ["[aviso] lanzado solo: pedido-1"])
        self.assertEqual([(a[0], a[1]) for a in self.avisos], [("resultado", PM)])

    def test_sin_prompt_dev_lanza_con_el_canonico_y_solo_aviso_informativo(self):
        self._ticket(prompt=False)
        self.assertEqual(self._barrer(), ["pedido-1"])
        self.assertEqual(len(self.encolados), 1)
        self.assertEqual(self.encolados[0][:2], (PM, TICKET))
        texto = self.encolados[0][2]
        self.assertIn(f"TO: dev-{TICKET}", texto.splitlines()[0])
        self.assertIn(f"{TICKET}.md", texto)
        self.assertIn("D-26b", texto)
        self.assertEqual([a[1] for a in self.avisos], [PM])  # el aviso sigue al PM
        self.assertEqual([a[2] for a in self.avisos], ["[aviso] lanzado solo: pedido-1"])
        self.assertEqual([(a[0], a[1]) for a in self.avisos], [("resultado", PM)])

    def test_sin_prompt_dev_el_propio_de_prompts_gana_al_canonico(self):
        self._ticket(prompt=False)
        propio = os.path.join(self.gestion, "epic-Q", "prompts", TICKET + "-dev.md")
        os.makedirs(os.path.dirname(propio), exist_ok=True)
        with open(propio, "w", encoding="utf-8") as f:
            f.write(f"TO: dev-{TICKET}\nprompt propio del PM\n")
        self.assertEqual(self._barrer(), ["pedido-1"])
        self.assertEqual(self.encolados[0][2], f"TO: dev-{TICKET}\nprompt propio del PM\n")
        self.assertEqual([a[2] for a in self.avisos], ["[aviso] lanzado solo: pedido-1"])

    def test_prompt_dev_sin_to_no_cuenta_y_lanza_con_el_canonico(self):
        self._ticket(prompt=True, con_to=False)
        self.assertEqual(self._barrer(), ["pedido-1"])
        self.assertEqual(len(self.encolados), 1)
        self.assertNotEqual(self.encolados[0][2], PROMPT)  # el que no trae TO: no se usa
        self.assertIn("D-26b", self.encolados[0][2])        # canónico, como hoy
        self.assertEqual([a[2] for a in self.avisos], ["[aviso] lanzado solo: pedido-1"])

    def test_con_motivo_o_sin_cupo_no_lanza(self):
        self._ticket()
        self.motivo = "sin cupo"
        self.assertEqual(self._barrer(), [])
        self.assertEqual(self.encolados, [])
        self.motivo = None
        with mock.patch.object(wake_nucleo, "vivos_en",
                               return_value=(wake_nucleo.MAX_GLOBAL, "")):
            self.assertEqual(self._barrer(), [])
        self.assertEqual(self.encolados, [])

    def test_dos_barridos_no_lanzan_dos_veces_el_mismo_ticket(self):
        self._ticket()
        self.assertEqual(self._barrer(), ["pedido-1"])
        self.assertEqual(self._barrer(), [])  # la vía común rechaza el pedido abierto
        self.assertEqual(len(self.encolados), 1)
        self.assertEqual([a[2] for a in self.avisos], ["[aviso] lanzado solo: pedido-1"])


if __name__ == "__main__":
    unittest.main()
