//! Vigía de PR mergeada (RUST-63): con el doble de forja, 100 PRs
//! abiertas cuestan como máximo una consulta por PR y por intervalo; la
//! mergeada con head conocido emite su `oid` una sola vez, con backoff ante
//! la cuota agotada y fail-closed ante cualquier duda.
//!
//! La paridad con el Python (`ya_mergeada`, `merged_prs`) se comprueba
//! contra `fixtures/pr_vigia/esperado.json`, capturado del Python actual
//! antes del puente.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::ids::{NumeroPr, PedidoId, Sha};
use relay_engine::pr_vigia::{
    veredicto, ErrorForja, EstadoPr, Forja, Mergeado, Vigia, Vigilado, VistaPr, ESPERA_TRANSITORIO,
    TOPE_CONSULTAS,
};
use relay_git::arbol::FalsoGit;
use std::collections::HashMap;
use std::path::PathBuf;

const MANIFIESTO: &str = env!("CARGO_MANIFEST_DIR");
const CABEZA: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const FUSION: &str = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5";

fn sha(texto: &str) -> Sha {
    Sha::nuevo(texto.to_string()).expect("sha del test")
}

fn pedido(n: u64) -> PedidoId {
    PedidoId::nuevo(format!("PED-{n}")).expect("pedido del test")
}

fn numero(n: u64) -> NumeroPr {
    NumeroPr::nuevo(n).expect("pr del test")
}

fn vigilado(n: u64, cabezas: Vec<Sha>) -> Vigilado {
    Vigilado {
        pedido: pedido(n),
        pr: numero(n),
        cabezas,
        repo: PathBuf::from(format!("/repo{n}")),
    }
}

fn abierta() -> VistaPr {
    VistaPr {
        estado: EstadoPr::Abierta,
        cabeza: CABEZA.to_string(),
        fusion: None,
    }
}

fn mergeada() -> VistaPr {
    VistaPr {
        estado: EstadoPr::Mergeada,
        cabeza: CABEZA.to_string(),
        fusion: Some(FUSION.to_string()),
    }
}

/// Doble de forja: vistas guionadas, cuenta cada llamada (criterio 1).
#[derive(Default)]
struct ForjaFalsa {
    vistas: HashMap<u64, Result<VistaPr, ErrorForja>>,
    llamadas: Vec<u64>,
}

impl ForjaFalsa {
    fn con(mut self, pr: u64, vista: Result<VistaPr, ErrorForja>) -> Self {
        self.vistas.insert(pr, vista);
        self
    }
}

impl Forja for ForjaFalsa {
    fn vista(&mut self, pr: NumeroPr) -> Result<VistaPr, ErrorForja> {
        self.llamadas.push(pr.get());
        self.vistas
            .remove(&pr.get())
            .unwrap_or(Err(ErrorForja::Duro("sin vista".to_string())))
    }
}

fn git_ok() -> FalsoGit {
    FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok("mainsha"))
        .con(
            &format!("merge-base --is-ancestor {CABEZA} mainsha"),
            Ok(""),
        )
}

#[test]
fn cien_abiertas_cuestan_una_consulta_por_pr() {
    let vigilados: Vec<Vigilado> = (1..=100).map(|n| vigilado(n, vec![sha(CABEZA)])).collect();
    let mut forja = ForjaFalsa::default();
    for n in 1..=100 {
        forja = forja.con(n, Ok(abierta()));
    }
    let git = git_ok();
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert!(salida.mergeados.is_empty());
    assert_eq!(salida.consultas, 100);
    assert_eq!(forja.llamadas.len(), 100);
    // La pasada siguiente vuelve a costar una por PR: ni más ni memoria falsa.
    for n in 1..=100 {
        forja = forja.con(n, Ok(abierta()));
    }
    let salida = vigia.tick(2, &vigilados, &mut forja, &git, "main");
    assert_eq!(salida.consultas, 100);
    assert_eq!(forja.llamadas.len(), 200);
}

#[test]
fn mergeada_con_head_conocido_emite_el_sha_del_merge() {
    let vigilados = vec![vigilado(7, vec![sha(CABEZA)])];
    let mut forja = ForjaFalsa::default().con(7, Ok(mergeada()));
    let git = git_ok();
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert_eq!(
        salida.mergeados,
        vec![Mergeado {
            pedido: pedido(7),
            pr: numero(7),
            sha: sha(FUSION),
        }]
    );
    assert_eq!(salida.consultas, 1);
}

#[test]
fn emitida_no_se_reconsulta_y_sobrevive_al_reinicio() {
    let dir = tempfile::tempdir().expect("tempdir");
    let estado = dir.path().join("vigia.json");
    let vigilados = vec![vigilado(7, vec![sha(CABEZA)])];
    let git = git_ok();
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let mut forja = ForjaFalsa::default().con(7, Ok(mergeada()));
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert_eq!(salida.mergeados.len(), 1);
    vigia.guardar(&estado).expect("guarda");
    // Segunda pasada: la emitida no se reconsulta aunque siga vigilada.
    let salida = vigia.tick(2, &vigilados, &mut forja, &git, "main");
    assert!(salida.mergeados.is_empty());
    assert_eq!(salida.consultas, 0);
    assert_eq!(forja.llamadas, vec![7]);
    // Tras reiniciar (carga del disco) tampoco se reconsulta.
    let mut otro = Vigia::cargar(&estado, TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let mut forja = ForjaFalsa::default().con(7, Ok(mergeada()));
    let salida = otro.tick(3, &vigilados, &mut forja, &git, "main");
    assert!(salida.mergeados.is_empty());
    assert_eq!(salida.consultas, 0);
    assert!(forja.llamadas.is_empty());
}

#[test]
fn transitorio_detiene_la_pasada_con_backoff() {
    let vigilados: Vec<Vigilado> = (1..=5).map(|n| vigilado(n, vec![sha(CABEZA)])).collect();
    let mut forja = ForjaFalsa::default();
    for n in [1, 2, 4, 5] {
        forja = forja.con(n, Ok(abierta()));
    }
    forja = forja.con(3, Err(ErrorForja::Transitorio("cuota agotada".to_string())));
    let git = git_ok();
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert!(salida.mergeados.is_empty());
    assert_eq!(forja.llamadas, vec![1, 2, 3]);
    // Dentro de la espera: cero consultas.
    let salida = vigia.tick(2, &vigilados, &mut forja, &git, "main");
    assert_eq!(salida.consultas, 0);
    assert_eq!(forja.llamadas, vec![1, 2, 3]);
    // Pasada la espera retoma donde cortó (cursor rotativo, sin saltar la 3).
    for n in [1, 2, 4, 5] {
        forja = forja.con(n, Ok(abierta()));
    }
    forja = forja.con(3, Ok(abierta()));
    let salida = vigia.tick(1 + ESPERA_TRANSITORIO, &vigilados, &mut forja, &git, "main");
    assert_eq!(salida.consultas, 5);
    assert!(forja.llamadas.contains(&3));
}

#[test]
fn duro_y_duda_son_fail_closed_solo_para_esa_pr() {
    let otro = "f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6";
    let vigilados: Vec<Vigilado> = vec![
        vigilado(1, vec![sha(CABEZA)]),
        vigilado(2, vec![sha(CABEZA)]),
        vigilado(3, vec![sha(CABEZA)]),
        vigilado(4, vec![sha(CABEZA)]),
        vigilado(5, vec![sha(CABEZA)]),
        vigilado(6, vec![sha(CABEZA)]),
        vigilado(7, vec![]),
    ];
    let mut forja = ForjaFalsa::default()
        .con(1, Err(ErrorForja::Duro("json roto".to_string())))
        .con(2, Ok(abierta()))
        .con(
            3,
            Ok(VistaPr {
                estado: EstadoPr::Cerrada,
                cabeza: CABEZA.to_string(),
                fusion: None,
            }),
        )
        .con(
            4,
            Ok(VistaPr {
                estado: EstadoPr::Mergeada,
                cabeza: otro.to_string(),
                fusion: Some(FUSION.to_string()),
            }),
        )
        .con(
            5,
            Ok(VistaPr {
                estado: EstadoPr::Mergeada,
                cabeza: CABEZA.to_string(),
                fusion: None,
            }),
        )
        .con(6, Ok(mergeada()))
        .con(7, Ok(mergeada()));
    // El ancestro falla: la 6 tampoco emite, sin tumbar la pasada.
    let git = FalsoGit::default()
        .con("fetch origin main", Ok(""))
        .con("rev-parse refs/remotes/origin/main", Ok("mainsha"))
        .con(
            &format!("merge-base --is-ancestor {CABEZA} mainsha"),
            Err("no es ancestro"),
        );
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert!(salida.mergeados.is_empty());
    // Todas se consultaron salvo la 7 (sin heads conocidos... se consulta
    // igual: la duda decide, no la llamada).
    assert_eq!(salida.consultas, 7);
}

#[test]
fn presupuesto_corta_la_pasada_y_el_cursor_retoma() {
    let vigilados: Vec<Vigilado> = (1..=25).map(|n| vigilado(n, vec![sha(CABEZA)])).collect();
    let mut forja = ForjaFalsa::default();
    for n in 1..=25 {
        forja = forja.con(n, Ok(abierta()));
    }
    let git = git_ok();
    let mut vigia = Vigia::nuevo(10, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert_eq!(salida.consultas, 10);
    assert_eq!(forja.llamadas, (1..=10).collect::<Vec<_>>());
    for n in 1..=25 {
        forja = forja.con(n, Ok(abierta()));
    }
    let salida = vigia.tick(2, &vigilados, &mut forja, &git, "main");
    assert_eq!(forja.llamadas[10..], (11..=20).collect::<Vec<_>>());
    assert_eq!(salida.consultas, 10);
    for n in 1..=25 {
        forja = forja.con(n, Ok(abierta()));
    }
    let salida = vigia.tick(3, &vigilados, &mut forja, &git, "main");
    assert_eq!(salida.consultas, 10);
    assert_eq!(
        forja.llamadas[20..],
        vec![21, 22, 23, 24, 25, 1, 2, 3, 4, 5]
    );
}

#[test]
fn paridad_veredicto_con_python() {
    let base = format!("{MANIFIESTO}/tests/fixtures/pr_vigia");
    let vistas: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{base}/vistas.json")).expect("vistas"),
    )
    .expect("json");
    let esperado: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{base}/esperado.json")).expect("esperado"),
    )
    .expect("json");
    let vistas = vistas.get("vistas").expect("vistas");
    let veredictos = esperado.get("veredictos").expect("veredictos");
    let conocida = vec![sha(vistas["mergeada"]["headRefOid"]
        .as_str()
        .expect("cabeza"))];

    // Mismo veredicto que `ya_mergeada` sin el `git` (lo confirma el
    // llamador): MERGED + head conocido + oid → oid; lo demás → None.
    // (`dudosa` y `sin_oid` llegan a `None` sin `expect`: la duda también
    // es paridad.)
    let casos = [
        ("mergeada_conocida_ancestro", "mergeada"),
        ("abierta", "abierta"),
        ("cerrada", "cerrada"),
        ("dudosa", "dudosa"),
        ("sin_oid", "mergeada_sin_oid"),
    ];
    for (nombre, vista) in casos {
        let oid = vistas
            .get(vista)
            .and_then(VistaPr::de_json)
            .and_then(|v| veredicto(&v, &conocida))
            .map(|s| s.as_str().to_string());
        let espera = veredictos[nombre].as_str().map(str::to_string);
        assert_eq!(oid, espera, "paridad {nombre}");
    }
    // Head ajeno o ausente: None en ambos.
    let ajena = VistaPr::de_json(&vistas["mergeada_ajena"]).expect("vista");
    assert_eq!(veredicto(&ajena, &conocida), None);
    let v = VistaPr::de_json(&vistas["mergeada"]).expect("vista");
    assert_eq!(veredicto(&v, &[]), None);
    // El ancestro lo confirma el llamador: sin ancestro Python dice None y
    // el veredicto puro dice el oid (el `tick` con `git` roto tampoco emite).
    let v = VistaPr::de_json(&vistas["mergeada"]).expect("vista");
    assert!(veredicto(&v, &conocida).is_some());
    assert_eq!(
        veredictos["mergeada_conocida_sin_ancestro"],
        serde_json::Value::Null
    );
    let mut forja = ForjaFalsa::default().con(9, Ok(mergeada()));
    let git_roto = FalsoGit::default();
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &[vigilado(9, conocida)], &mut forja, &git_roto, "main");
    assert!(salida.mergeados.is_empty());
}

#[test]
fn paridad_lista_con_python() {
    let base = format!("{MANIFIESTO}/tests/fixtures/pr_vigia");
    let lista: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{base}/lista.json")).expect("lista"),
    )
    .expect("json");
    let esperado: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{base}/esperado.json")).expect("esperado"),
    )
    .expect("json");
    // La lista con una entrada no-objeto se rechaza (Python: ValueError).
    let respuesta = lista.get("respuesta").expect("respuesta");
    assert_eq!(esperado["lista_invalida"], "ValueError");
    assert!(relay_engine::puente::atender(
        &serde_json::json!({"op": "pr.lista_mergeadas", "respuesta": respuesta})
    )
    .is_err());
    // La lista válida se devuelve intacta (Python la devuelve tal cual).
    let valida = esperado.get("lista_valida").expect("lista_valida");
    let salida = relay_engine::puente::atender(
        &serde_json::json!({"op": "pr.lista_mergeadas", "respuesta": valida}),
    )
    .expect("lista válida");
    assert_eq!(salida.get("prs"), Some(valida));
}

#[test]
fn puente_pr_mergeada_veredicto() {
    // Falla en main con una aserción sobre el resultado (ahí la op no
    // existe y `atender` devuelve `Err`): con el cambio, veredicto puro.
    let base = format!("{MANIFIESTO}/tests/fixtures/pr_vigia");
    let vistas: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{base}/vistas.json")).expect("vistas"),
    )
    .expect("json");
    let vistas = vistas.get("vistas").expect("vistas");
    let payload = serde_json::json!({
        "op": "pr.mergeada",
        "vista": vistas["mergeada"],
        "cabezas": [CABEZA],
    });
    let respuesta =
        relay_engine::puente::atender(&payload).unwrap_or(serde_json::json!({"mergeada": false}));
    assert_eq!(
        respuesta.get("mergeada"),
        Some(&serde_json::Value::Bool(true))
    );
    assert_eq!(
        respuesta.get("oid").and_then(serde_json::Value::as_str),
        Some(FUSION)
    );
    let payload = serde_json::json!({
        "op": "pr.mergeada",
        "vista": vistas["abierta"],
        "cabezas": [CABEZA],
    });
    let respuesta =
        relay_engine::puente::atender(&payload).unwrap_or(serde_json::json!({"mergeada": true}));
    assert_eq!(
        respuesta.get("mergeada"),
        Some(&serde_json::Value::Bool(false))
    );
}

/// `git merge --no-ff` y `git push` offline en un fixture (el testkit solo
/// crea ramas y commits; la fusión es del escenario del vigía).
fn git_corrida(repo: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let salida = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@local")
        .env("GIT_COMMITTER_NAME", "fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@local")
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+00:00")
        .output()
        .map_err(|e| e.to_string())?;
    if !salida.status.success() {
        return Err(String::from_utf8_lossy(&salida.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

fn git_merge(repo: &std::path::Path, rama: &str) -> Result<String, String> {
    git_corrida(repo, &["merge", "-q", "--no-ff", rama, "-m", "merge"])?;
    git_corrida(repo, &["rev-parse", "HEAD"])
}

fn git_push(repo: &std::path::Path, rama: &str) -> Result<String, String> {
    git_corrida(repo, &["push", "-q", "origin", rama])
}

#[test]
fn cada_repo_trae_su_propio_main() {
    use std::path::Path as Camino;
    /// Git que responde por repo: el main de A solo contiene a la cabeza A.
    struct PorRepo;
    impl relay_git::Git for PorRepo {
        fn correr(&self, repo: &Camino, args: &[&str]) -> Result<String, relay_git::Error> {
            let repo = repo.to_string_lossy().into_owned();
            let esperado = format!("main-de-{repo}");
            let clave = args.join(" ");
            if clave == "fetch origin main" {
                return Ok(String::new());
            }
            if clave == "rev-parse refs/remotes/origin/main" {
                return Ok(esperado);
            }
            if args.len() == 4
                && args[0] == "merge-base"
                && args[1] == "--is-ancestor"
                && args[2].contains(repo.as_str())
                && args[3] == esperado.as_str()
            {
                return Ok(String::new());
            }
            Err(relay_git::Error::Git {
                args: clave,
                detalle: "no es ancestro".to_string(),
            })
        }
    }
    let cabeza_a = "a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0";
    let cabeza_b = "b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0";
    let fusion_a = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
    let fusion_b = "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1";
    // Las cabezas nombran su repo para que el doble distinga el cruce.
    let cabeza_a = format!("{cabeza_a}a");
    let cabeza_b = format!("{cabeza_b}b");
    let vigilados = vec![
        Vigilado {
            pedido: pedido(21),
            pr: numero(21),
            cabezas: vec![sha(&cabeza_a)],
            repo: PathBuf::from("a"),
        },
        Vigilado {
            pedido: pedido(22),
            pr: numero(22),
            cabezas: vec![sha(&cabeza_b)],
            repo: PathBuf::from("b"),
        },
    ];
    let mut forja = ForjaFalsa::default()
        .con(
            21,
            Ok(VistaPr {
                estado: EstadoPr::Mergeada,
                cabeza: cabeza_a.clone(),
                fusion: Some(fusion_a.to_string()),
            }),
        )
        .con(
            22,
            Ok(VistaPr {
                estado: EstadoPr::Mergeada,
                cabeza: cabeza_b.clone(),
                fusion: Some(fusion_b.to_string()),
            }),
        );
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &PorRepo, "main");
    // Sin fetch por repo, la segunda se validaría contra el main de la
    // primera y no emitiría.
    assert_eq!(salida.mergeados.len(), 2);
}

#[test]
fn git_real_fetch_y_ancestro_sin_red() {
    // Repos fixture en tempdir (testkit): el `fetch` contra el remoto local
    // y el `merge-base` deciden de verdad, sin `gh` ni red.
    let base = tempfile::tempdir().expect("tempdir");
    let (_bare, clon) = relay_core::testkit::git::con_remoto(base.path(), "r").expect("remoto");
    relay_core::testkit::git::rama(&clon, "feature").expect("rama");
    let cabeza =
        relay_core::testkit::git::cometer(&clon, "f.txt", "cambio\n", "feature").expect("commit");
    relay_core::testkit::git::ir(&clon, "main").expect("main");
    let fusion = git_merge(&clon, "feature").expect("merge");
    git_push(&clon, "main").expect("push");
    let git = relay_git::GitCli;
    let mut forja = ForjaFalsa::default().con(
        11,
        Ok(VistaPr {
            estado: EstadoPr::Mergeada,
            cabeza: cabeza.clone(),
            fusion: Some(fusion.clone()),
        }),
    );
    let vigilados = vec![Vigilado {
        pedido: pedido(11),
        pr: numero(11),
        cabezas: vec![sha(&cabeza)],
        repo: clon.clone(),
    }];
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert_eq!(
        salida.mergeados,
        vec![Mergeado {
            pedido: pedido(11),
            pr: numero(11),
            sha: sha(&fusion),
        }]
    );
    // Un head fuera de main no emite aunque la vista diga MERGED.
    let fuera = "d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0";
    let mut forja = ForjaFalsa::default().con(
        12,
        Ok(VistaPr {
            estado: EstadoPr::Mergeada,
            cabeza: fuera.to_string(),
            fusion: Some(fusion.clone()),
        }),
    );
    let vigilados = vec![Vigilado {
        pedido: pedido(12),
        pr: numero(12),
        cabezas: vec![sha(fuera)],
        repo: clon,
    }];
    let mut vigia = Vigia::nuevo(TOPE_CONSULTAS, ESPERA_TRANSITORIO);
    let salida = vigia.tick(1, &vigilados, &mut forja, &git, "main");
    assert!(salida.mergeados.is_empty());
}

// RUST-63 (reemplaza `scripts/tests/test_gh_cuota.py`): el sondeo vive tras
// el binario con presupuesto + backoff; Python solo puentea.
#[test]
fn sondeo_identidad_rechaza_numero_invalido() {
    let salida = relay_engine::puente::atender(
        &serde_json::json!({"op": "pr.identidad", "repo": "/no-existe", "numero": 0}),
    );
    assert!(salida.is_err());
    assert!(salida.unwrap_err().contains("PR inválido"));
}

#[test]
fn sondeo_cierres_rechaza_rama_ilegible() {
    let salida = relay_engine::puente::atender(
        &serde_json::json!({"op": "pr.cierres", "repo": "/no-existe", "nombre": "o/r", "entrega": {"branch": ""}}),
    );
    assert!(salida.is_err());
}

#[test]
fn sondeo_vigilar_vacio_no_consulta() {
    let salida = relay_engine::puente::atender(
        &serde_json::json!({"op": "pr.vigilar", "repo": "/no-existe", "vigilados": []}),
    )
    .expect("vigilar vacío");
    assert_eq!(salida.get("consultas"), Some(&serde_json::Value::from(0)));
    assert_eq!(
        salida.get("mergeados"),
        Some(&serde_json::Value::Array(vec![]))
    );
}

#[test]
fn sondeo_vista_api_mapea_merged_y_abierta() {
    let mergeada = serde_json::json!({"state": "closed", "merged": true, "head": {"sha": CABEZA}, "merge_commit_sha": FUSION});
    let vista = relay_engine::pr_sondeo::vista_de_api(&mergeada).expect("vista");
    assert_eq!(vista.estado, EstadoPr::Mergeada);
    assert_eq!(vista.cabeza, CABEZA);
    let abierta = serde_json::json!({"state": "open", "merged": false, "head": {"sha": CABEZA}});
    let vista = relay_engine::pr_sondeo::vista_de_api(&abierta).expect("vista");
    assert_eq!(vista.estado, EstadoPr::Abierta);
}

#[test]
fn sondeo_paginas_acepta_unica_y_slurp() {
    let una = r#"[{"number": 1}]"#;
    assert_eq!(
        relay_engine::pr_sondeo::paginas(una)
            .expect("páginas")
            .len(),
        1
    );
    let slurp = r#"[[{"number": 1}], [{"number": 2}]]"#;
    assert_eq!(
        relay_engine::pr_sondeo::paginas(slurp)
            .expect("páginas")
            .len(),
        2
    );
    assert!(relay_engine::pr_sondeo::paginas(r#"{"no": "lista"}"#).is_err());
}
