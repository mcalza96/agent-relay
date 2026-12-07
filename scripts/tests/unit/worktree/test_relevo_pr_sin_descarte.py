#!/usr/bin/env python3
"""RELEVO-PR-SIN-DESCARTE: cerrar una PR no descarta si otra PR abierta comparte su head.

Candado (con dobles: ningún test lanza proceso ni consulta red); el descarte
o relevo de una PR cerrada lo decide el motor (crates/relay-engine/tests/reconciliar.rs):
`registrar-pr` reemplaza la PR registrada por otra con el mismo head sin
   exigir cierre previo, y anota `pr_reemplazado` en el recibo.
"""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import worktree.pr_watch as pr_watch
from worktree import register as dw_registro


HEAD = 'a' * 40


class RelevoPrSinDescarteTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = base / 'inbox'
        (self.root / '.lanzar').mkdir(parents=True)
        self.proyecto = str(base / 'proj')
        os.makedirs(self.proyecto)
        self.recibo = self.root / '.lanzar' / 'R-1.delivery'
        self.recibo.write_text(json.dumps({
            'id': 'R-1', 'status': 'delivered', 'pr': 1,
            'pr_repo': 'owner/app', 'project': self.proyecto,
        }))
        self.data = json.loads(self.recibo.read_text())

    def test_registrar_pr_reemplaza_por_mismo_head_sin_cerrar_anterior(self):
        comun = dict(self.data, branch='dev/R-1', base='d' * 40,
                     gestion=str(self.root.parent),
                     directory=str(self.root.parent / 'wt'), session='ses-R-1',
                     commit=HEAD)
        entrada, datos = dict(comun), dict(comun)
        nueva = {'pr': 2, 'pr_repo': 'owner/app', 'pr_branch': 'dev/R-1', 'pr_head': HEAD}
        antigua = {'pr': 1, 'pr_repo': 'owner/app', 'pr_branch': 'dev/R-1', 'pr_head': HEAD}

        def identidad(repo, number, require_open=False):
            return dict(nueva if number == 2 else antigua, pr=number)

        with mock.patch.object(pr_watch, 'pull_identity', side_effect=identidad), \
             mock.patch.object(dw_registro, '_pr_viejo_cerrado_sin_mergear', return_value=False), \
             mock.patch.object(dw_registro, 'git', return_value=''), \
             mock.patch.object(dw_registro, '_commit', return_value=HEAD), \
             mock.patch.object(dw_registro, '_integrated', return_value=None):
            try:
                observado = dw_registro._pr_registration(entrada, datos, 2)
            except ValueError as exc:
                # Sobre la base sin el fix, la guarda vieja rechaza el relevo #2
                # con ValueError fuera de una aserción (ERROR de carga). Aquí se
                # convierte en FAIL por aserción: el gate solo acepta rojo legítimo
                # si el test falla por aserción, no si revienta.
                self.fail(f"sin el relevo #2 con el mismo head, _pr_registration rechazó: {exc}")

        self.assertEqual(observado['pr_head'], HEAD)
        self.assertEqual(observado['pr_reemplazado'], 1)


if __name__ == '__main__':
    unittest.main()
