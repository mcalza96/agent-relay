#!/usr/bin/env python3
"""RELEVO-PR-SIN-DESCARTE: cerrar una PR no descarta si otra PR abierta comparte su head.

Candados (todos con dobles: ningún test lanza proceso ni consulta red):
1. PR A cerrada sin merge y PR B abierta con el mismo head → pedido sigue
   `delivered` con `pr=B`; `descartar` no se llama y no se retira worktree.
2. PR A cerrada sin relevo con su head → se sigue descartando, igual que hoy.
3. `registrar-pr` reemplaza la PR registrada por otra con el mismo head sin
   exigir cierre previo, y anota `pr_reemplazado` en el recibo.
"""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import worktree.pr_watch as pr_watch
from worktree import close as dw_cierre
from worktree import register as dw_registro
from worktree.transition import transicionar


HEAD = 'a' * 40


def _pull(number, sha, state='open'):
    """PR con el shape que valida `pr_watch._pulls`."""
    return {
        'number': number, 'state': state, 'draft': False, 'title': 'Cambio',
        'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
        'head': {'sha': sha, 'ref': f'dev/{number}'},
        'html_url': f'https://github.com/owner/app/pull/{number}',
    }


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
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
        self.cerrada = _pull(1, HEAD, state='closed')
        self.cerrada['merged_at'] = None

    def _gh_con_abiertas(self, abiertas):
        def gh(repo, *args):
            if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
                return 'owner/app\n'
            if args[:3] == ('api', '--paginate', '--slurp'):
                self.assertEqual(args[3],
                                 'repos/owner/app/pulls?state=open&base=main&per_page=100')
                return json.dumps([abiertas])
            raise AssertionError(f'gh inesperado: {args!r}')
        return mock.patch.object(pr_watch, '_gh', side_effect=gh)

    @staticmethod
    def _descartar_falso(root, request, motivo, database):
        transicionar(root, request, 'descartado', motivo=motivo)

    def test_pr_cerrada_con_relevo_sigue_delivered_con_pr_b(self):
        with self._gh_con_abiertas([_pull(2, HEAD)]), \
             mock.patch.object(dw_cierre, 'descartar',
                               side_effect=self._descartar_falso) as descartar:
            resultado = pr_watch._descartar_por_chokepoint(self.root, self.data, self.cerrada)
        descartar.assert_not_called()
        self.assertIn('relevo #2', resultado[1])
        actual = json.loads(self.recibo.read_text())
        self.assertEqual(actual['status'], 'delivered')
        self.assertEqual(actual['pr'], 2)
        self.assertEqual(actual['pr_reemplazado'], 1)

    def test_pr_cerrada_sin_relevo_se_descarta_igual_que_hoy(self):
        with self._gh_con_abiertas([_pull(2, 'b' * 40)]), \
             mock.patch.object(dw_cierre, 'descartar',
                               side_effect=self._descartar_falso) as descartar:
            resultado = pr_watch._descartar_por_chokepoint(self.root, self.data, self.cerrada)
        descartar.assert_called_once_with(str(self.root), 'R-1', 'PR #1 cerrada sin merge', '')
        actual = json.loads(self.recibo.read_text())
        self.assertEqual(actual['status'], 'descartado')
        self.assertEqual(actual['motivo'], 'PR #1 cerrada sin merge')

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
