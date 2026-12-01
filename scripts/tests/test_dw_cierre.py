"""Split del fixture de dev_worktree: módulo cierre. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_preview, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from worktree import close as dw_cierre  # noqa: F401 -- ancla de la selección incremental

@salta_en_rapido
class DevWorktreeCierreTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def test_sesion_activa_y_worktree_sucio_preservan_entrega(self):
        # M-154: cerrar ya no corre el gate (sin suites aunque la marca roja
        # exista); la sesión no observada como idle y el worktree sucio siguen
        # bloqueando el retiro.
        e, sha=self.prefijo_registrado();self.integrate(e)
        (self.base/'gate-red').touch()  # marca roja: el cierre ya no la mira
        # R4 (M-1043): el bloqueo por sesión ocupada se prueba con el HEAD del
        # worktree movido del commit entregado, donde la regla global no aplica.
        self.avanzar_worktree(e)
        self.harness_estado.estados[e['session']] = 'ocupada'
        with self.assertRaisesRegex(ValueError,'idle'):self.close(e)
        self.git('reset','--hard',sha,repo=e['directory'])  # vuelve al commit entregado
        self.harness_estado.estados[e['session']] = 'inactiva'
        (Path(e['directory'])/'resultado.txt').write_text('edición posterior')
        with self.assertRaisesRegex(ValueError,'sin commit'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        (Path(e['directory'])/'resultado.txt').write_text('entrega\n')
        with patch.object(dw_cierre, 'gate', side_effect=AssertionError('cerrar no corre el gate')) as gate:
            result=self.close(e)
        gate.assert_not_called()
        self.assertEqual(result['status'],'closed')
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'],self.git('branch','--list'))
        self.assertFalse((self.base/'gate.log').exists())  # ni registrar-pr ni cerrar corren suite

    def test_cerrar_acepta_sha_ancestro_que_contiene_el_merge(self):
        # M-154 (caso dream-f8): main avanzó tras el merge; cerrar con el SHA
        # integrado (ancestro de main que contiene el merge, no el tip exacto)
        # cierra sin correr suites y sin rechazar.
        e, sha=self.prefijo_registrado();self.integrate(e)
        viejo=worktree_fixture.main_remoto(self.project)
        (self.project/'ajeno.txt').write_text('avance posterior\n')
        self.git('add','ajeno.txt');self.git('commit','-qm','Avance posterior en main')
        self.assertNotEqual(self.git('rev-parse','main'),viejo)
        with patch.object(dw_cierre, 'gate',
                          side_effect=AssertionError('cerrar no corre el gate')) as gate:
            result=dw_cierre.close(str(self.root),e['id'],viejo,str(self.database))
        gate.assert_not_called()
        self.assertEqual((result['status'],result['verified']),('closed',viejo))
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'],self.git('branch','--list'))
        self.assertFalse((self.base/'gate.log').exists())  # ni registrar-pr ni cerrar corren suite

    def test_cerrar_rechaza_sha_que_no_contiene_la_entrega(self):
        # M-154: un SHA de main anterior al merge no contiene la entrega y se
        # rechaza con validación barata, antes de tocar nada.
        # M-154: un SHA de main anterior al merge no contiene la entrega y se
        # rechaza con validación barata, antes de tocar nada.
        previo = self.git('rev-parse', 'main')
        e, sha = self.prefijo_registrado()
        self.integrate(e)
        with patch.object(dw_cierre, 'gate',
                          side_effect=AssertionError('cerrar no corre el gate')) as gate:
            with self.assertRaisesRegex(ValueError,'no está integrado'):
                dw_cierre.close(str(self.root),e['id'],previo,str(self.database))
        gate.assert_not_called()
        self.assertTrue(Path(e['directory']).exists())
        self.assertIn(e['branch'],self.git('branch','--list'))

    def test_mergear_mergea_el_head_revisado_cierra_y_avisa_al_pm_una_vez(self):
        e, sha = self.prefijo_entregado()
        worktree_fixture.revisar_ok(str(self.root), e['id'], sha)
        self.register_pr(e, sha)
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        with self.assertRaisesRegex(ValueError, 'registra el preview'):
            dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        self.pr_sha = 'b' * 40  # alguien empujó otro head después de la revisión del PM
        with self.assertRaisesRegex(ValueError, 'head del PR cambió'):
            dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(self.main_remoto(), antes)  # head cambiado: nada entró a main
        self.pr_sha = sha
        result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertTrue(self.en_main_remoto(sha))  # el head revisado entró con la fila
        avisos = inbox.messages(str(self.root), 'PM-test')
        # GATE-COLA: el worker avisa su gate ok y el merge avisa el integrado.
        self.assertEqual(sum('T-1 integrado: PR #1 mergeado' in a.text for a in avisos), 1)
        self.skill.assert_called_once()  # el merge trae la skill instalada al día
        self.skill.reset_mock()
        integrada = self.main_remoto()
        dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))  # reintento idempotente
        self.assertEqual(self.main_remoto(), integrada)  # sin segundo merge
        self.assertEqual(sum('T-1 integrado' in a.text for a in inbox.messages(str(self.root), 'PM-test')), 1)
        self.skill.assert_called_once()  # punto 6: ya_mergeada también instala la skill
        self.assertFalse(Path(e['directory']).exists())

    def test_mergear_trae_el_merge_commit_remoto_antes_de_cerrar(self):
        # 2026-11-18: el merge de los PR 70 y 73 quedó hecho en GitHub, pero el cierre falló con
        # «unknown revision»: el merge commit nace en el remoto y mergear lo buscaba sin traerlo.
        e, sha = self.prefijo_registrado()
        self.git('push', '-q', 'origin', e['branch'])
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila  # el commit de merge nace en el remoto (push de F), no en el checkout
        self.assertEqual(dw_cierre.mergear(str(self.root), None, 1, str(self.database))['status'], 'closed')
        self.assertNotEqual(self.main_remoto(), antes)
        self.skill.assert_called_once()

    def test_merge_pr_no_llama_a_gate_ni_rojo(self):
        # SUITE-AL-MERGEAR + FILA-MERGE-ARBOL-EXACTO: la fase de merge corre la completa una vez
        # sobre la fusión F (no el head) y empuja ese mismo F; sin rojo.
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha)
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        with patch.object(dw_cierre, 'gate', side_effect=lambda proyecto, commit, **k: commit) as gate:
            fusionado = dw_cierre._merge_pr(str(self.project), 1, lambda: sha, ticket='T-1')
        self.assertNotEqual(self.main_remoto(), antes)
        self.assertEqual(self.main_remoto(), fusionado)  # R1: lo que entró es F
        gate.assert_called_once()
        self.assertEqual((gate.call_args[0][1], gate.call_args[1]['etapa']), (fusionado, 'mergear'))  # R2: se probó ese F
        self.assertNotEqual(fusionado, sha)
        self.skill.assert_not_called()  # sin post_merge no hay post: ni skill

    def test_mergear_atrasado_sin_fila_de_gate_rechaza_sin_suites(self):
        # MERGE-FUSION: sin G registrado (filas viejas sin sha/gate_base) ya no
        # rebota al PM: la completa corre sobre la fusión limpia y mergea.
        # El nombre histórico se conserva: es la clave de la deuda T1/T3 de
        # `scripts/frontera.txt` (renombrarlo dejaría entradas muertas).
        e, sha = self.prefijo_registrado()
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        viejas = []
        for linea in sesiones.read_text().splitlines():
            fila = json.loads(linea)
            fila.pop('sha', None)
            fila.pop('gate_base', None)
            viejas.append(json.dumps(fila, ensure_ascii=False))
        sesiones.write_text('\n'.join(viejas) + '\n')
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        with patch.object(dw_cierre, 'gate', side_effect=lambda proyecto, commit, **k: commit) as gate:
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertTrue(self.en_main_remoto(sha))
        gate.assert_called_once()
        self.assertEqual(gate.call_args[1]['etapa'], 'mergear')
        self.assertNotEqual(gate.call_args.args[1], sha)  # gateó la fusión, no el head
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo']), ('ok', 'arbol-exacto'))
        self.skill.assert_called_once()

    def test_mergear_atrasado_con_conflicto_pide_reubicar_sin_suites(self):
        # Punto 4 + rescate M-152 (_previa_fusion): si el PR atrasado además
        # trae conflictos de texto, mergear lo dice (reubicar/sincronizar) en
        # segundos, sin suites y sin tocar main ni la rama.
        e, sha = self.prefijo_registrado()
        (self.project / 'resultado.txt').write_text('main\n')
        self.git('add', 'resultado.txt')
        self.git('commit', '-qm', 'main toca lo mismo')
        self.git('push', '-q', 'origin', 'main')
        main_antes = self.git('rev-parse', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        with patch.object(dw_cierre, 'gate', side_effect=AssertionError('conflicto: sin gate')) as gate:
            with self.assertRaisesRegex(ValueError, 'conflictos de texto') as ctx:
                dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertIn('reubicar', str(ctx.exception))
        self.assertEqual(self.main_remoto(), antes)
        self.assertEqual(self.git('rev-parse', 'main'), main_antes)
        self.assertEqual(self.git('rev-parse', e['branch']), sha)
        gate.assert_not_called()
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo'], totales[0]['regate']),
                         ('error', 'conflicto', 'omitido'))
        self.skill.assert_not_called()

    def test_mergear_sin_pedido_se_rechaza_y_no_hay_retoque_propio(self):
        # PO-TECNICO punto 3 (enmienda 15:0x): se borra el retoque propio. Un PR sin
        # pedido se rechaza con el mensaje que manda crear el pedido con un PM;
        # ni se mide el tope ni se corre el gate sobre el head.
        e = self.launch(); head = self.commit(e)       # rama del PO; nadie la registró como pedido
        merges, self.agrega = [], dw_cierre.TOPE_RETOQUE + 1
        self.approve_head(7, head)
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', head))
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            if 'state,mergeCommit' in args:
                return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                                   'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
            return json.dumps({'state': 'OPEN', 'baseRefName': 'main', 'headRefOid': head, 'additions': self.agrega})
        self.gh_extra = gh_extra
        sin_pedido = 'sin pedido: no hay retoque propio; crea el pedido con un PM'
        with self.assertRaisesRegex(ValueError, sin_pedido):          # antes: agrega 151 líneas
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertFalse((self.base/'gate.log').exists())             # sin retoque: ni se compila
        self.agrega = dw_cierre.TOPE_RETOQUE
        (self.base/'gate-red').touch()
        with self.assertRaisesRegex(ValueError, sin_pedido):          # antes: gate rechazado
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(merges, [])                                  # rechazado: main intacto
        (self.base/'gate-red').unlink()
        with self.assertRaisesRegex(ValueError, sin_pedido):      # antes: mergeaba
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(len(merges), 0)                              # antes: (True, head, 1)
        self.assertFalse((self.base/'gate.log').exists())             # antes: gate.log == [head, head]

    def test_mergear_sin_pedido_rechaza_head_atrasado_y_verde(self):
        # PO-TECNICO punto 3 (enmienda 15:0x): sin pedido no hay retoque, así que
        # ni el head atrasado ni el head al día llegan a mergear ni a compilar.
        e = self.launch(); viejo = self.commit(e)
        (self.project/'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt'); self.git('commit', '-qm', 'ajeno'); self.git('push', '-q', 'origin', 'main')
        main_antes = self.git('rev-parse', 'main')
        self.head, merges = viejo, []
        self.approve_head(7, viejo)
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            if 'state,mergeCommit' in args:
                return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                                   'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
            return json.dumps({'state': 'OPEN', 'baseRefName': 'main', 'headRefOid': self.head, 'additions': 3})
        self.gh_extra = gh_extra
        sin_pedido = 'sin pedido: no hay retoque propio; crea el pedido con un PM'
        with self.assertRaisesRegex(ValueError, sin_pedido):     # antes: no está al día con main
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(merges, [])
        self.assertFalse((self.base/'gate.log').exists())       # sin retoque: ni se compila
        self.git('merge', '-q', '--no-edit', 'main', repo=e['directory'])
        self.head = self.git('rev-parse', 'HEAD', repo=e['directory'])
        self.approve_head(7, self.head)
        with self.assertRaisesRegex(ValueError, sin_pedido): # antes: mergeaba
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(len(merges), 0)                         # antes: 1
        self.assertEqual(self.git('rev-parse', 'main'), main_antes)  # antes: self.head
        self.assertFalse((self.base/'gate.log').exists())        # antes: gate.log == [self.head]

    def test_mergear_rechaza_pr_que_borra_assert_sin_motivo_y_lo_acepta_con_candados_ok(self):
        # CANDADOS-GATE (dueño M-344) + CANDADOS-NETO: mergear rechaza el PR que
        # borra una aserción que existe en la base sin --candados-ok; con motivo
        # mergea y el motivo queda en el recibo y en el aviso. El neto se mide
        # contra la base: la demo ya está en main antes del lanzamiento.
        demo = ('import unittest\nclass Demo(unittest.TestCase):\n'
                '    def test_x(self):\n        self.assertEqual(1, 1)\n')
        (self.project/'scripts/tests').mkdir(parents=True, exist_ok=True)
        (self.project/'scripts/tests/test_candado_demo.py').write_text(demo)
        self.git('add', 'scripts/tests/test_candado_demo.py')
        self.git('commit', '-qm', 'base con assert')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch()
        tf = Path(e['directory'])/'scripts/tests/test_candado_demo.py'
        tf.write_text('import unittest\nclass Demo(unittest.TestCase):\n'
                      '    def test_x(self):\n        pass\n')
        self.git('commit', '-qam', 'borra assert sin motivo', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        # ROJO-EN-REGISTRO: el test modificado pasa sobre la base (no detecta
        # nada), así que el registro exige la excepción declarada; el candado
        # de este test (el --candados-ok de mergear) queda intacto.
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        worktree_fixture.revisar_ok(str(self.root), e['id'], sha)
        self.register_pr(e, sha, sin_rojo='el PR solo debilita un test sin tocar producción; lo cubre --candados-ok')
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        with self.assertRaisesRegex(ValueError, 'candados'):
            dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(self.main_remoto(), antes)  # rechazado: main intacto
        with self.assertRaisesRegex(ValueError, 'candados'):
            dw_cierre.mergear(str(self.root), e['id'], None, str(self.database), '   ')
        self.assertEqual(self.main_remoto(), antes)
        result = dw_cierre.mergear(str(self.root), e['id'], None, str(self.database),
                            'limpieza: el test no probaba nada')
        self.assertEqual((result['status'], self.main_remoto() != antes), ('closed', True))
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual(recibo.get('candados_ok'), 'limpieza: el test no probaba nada')
        mensajes = inbox.messages(str(self.root), 'PM-test')
        # REGISTRO-SIN-SUITE: sin worker de registro ni merge encolado, el aviso
        # de integrado (remitente `mergear`, clase `resultado`) es el que cuenta
        # este test; el encargo de candados (remitente `registrar-pr`, clase
        # `tecnico`) es otro mensaje del mismo buzón (M-2612).
        avisos = [a for a in mensajes if a.sender == 'mergear' and '{clase:resultado}' in a.text]
        self.assertEqual(len(avisos), 1)
        self.assertTrue(any('Candados-ok: limpieza: el test no probaba nada.' in a.text for a in avisos))
        encargos = [a for a in mensajes if a.sender == 'registrar-pr' and '{clase:tecnico}' in a.text]
        self.assertEqual(len(encargos), 1)
        self.assertIn('relay inbox send --pide candados-ok', encargos[0].text)

    def test_mergear_acepta_rework_del_propio_test_sin_candados_ok(self):
        # CANDADOS-NETO candado 1: agrega un test y luego cambia una aserción de
        # ese test: el neto base..head no borra nada, entra sin --candados-ok.
        e = self.launch()
        tf = Path(e['directory'])/'scripts/tests/test_candado_rework.py'
        tf.parent.mkdir(parents=True, exist_ok=True)
        tf.write_text('import unittest\nclass Rework(unittest.TestCase):\n'
                      '    def test_x(self):\n        self.assertEqual(1, 1)\n')
        self.git('add', 'scripts/tests/test_candado_rework.py', repo=e['directory'])
        self.git('commit', '-qm', 'agrega test con assert', repo=e['directory'])
        tf.write_text('import unittest\nclass Rework(unittest.TestCase):\n'
                      '    def test_x(self):\n        self.assertEqual(1, 2)\n')
        self.git('commit', '-qam', 'rework: corrige su aserción', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        self.deliver(e, sha)
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        result = dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual((result['status'], self.main_remoto() != antes), ('closed', True))
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertNotIn('candados_ok', recibo)

    def test_legada_codex_dev_se_descarta(self):
        """Candado 2026-11-27: codex/dev/ no se descarta por el cauce administrado."""
        e = self.launch_legacy('T-8--PM-test--legada')
        with self.assertRaisesRegex(ValueError, 'worktree administrado verificable'):
            dw_cierre.descartar(str(self.root), e['id'], 'reemplazada por D-2', str(self.database))
        self.assertTrue(Path(e['directory']).exists())
        self.assertIn(e['branch'], self.git('branch', '--list'))

class SoloLecturaMixin:
    """Ayudantes de cierre sin merge, compartidos con `test_pipeline_worktree`.

    Sin métodos `test_*`: discovery no debe recoger este mismo caso dos veces.
    """

    def status(self, lane):
        epic = self.root.parent / 'epic-x'
        epic.mkdir(exist_ok=True)
        (epic / 'STATUS.md').write_text('| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n'
                                        + (f'| T-1 mapeo | {lane} | — | in progress | dev | — | 2026-11-17 |\n' if lane else ''))

    def reporte(self):
        path = self.root.parent / 'epic-x' / 'T-1-reporte.md'
        path.write_text('# T-1\n\n| archivo | fila |\n')
        return str(path)

    def cerrar(self, entry):
        return dw_cierre.close_sin_merge(str(self.root), entry['id'], self.reporte(), str(self.database))

    def vivo(self, entry):
        return Path(entry['directory']).exists() and entry['branch'] in self.git('branch', '--list')


@salta_en_rapido
class SoloLecturaTest(SoloLecturaMixin, unittest.TestCase):
    """`cerrar --sin-merge`: la Lane sale de STATUS.md; sin fila única o con otra Lane, falla y no toca nada."""
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit
    prefijo, prefijo_linea = DevWorktreeFixture.prefijo, DevWorktreeFixture.prefijo_linea

    def test_retira_worktree_y_rama_sin_merge_y_es_idempotente(self):
        self.status('solo lectura')
        e = self.launch()
        main = self.git('rev-parse', 'main')
        data = self.cerrar(e)
        self.assertEqual((data['status'], data['sin_merge']), ('closed', True))
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        self.assertEqual(self.git('rev-parse', 'main'), main)
        self.assertEqual(self.cerrar(e), data)
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())['status'], 'closed')

    def test_sin_fila_o_con_otra_lane_falla_explicito_y_no_toca_nada(self):
        e = self.launch()
        for lane in (None, 'dev', 'solo lectura extendida'):
            self.status(lane)
            with self.assertRaisesRegex(ValueError, 'no adivina'):
                self.cerrar(e)
            self.assertTrue(self.vivo(e))
        self.assertFalse(dw_nucleo.receipt(str(self.root), e['id']).exists())

    def test_rama_con_cambios_o_reporte_fuera_de_gestion_no_se_cierra(self):
        self.status('Solo-lectura')
        e = self.launch()
        afuera = self.base / 'reporte.md'
        afuera.write_text('x\n')
        with self.assertRaisesRegex(ValueError, 'dentro de la carpeta de gestión'):
            dw_cierre.close_sin_merge(str(self.root), e['id'], str(afuera), str(self.database))
        self.commit(e)
        with self.assertRaisesRegex(ValueError, 'no deja commits'):
            self.cerrar(e)
        self.assertTrue(self.vivo(e))

    def test_cli_cerrar_exige_integrado_o_sin_merge_con_reporte(self):
        self.status('solo lectura')
        e = self.launch()
        base = ['cerrar', str(self.root), '--pedido', e['id']]
        with patch.object(dw_cierre, 'close_sin_merge', return_value={}) as sin_merge:
            for args in ([], ['--sin-merge'], ['--sin-merge', '--reporte', 'r.md', '--integrado', 'x']):
                with self.assertRaises(SystemExit) as salida:
                    dw.main(base + args)
                self.assertEqual(salida.exception.code, 2)
            self.assertEqual(dw.main(base + ['--sin-merge', '--reporte', 'r.md']), 0)
            sin_merge.assert_called_once()
