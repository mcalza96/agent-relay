//! RUST-64 criteria over fixture repos and a scratch log.
//!
//! 1. Closing twice yields the same state and a single `Cerrado` event.
//! 2. Closing without a worktree still completes the retire.
//! 3. `decidir` only closes from `Mergeado` (`Cerrado` is a no-op).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use relay_core::testkit::git as gemelas;
use relay_git::GitCli;
use relay_log::{conectar, ruta_db};
use relay_request::close::{self, Accion, CierreArgs};
use relay_request::retiro::Retiro;
use std::path::PathBuf;

const ACTOR: &str = "po-test";
const AHORA: &str = "2026-12-05T12:00:00Z";
const ORIGEN: &str = "test-cerrar";

fn sha(c: char) -> Sha {
    Sha::nuevo(c.to_string().repeat(40)).expect("sha de prueba")
}

fn arbol() -> ArbolId {
    ArbolId::nuevo("c".to_string().repeat(64)).expect("arbol de prueba")
}

fn evento_mergeado() -> Vec<Evento> {
    let pedido = PedidoId::nuevo("T-1--PM-x--001").expect("pedido");
    let intento = IntentoId::nuevo("i-1").expect("intento");
    let sesion = SesionId::nuevo("s-1").expect("sesion");
    let actor = Actor::nuevo(ACTOR).expect("actor");
    let en = Instante::nuevo(AHORA).expect("instante");
    vec![
        Evento::Lanzado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            base: sha('b'),
            rama: "dev/t-1".to_string(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Arrancado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            sesion,
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Entregado {
            pedido: pedido.clone(),
            intento: intento.clone(),
            head: sha('a'),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::ARevision {
            pedido: pedido.clone(),
            arbol: arbol(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::PrAbierta {
            pedido: pedido.clone(),
            pr: NumeroPr::nuevo(7).expect("pr"),
            head: sha('a'),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Firmada {
            pedido: pedido.clone(),
            head: sha('a'),
            actor: actor.clone(),
            en: en.clone(),
            harness: None,
            sesion: None,
            nota: None,
        },
        Evento::EncoladaMerge {
            pedido: pedido.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        Evento::Mergeada {
            pedido,
            actor,
            en,
            nota: None,
        },
    ]
}

struct Mundo {
    _tmp: tempfile::TempDir,
    base: rusqlite::Connection,
    repo: PathBuf,
    pedido: PedidoId,
    tip: String,
}

impl Mundo {
    fn nuevo(con_worktree: bool) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let raiz = tmp.path().join("inbox");
        std::fs::create_dir_all(&raiz).expect("inbox");
        let mut base = conectar(&ruta_db(&raiz)).expect("eventos.db");
        let repo = tmp.path().join("app");
        gemelas::init(&repo, "f.txt", "base\n").expect("repo");
        gemelas::rama(&repo, "dev/t-1").expect("rama");
        let tip = gemelas::cometer(&repo, "f.txt", "trabajo\n", "entrega").expect("tip");
        gemelas::ir(&repo, "main").expect("vuelta");
        let pedido = PedidoId::nuevo("T-1--PM-x--001").expect("pedido");
        let semilla = Pedido::nuevo(
            pedido.clone(),
            Ticket::nuevo("T-1").expect("ticket"),
            "dev/t-1".to_string(),
        );
        let tx = base.transaction().expect("tx");
        relay_log::sembrar(&tx, &semilla, AHORA).expect("sembrar");
        tx.commit().expect("commit");
        for (i, evento) in evento_mergeado().into_iter().enumerate() {
            relay_log::registrar(&mut base, &evento, &format!("{ORIGEN}-{i}"), None)
                .expect("mergeado");
        }
        let dir = tmp.path().join("wt-t-1");
        if con_worktree {
            std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["worktree", "add", &dir.to_string_lossy(), "dev/t-1"])
                .output()
                .expect("worktree add");
        }
        Self {
            _tmp: tmp,
            base,
            repo,
            pedido,
            tip,
        }
    }

    fn retiro(&self) -> Retiro {
        Retiro {
            proyecto: self.repo.clone(),
            dir: self.repo.parent().expect("padre").join("wt-t-1"),
            rama_ref: "refs/heads/dev/t-1".to_string(),
            tip: Some(self.tip.clone()),
            retira: self.pedido.as_str().to_string(),
        }
    }

    fn cerrados(&self) -> i64 {
        self.base
            .query_row(
                "SELECT COUNT(*) FROM eventos WHERE tipo = 'Cerrado' AND pedido = ?1",
                [self.pedido.as_str()],
                |f| f.get(0),
            )
            .expect("conteo")
    }
}

#[test]
fn cerrar_dos_veces_da_el_mismo_estado_y_un_solo_evento() {
    let mut mundo = Mundo::nuevo(true);
    let git = GitCli;
    let retiro = mundo.retiro();
    let args = CierreArgs {
        pedido: &mundo.pedido,
        retiro: &retiro,
        vivos: &[],
        actor: ACTOR,
        ahora: AHORA,
        origen: ORIGEN,
    };
    let primero = close::cerrar(&mut mundo.base, &git, &args).expect("primer cierre");
    assert_eq!(primero.estado(), &Estado::Cerrado);
    assert!(!mundo.retiro().dir.exists(), "el worktree se retira");
    assert_eq!(mundo.cerrados(), 1, "un solo evento Cerrado");
    let segundo = close::cerrar(&mut mundo.base, &git, &args).expect("segundo cierre");
    assert_eq!(segundo, primero, "el mismo estado");
    assert_eq!(mundo.cerrados(), 1, "sigue un solo evento");
}

#[test]
fn cerrar_sin_worktree_igual_se_completa() {
    let mut mundo = Mundo::nuevo(false);
    assert!(!mundo.retiro().dir.exists(), "sin worktree de partida");
    let git = GitCli;
    let retiro = mundo.retiro();
    let args = CierreArgs {
        pedido: &mundo.pedido,
        retiro: &retiro,
        vivos: &[],
        actor: ACTOR,
        ahora: AHORA,
        origen: ORIGEN,
    };
    let cerrado = close::cerrar(&mut mundo.base, &git, &args).expect("cierra sin worktree");
    assert_eq!(cerrado.estado(), &Estado::Cerrado);
    assert_eq!(mundo.cerrados(), 1);
    let otra_vez = close::cerrar(&mut mundo.base, &git, &args).expect("re-cierra sin worktree");
    assert_eq!(otra_vez, cerrado);
    assert_eq!(mundo.cerrados(), 1);
}

#[test]
fn decidir_solo_cierra_desde_mergeado() {
    assert_eq!(
        close::decidir(&Estado::Mergeado).expect("mergeado"),
        Accion::Cerrar
    );
    assert_eq!(
        close::decidir(&Estado::Cerrado).expect("cerrado"),
        Accion::Nada
    );
    for estado in [
        Estado::Alta,
        Estado::Encolado,
        Estado::Trabajando,
        Estado::Entregado,
        Estado::EnRevision,
        Estado::Detenido,
        Estado::Devuelto,
        Estado::Descartado,
    ] {
        assert!(
            close::decidir(&estado).is_err(),
            "no cierra desde {}",
            estado.nombre()
        );
    }
    assert_eq!(
        close::decidir_legado("closed", false).expect("cerrado"),
        Accion::Nada
    );
    assert_eq!(
        close::decidir_legado("verified", true).expect("verificado"),
        Accion::Cerrar
    );
    assert!(close::decidir_legado("delivered", false).is_err());
}
