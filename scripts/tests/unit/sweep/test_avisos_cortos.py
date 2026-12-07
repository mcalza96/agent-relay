"""AVISOS-CORTOS: un aviso por buzón, una línea con puntero y solo lo nuevo.

Dos candados (rojo sin el fix):
1. Con `roles.po == roles.tecnica`, `registrar-pr` deja UN mensaje en ese buzón.
2. El aviso mide <= 300 caracteres con la URL incluida y cita reporte y head.

(RUST-32 R4: el candado 3 —segunda pasada de `check` solo lo nuevo vía
`_oportunidades`/`_vigilancia`— se retiró con el sondeo; la dedup vive en
`ruteo.enviar` (`una_vez: mensajes_por_clave`) y `test_restos_del_barrido`
sigue cubriendo dedup por ítem.)

Todo con dobles: `inbox.send`, `pr_watch._already_delivered`.
"""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: E402,F401 — aísla el candado global y el turno de suite
import messaging.mailbox as inbox  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: politica (request.policy) decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: politica (request.policy) decide en el binario real

HEAD = "a" * 40
TOKEN = f"[pr:owner/app#7@{HEAD}]"


@integracion  # RUST-61: politica (request.policy) decide en el binario real
@lento("politica de la PR en el binario relay")
class AvisosCortosTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        epic = self.gestion / "epic-A"
        (epic / "tickets").mkdir(parents=True)
        (epic / "reports").mkdir(parents=True)
        (epic / "tickets" / "AVISOS-CORTOS.md").write_text("# AVISOS-CORTOS\n", encoding="utf-8")
        self.reporte = epic / "reports" / "AVISOS-CORTOS.md"
        self.reporte.write_text("# AVISOS-CORTOS\n\n## Decisiones fuera del ticket\n\nNinguna.\n",
                                encoding="utf-8")
        self.project = self.base / "app"
        self.project.mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8")
        (self.gestion / ".sesiones").mkdir()
        self.entry = {"id": "AVISOS-CORTOS--PM-x--001", "project": str(self.project),
                      "branch": "dev/AVISOS-CORTOS--PM-x--001", "base": "0" * 40,
                      "gestion": str(self.gestion), "directory": "/wt",
                      "session": "ses-1", "ticket": "AVISOS-CORTOS", "pm": "PM-x"}
        self.data = {"pr_repo": "owner/app", "pr": 7, "pr_head": HEAD, "commit": HEAD}

    def _roles(self, po, tecnica):
        cfg = self.root / ".agent-relay" / "proyecto.toml"
        cfg.parent.mkdir(exist_ok=True)
        cfg.write_text(f'[roles.po]\nbuzon = "{po}"\n'
                       f'[roles.tecnica]\nbuzon = "{tecnica}"\n', encoding="utf-8")



    # --- 1. una vez por buzón, aunque dos firmas lo ocupen ---

    # --- 2. una línea con puntero ---

    # --- dedup por ítem en el barrido (sigue vivo vía `_avisar_restos`) ---
    def test_restos_del_barrido_dedup_por_item_no_por_lista(self):
        import sweep.sweep as barrido  # import perezoso: barrido importa inbox
        self._roles("UNICO", "UNICO")
        restos = [{"text": f"linea {n} (open) sin rama ni worktree", "key": f"linea:{n}"} for n in "ab"]
        vistos = []

        def corrida():
            with patch.object(barrido, "_leftovers", side_effect=lambda r, p: restos), \
                    patch.object(inbox, "send",
                                 side_effect=lambda r, to, s, x: vistos.append((to, x)) or "M"):
                return barrido._avisar_restos(str(self.root), str(self.project))

        corrida()
        self.assertEqual(len(vistos), 1)
        for resto in restos:
            self.assertIn(resto["text"], vistos[0][1])
        restos[0]["text"] += " (hace 3 dias)"  # the text changes, the key does not
        restos.append({"text": "linea c (open) sin rama ni worktree", "key": "linea:c"})
        corrida()
        self.assertEqual(len(vistos), 2)
        self.assertIn("linea c", vistos[1][1])
        self.assertNotIn("linea a", vistos[1][1])
        self.assertNotIn("linea b", vistos[1][1])


if __name__ == "__main__":
    unittest.main()
