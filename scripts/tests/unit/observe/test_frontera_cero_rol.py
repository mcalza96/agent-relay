"""FRONTERA-CERO-ROL: el núcleo no nombra el buzón del rol técnico (R2 a cero).

Candados (rojo sin el fix):
1. Con `[roles.tecnica].buzon = "TECNICO"`, al_dueno, dream, focus, inbox y
   dw/pr_mergeada usan TECNICO y nunca el nombre del harness. El asistente se
   fija explícitamente (candado 2 de TECNICA-BUZON-PROPIO); sin esa clave
   seguiría al PO declarado, no al técnico.
2. El contador de vistos escrito con la clave histórica se lee una vez y el
   archivo de datos no se reescribe.
3. No queda entrada R2 `:claude` bajo `scripts/` ni mención nueva en el árbol.
"""

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

import datetime
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parents[2]
RAIZ = HERE.parent.parent

import tests  # noqa: E402,F401 — aísla el candado global y el turno de suite
import messaging.to_owner as al_dueno  # noqa: E402
import observe.dream as dream  # noqa: E402
import board.focus as focus  # noqa: E402
import arbol_real  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.roles as roles  # noqa: E402
from worktree import merged_pr as pr_mergeada  # noqa: E402

CANDADO_GLOBAL = True
HOY = datetime.datetime(2026, 11, 27, 12, 0, tzinfo=datetime.timezone.utc)
TECNICO = "TECNICO"


class Mensaje:
    def __init__(self, mid, sender, text):
        self.id, self.sender, self.text = mid, sender, text


class FronteraCeroRolTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".agent-relay").mkdir(parents=True)
        (self.root / ".agent-relay" / "proyecto.toml").write_text(
            f'asistente_dueno = "{TECNICO}"\n'
            f'[roles.po]\nbuzon = "PO-A"\n[roles.tecnica]\nbuzon = "{TECNICO}"\n',
            encoding="utf-8")
        ticket = self.gestion / "epic-A" / "tickets" / "X-1.md"
        ticket.parent.mkdir(parents=True)
        ticket.write_text(f"# X-1\n\n**clase:** bug\n**clase-validada:** {TECNICO}\n",
                          encoding="utf-8")
        self.ticket = ticket

    def test_buzon_declarado_lo_usan_los_cinco_lectores(self):
        with patch.object(roles, "_raiz_por_defecto", return_value=str(self.root)):
            # al_dueno: el destino y la marca del resumen siguen al rol técnico.
            self.assertEqual(al_dueno.asistente(str(self.root)), TECNICO)
            with patch.object(al_dueno, "_ya_enviado", return_value=False) as ya:
                al_dueno.ya_escalado(str(self.root), TECNICO, "PM-a", Mensaje("M-1", "PM-a", "x"))
            self.assertEqual(ya.call_args.args[4], f"escalar a {TECNICO}")

            # dream: solo cuenta como devolución el remitente del rol técnico.
            grupos = {"PM-a": [Mensaje("M-1", TECNICO, "[bloqueo] X-1 devuelto"),
                               Mensaje("M-2", "claude", "[bloqueo] X-1 devuelto")]}
            filas = dream.rework_pmpo(grupos, [], {"X-1"}, base=str(self.root))
            self.assertEqual(filas[0]["devoluciones"], 1)

            # focus: valida la clase con cualquiera de los buzones del rol.
            self.assertEqual(focus.clase_ticket(self.ticket), "bug")

            # inbox: el aviso de vigilancia va al técnico declarado.
            celdas = ["", "", "—", "STOP: viejo", "", "", ""]
            estado = {"vigilancia": {"X-1": {"hash": "|".join(celdas),
                                             "visto": HOY.timestamp() - 70 * 60,
                                             "po": False, "tecnica": False}},
                      "avisados": {}}
            enviados = []
            with patch.object(inbox, "send",
                              side_effect=lambda r, to, s, x: enviados.append((to, x))), \
                    patch.object(inbox, "quieto_en_linea", return_value=""), \
                    patch.object(inbox.umbrales, "leer",
                                 return_value={"dp_stop_min": 30, "dp_po_tecnica_min": 60}):
                inbox._vigilancia(str(self.root), str(self.gestion), HOY, estado,
                                  [("epic-A", "X-1", celdas)])
            self.assertIn(TECNICO, [to for to, _ in enviados])
            self.assertNotIn("claude", [to for to, _ in enviados])

            # dw/pr_mergeada: el texto del aviso nombra al técnico declarado.
            with patch.object(pr_mergeada, "_propuesta_mergeada", return_value=None):
                texto, _ = pr_mergeada._aviso_pr(str(self.root), "pid", {"pr": 7},
                                                 "X-1", 70, {})
            self.assertIn(TECNICO, texto)
            self.assertNotIn("claude", texto)

    def test_contador_vistos_clave_historica_se_lee_una_vez(self):
        registro = {"hash": "h", "po": False, "claude": True}
        estado = {"vigilancia": {"X-1": registro}}
        self.assertEqual(inbox._previo_vigilancia(estado), {"X-1": (False, True)})
        registro["tecnica"] = False  # la clave nueva gana sin reescribir el dato
        self.assertEqual(inbox._previo_vigilancia(estado), {"X-1": (False, False)})
        self.assertTrue(registro["claude"])

    def test_frontera_sin_deuda_r2_claude_en_scripts(self):
        deuda = frontera.parse_deuda((RAIZ / "scripts" / "frontera.txt").read_text(encoding="utf-8"))
        entradas = [clave for clave in deuda
                    if clave[0] == "R2" and clave[1].startswith("scripts/")
                    and clave[2] == "claude"]
        self.assertEqual(entradas, [])
        halladas = sorted(v for v in arbol_real.violaciones_reales()
                          if v[0] == "R2" and v[1].startswith("scripts/")
                          and v[2] == "claude")
        self.assertEqual(halladas, [])


if __name__ == "__main__":
    unittest.main()
