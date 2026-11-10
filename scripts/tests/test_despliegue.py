"""Despliegue alojado: integrado sin desplegar y cupo diario (incidente 2026-11-10)."""
from datetime import datetime, timezone
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import despliegue as d


class ClasificarTest(unittest.TestCase):
    def test_rate_limited_es_bloqueo_de_cupo(self):
        r = d.clasificar([{'context': 'Vercel', 'state': 'failure',
                           'description': 'Deployment rate limited — retry in 24 hours.'}])
        self.assertEqual(r['estado'], 'bloqueado_cupo')
        self.assertIn('rate limited', r['detalle'])

    def test_manda_el_ultimo_status_de_cada_contexto(self):
        # GitHub los entrega del más nuevo al más viejo.
        r = d.clasificar([{'context': 'Vercel', 'state': 'success'},
                          {'context': 'Vercel', 'state': 'failure', 'description': 'rate limited'}])
        self.assertEqual(r['estado'], 'desplegado')

    def test_fallo_de_build_no_es_cupo(self):
        r = d.clasificar([{'context': 'Vercel', 'state': 'failure', 'description': 'Build failed'}])
        self.assertEqual(r['estado'], 'fallido')

    def test_pendiente_y_sin_estado(self):
        self.assertEqual(d.clasificar([{'context': 'Vercel', 'state': 'pending'}])['estado'], 'pendiente')
        self.assertEqual(d.clasificar([])['estado'], 'sin_estado')


class CupoTest(unittest.TestCase):
    ahora = datetime(2026, 11, 10, 19, 0, tzinfo=timezone.utc)

    def test_cuenta_solo_las_ultimas_24h(self):
        deps = [{'created_at': '2026-11-10T18:34:37Z'}, {'created_at': '2026-11-09T19:00:01Z'},
                {'created_at': '2026-11-09T18:59:59Z'}, {'sin_fecha': 1}]
        self.assertEqual(d.contar(deps, self.ahora), 2)

    def test_cerca_desde_el_80_por_ciento(self):
        self.assertFalse(d.evaluar_cupo(79, 100)['cerca'])
        self.assertTrue(d.evaluar_cupo(80, 100)['cerca'])
        self.assertFalse(d.evaluar_cupo(500, None)['cerca'])

    def test_tope_por_entorno(self):
        with patch.dict(os.environ, {'AGENT_RELAY_TOPE_DESPLIEGUES': '100'}):
            self.assertEqual(d._tope(), 100)
        with patch.dict(os.environ, {'AGENT_RELAY_TOPE_DESPLIEGUES': 'x'}):
            self.assertIsNone(d._tope())

    def test_aviso_nombra_el_bloqueo(self):
        texto = d.aviso({'estado': 'bloqueado_cupo', 'contexto': 'Vercel', 'detalle': 'rate limited'})
        self.assertIn('integrado sin desplegar', texto)
        self.assertIsNone(d.aviso({'estado': 'desplegado'}))
        self.assertIn('Junta entregas', d.aviso({'ultimas_24h': 90, 'tope': 100, 'cerca': True}))

    def test_gh_caido_no_tumba_el_flujo(self):
        with patch.object(d.pr_watch, '_gh', side_effect=ValueError('gh: sin red')):
            self.assertEqual(d.estado('/repo', 'a' * 40)['estado'], 'desconocido')
            self.assertIsNone(d.cupo('/repo')['ultimas_24h'])


if __name__ == '__main__':
    unittest.main()
