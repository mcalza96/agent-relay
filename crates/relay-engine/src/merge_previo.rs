//! What a merge can know without a suite, checked before it queues
//! (RUST-66 B): ports `merge_precheck.prechequear` and `_falta_preview`.
//! A doomed merge never takes a gate turn. It reuses the precheck facts
//! (delay, fusion, tree tests, locks) kept under the inbox while head and
//! main do not change (PRECHEQUEO-UNICO), and runs the declared tree tests
//! only on the clean fusion (FLUJO-ARBOL-ANTES-DE-COLA), in a temporary
//! tree of the gate's own mechanism and cache. The frontier stays with the
//! worker (`close._merge_pr` and `register`), which checks it again before
//! anything reaches main.

use crate::firma_nativa;
use relay_core::texto::primera_linea;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::Value;
use std::path::Path;

const MAIN: &str = "refs/remotes/origin/main";

/// What a precheck reads.
pub struct Previo<'a> {
    pub project: &'a Path,
    pub root: &'a Path,
    pub gestion: &'a Path,
    pub pr: u64,
    pub head: Option<&'a str>,
    pub candados_ok: Option<&'a str>,
    pub merge_auto: bool,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
}

/// The precheck facts kept under `<root>/.consumidores/prechequeo/<pr>.json`:
/// `registrar-pr` seeds the delay it already checked, and every later
/// consumer (aprobar's drainer, the sweep, `mergear`) reuses them while head
/// and main do not change (PRECHEQUEO-UNICO).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Hechos {
    #[serde(default)]
    atraso: Option<Atraso>,
    #[serde(default)]
    candados: Option<Candados>,
}

/// The delay-with-main section: ancestry, fusion commit and tree tests.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Atraso {
    head: String,
    main: String,
    /// `head` already contains `main`: nothing to fuse nor test.
    #[serde(default)]
    al_dia: bool,
    /// The fusion commit the gate would judge, once built.
    #[serde(default)]
    commit: Option<String>,
    /// The refusal when the text conflict cannot be resolved.
    #[serde(default)]
    conflicto: Option<String>,
    /// The files both sides touched, kept with the conflict.
    #[serde(default)]
    archivos: Vec<String>,
    /// Tree tests: absent = not run, `ok` = green, else the red motive.
    #[serde(default)]
    arbol: Option<String>,
}

/// The deleted-assertions section, over one head and one authorization.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Candados {
    head: String,
    #[serde(default)]
    motivo: String,
    #[serde(default)]
    globs: String,
    /// The refusal came from the lock rule (a seal lifts it), not from the
    /// test-type rule that shares the check.
    #[serde(default)]
    sello: bool,
    /// `None` = passed; `Some` = refused with the motive.
    #[serde(default)]
    freno: Option<String>,
}

fn ruta_hechos(root: &Path, pr: u64) -> std::path::PathBuf {
    root.join(".consumidores")
        .join("prechequeo")
        .join(format!("{pr}.json"))
}

fn hechos_de(root: &Path, pr: u64) -> Hechos {
    std::fs::read_to_string(ruta_hechos(root, pr))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn guardar_hechos(root: &Path, pr: u64, h: &Hechos) {
    let ruta = ruta_hechos(root, pr);
    let Some(dir) = ruta.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let Ok(texto) = serde_json::to_string(h) else {
        return;
    };
    let tmp = dir.join(format!("{pr}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, texto).is_ok() {
        let _ = std::fs::rename(&tmp, &ruta);
    }
}

/// Records the delay check `registrar-pr` already made: up to date, or a
/// clean fusion whose judged commit it built. The merge precheck reuses it
/// while head and main stay the same.
pub fn sembrar_atraso(
    root: &Path,
    pr: u64,
    head: &str,
    main: &str,
    al_dia: bool,
    commit: Option<&str>,
) {
    let mut h = hechos_de(root, pr);
    h.atraso = Some(Atraso {
        head: head.to_string(),
        main: main.to_string(),
        al_dia,
        commit: commit.map(str::to_string),
        conflicto: None,
        archivos: Vec::new(),
        arbol: None,
    });
    guardar_hechos(root, pr, &h);
}

/// Whether a receipt of the PR has no preview registered (neither real
/// nor `--sin-preview`); unreadable receipts do not decide.
#[must_use]
pub fn falta_preview(root: &Path, pr: u64) -> bool {
    let ids = recibos::pedidos_de_pr(root, pr);
    let docs = relay_engine_base::receipt_base::docs_de(root, &ids);
    ids.iter().any(|id| {
        docs.get(id).cloned().flatten().is_some_and(|d| {
            d.get("pr").and_then(Value::as_u64) == Some(pr) && d.get("preview").is_none()
        })
    })
}

/// `(state, head)` of the PR from the forge, or `None` without an answer.
fn vista(p: &Previo) -> Option<(String, String)> {
    let repo = p.project.to_string_lossy();
    let nombre = p.forja.nombre_forja(&repo).ok()?;
    let texto = p
        .forja
        .api(&repo, &format!("repos/{nombre}/pulls/{}", p.pr))
        .ok()?;
    let pr: Value = serde_json::from_str(&texto).ok()?;
    let merged = pr.get("merged").and_then(Value::as_bool).unwrap_or(false);
    let estado = if merged {
        "MERGED"
    } else {
        match pr.get("state").and_then(Value::as_str)? {
            "open" => "OPEN",
            "closed" => "CLOSED",
            _ => return None,
        }
    };
    let head = pr.get("head")?.get("sha")?.as_str()?;
    // An odd shape or an invalid head sha is doubt (`None`), as the deleted
    // `PrView::from_rest` answered.
    relay_core::ids::Sha::nuevo(head.to_string()).ok()?;
    Some((estado.to_string(), head.to_string()))
}

/// Paths both sides touched since their base: the candidates for a text
/// conflict, for the message only.
fn en_conflicto(git: &dyn Git, project: &Path, main: &str, head: &str) -> Vec<String> {
    let Some(base) = relay_git::base_de_trabajo(git, project, main, head) else {
        return Vec::new();
    };
    let lado = |punta: &str| -> Vec<String> {
        git.correr(project, &["diff", "--name-only", &base, punta])
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    };
    let de_main = lado(main);
    lado(head)
        .into_iter()
        .filter(|f| de_main.contains(f))
        .collect()
}

/// `(clean, conflicted files)` of merging `head` onto `main`, untouched tree.
pub fn previa_fusion(
    git: &dyn Git,
    project: &Path,
    main: &str,
    head: &str,
) -> Result<(bool, Vec<String>), String> {
    match git.correr(
        project,
        &["merge-tree", "--write-tree", "--no-messages", main, head],
    ) {
        Ok(_) => Ok((true, Vec::new())),
        Err(relay_git::Error::Git { detalle, .. })
            if detalle.is_empty() || detalle.contains("conflict") =>
        {
            Ok((false, en_conflicto(git, project, main, head)))
        }
        Err(e) => Err(format!(
            "no se pudo pre-chequear la fusión ({e}); no se mergeó"
        )),
    }
}

/// Why a merge may not queue: a check refused (the signature is the merge
/// decision's question, never the precheck's), or a text conflict with main.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freno {
    /// Text conflict with main: the motive and the files both sides touched.
    Conflicto {
        motivo: String,
        archivos: Vec<String>,
    },
    /// A lock rule refused: the `candados_ok` seal is what lifts it
    /// (`merge_decision`), never a different rule's failure.
    Candados(String),
    Otro(String),
}

impl Freno {
    #[must_use]
    pub fn motivo(&self) -> &str {
        match self {
            Freno::Otro(m) | Freno::Candados(m) => m,
            Freno::Conflicto { motivo, .. } => motivo,
        }
    }
}

/// Refusal detail of a red tree run: the failing tests the JUnit names (at
/// most three, like the gate's rejection), else the phase that stopped it.
fn motivo_arbol(pr: u64, ran: &relay_gate::tree::Ran) -> String {
    let detalle = match relay_gate::resumen::failure_names(ran.summary.as_ref()) {
        Some(nombres) if !nombres.is_empty() => {
            let cuantos = nombres.len();
            let lista: Vec<&str> = nombres.iter().take(3).map(String::as_str).collect();
            let resto = cuantos.saturating_sub(lista.len());
            format!(
                "{}{}",
                lista.join(", "),
                if resto > 0 {
                    format!(" y {resto} más")
                } else {
                    String::new()
                }
            )
        }
        _ => relay_gate::verdict::fase_roja(&ran.run.output)
            .map_or_else(|| "sin detalle".to_string(), |f| format!("fase roja: {f}")),
    };
    format!("los tests de árbol del PR #{pr} fallan sobre origin/main: {detalle}")
}

/// Outcome of the declared tree tests over a fusion commit.
enum Arbol {
    /// No `tests_arbol` declared (or unreadable config): nothing to run.
    Nada,
    Verde,
    Rojo(Freno),
    /// The machine had no free capacity: the merge queues and the gate
    /// decides, exactly as before; nothing is cached.
    SinCupo,
}

/// The declared tree tests (`tests_arbol`) over the fusion commit (FLUJO-ARBOL-
/// ANTES-DE-COLA): the gate's own tree mechanism (`relay_gate::tree`) on a
/// temporary worktree of the fusion commit, with the gate's compile cache
/// (`[resources.cache]`).
///
/// The config is the fusion's own, not the checkout's: the gate judges F
/// with F's `proyecto.toml`, and main's checkout may name a test the branch
/// cut (#1939).
fn tests_de_arbol_en(p: &Previo, commit: &str) -> Arbol {
    let Ok((cfg, _)) = relay_gate::delivery::config_del_arbol(p.git, p.project, commit) else {
        return Arbol::Nada;
    };
    if cfg.tests_arbol.is_empty() {
        return Arbol::Nada;
    }
    let Some(res) = con_ranura(|con_ranura| {
        let (cache, _avisos) = relay_config::proyecto::cache_env(&cfg);
        let mut extra = cache;
        if con_ranura {
            // The slot is already ours: the heavy commands of the phases must
            // not wait for a second one (the same marker a gate run exports).
            extra.insert(relay_gate::ranuras::HELD_ENV.to_string(), "1".to_string());
        }
        let setup = relay_gate::tree::Setup {
            project: p.project.to_path_buf(),
            gestion: p.gestion.to_path_buf(),
            tool: p.project.to_path_buf(),
            tip: commit.to_string(),
            phases: relay_gate::delivery::tests_arbol_phases(&cfg),
            junit: cfg.junit.clone(),
            known_failures: cfg.fallos_conocidos.clone(),
            extra,
            overlay: None,
            state: relay_gate::tree::State::from_config(cfg.estado.as_ref()).ok()?,
            timeout_s: cfg.topes.gate_tope_s,
            test_max_s: cfg.topes.pt_test_max_s,
            failures_max: cfg.topes.pt_fallos_max,
            clean_junit: false,
            disco: relay_gate::tree::Disco::Maquina,
        };
        let inicio = std::time::Instant::now();
        let ran = relay_gate::tree::run(&setup, p.git, false).ok()?;
        let rojo = ran.run.code != 0
            || ran.run.timed_out
            || relay_gate::resumen::count(ran.summary.as_ref())
                .is_some_and(|c| relay_gate::verdict::cuenta_con_fallos(c.fallidos, c.errores));
        eprintln!(
            "[prechequeo] tests de árbol del PR #{} sobre origin/main: {} en {:.1} s",
            p.pr,
            if rojo { "rojo" } else { "verde" },
            inicio.elapsed().as_secs_f64()
        );
        rojo.then(|| Freno::Otro(motivo_arbol(p.pr, &ran)))
    }) else {
        return Arbol::SinCupo;
    };
    match res {
        Some(freno) => Arbol::Rojo(freno),
        None => Arbol::Verde,
    }
}

/// The delay section reusing the stored facts of `head` and `main`: ancestry,
/// the judged fusion commit and the tree tests. A refusal (conflict or red
/// tree) is cached; an infrastructure error is not.
fn atraso_y_arbol(
    p: &Previo,
    cfg: &relay_config::proyecto::ProyectoConfig,
    hechos: &mut Hechos,
    head: &str,
    main: &str,
) -> Option<Freno> {
    let guardado = hechos
        .atraso
        .as_ref()
        .filter(|h| h.head == head && h.main == main);
    if let Some(h) = guardado {
        if h.al_dia {
            return None;
        }
        if let Some(arbol) = &h.arbol {
            return (arbol != "ok").then(|| Freno::Otro(arbol.clone()));
        }
        if let Some(motivo) = &h.conflicto {
            return Some(Freno::Conflicto {
                motivo: motivo.clone(),
                archivos: h.archivos.clone(),
            });
        }
    }
    let al_dia = relay_git::ancestro(p.git, p.project, main, head).unwrap_or(false);
    if al_dia {
        hechos.atraso = Some(Atraso {
            head: head.to_string(),
            main: main.to_string(),
            al_dia: true,
            ..Atraso::default()
        });
        guardar_hechos(p.root, p.pr, hechos);
        return None;
    }
    let commit = guardado.and_then(|h| h.commit.clone());
    let (commit, conflicto) = match commit {
        Some(c) => (Some(c), None),
        None => match previa_fusion(p.git, p.project, main, head) {
            Ok((true, _)) => (
                relay_git::fusion::fusion_temporal(p.git, p.project, main, head, p.pr, None)
                    .ok()
                    .map(|(_, commit)| commit.to_string()),
                None,
            ),
            Ok((false, archivos)) => match resolver_verificado(p, main, head, cfg) {
                Some(c) => (Some(c), None),
                None => (None, Some(archivos)),
            },
            Err(_) => (None, None),
        },
    };
    let Some(commit) = commit else {
        // Only a text conflict is a fact worth keeping; a git failure is not.
        if let Some(archivos) = conflicto {
            let lista: Vec<&str> = archivos.iter().take(5).map(String::as_str).collect();
            let motivo = format!(
                "el PR #{} atrasa origin/main con conflictos de texto ({}): ponla al día y \
vuelve a registrar",
                p.pr,
                lista.join(", ")
            );
            hechos.atraso = Some(Atraso {
                head: head.to_string(),
                main: main.to_string(),
                conflicto: Some(motivo.clone()),
                archivos: archivos.clone(),
                ..Atraso::default()
            });
            guardar_hechos(p.root, p.pr, hechos);
            return Some(Freno::Conflicto { motivo, archivos });
        }
        return None;
    };
    // The judged commit is a fact before the (slow) tests run.
    hechos.atraso = Some(Atraso {
        head: head.to_string(),
        main: main.to_string(),
        commit: Some(commit.clone()),
        ..Atraso::default()
    });
    let (freno, arbol) = match tests_de_arbol_en(p, &commit) {
        Arbol::Nada | Arbol::Verde => (None, Some("ok".to_string())),
        Arbol::Rojo(f) => {
            let motivo = f.motivo().to_string();
            (Some(f), Some(motivo))
        }
        Arbol::SinCupo => (None, None),
    };
    if let Some(h) = hechos.atraso.as_mut() {
        h.arbol = arbol;
    }
    guardar_hechos(p.root, p.pr, hechos);
    freno
}

/// The deleted-assertions section, reusing the stored verdict of the same
/// head and authorization.
fn borrados_con_cache(p: &Previo, hechos: &mut Hechos, head: &str, globs: &str) -> Option<Freno> {
    let motivo = p.candados_ok.unwrap_or("").trim().to_string();
    if let Some(c) = hechos
        .candados
        .as_ref()
        .filter(|c| c.head == head && c.motivo == motivo && c.globs == globs)
    {
        return c.freno.clone().map(|m| {
            if c.sello {
                Freno::Candados(m)
            } else {
                Freno::Otro(m)
            }
        });
    }
    let (freno, sello) =
        match relay_gate::borrados::revisar(p.git, p.project, head, p.candados_ok, globs) {
            Ok(relay_gate::borrados::Salida::Pasa(_)) => (None, false),
            Ok(relay_gate::borrados::Salida::Rechazo(t)) => (
                Some(primera_linea(&t, "rechazado sin detalle").to_string()),
                true,
            ),
            Ok(relay_gate::borrados::Salida::Tipos(t)) => (
                Some(primera_linea(&t, "rechazado sin detalle").to_string()),
                false,
            ),
            // A git failure decides nothing and is not a fact: return the
            // brake without caching it, so the next pass retries.
            Err(e) => {
                return Some(Freno::Otro(
                    primera_linea(&e, "rechazado sin detalle").to_string(),
                ))
            }
        };
    hechos.candados = Some(Candados {
        head: head.to_string(),
        motivo,
        globs: globs.to_string(),
        sello,
        freno: freno.clone(),
    });
    guardar_hechos(p.root, p.pr, hechos);
    freno.map(|m| {
        if sello {
            Freno::Candados(m)
        } else {
            Freno::Otro(m)
        }
    })
}

/// The machine lock and heavy slot of one precheck tree run, held while
/// `f` runs; `None` when the machine has no free capacity (the merge then
/// queues and the gate decides, exactly as today). `f` receives whether a
/// slot is held, for the `RELAY_SLOT_HELD` marker.
fn con_ranura<T>(f: impl FnOnce(bool) -> T) -> Option<T> {
    let mut con_ranura = std::env::var_os(relay_gate::ranuras::HELD_ENV).is_some();
    let (_candado, ranura) = match relay_core::entorno::agent_relay_dir() {
        Some(maquina) => {
            let dir = relay_gate::ranuras::dir_ranuras(&maquina);
            std::fs::create_dir_all(&dir).ok()?;
            let candado = relay_core::fs::try_lock_path(&dir.join("merge-prechequeo.lock")).ok()?;
            let ranura = if con_ranura {
                None
            } else {
                Some(relay_gate::ranuras::try_take_slot(
                    &dir,
                    relay_gate::ranuras::limite_maquina(&maquina),
                )?)
            };
            (Some(candado), ranura)
        }
        None => (None, None),
    };
    con_ranura |= ranura.is_some();
    Some(f(con_ranura))
}

/// A mechanical resolution of `head` over `main`, verified before use: the
/// resolved fusion compiles (`cargo check --all-targets`, with the project's
/// warnings on the crates the PR touches) and passes the deleted-assertions
/// rule. `Some(commit)` only when every check is green; any failure discards
/// the whole resolution and keeps today's refusal.
fn resolver_verificado(
    p: &Previo,
    main: &str,
    head: &str,
    cfg: &relay_config::proyecto::ProyectoConfig,
) -> Option<String> {
    let mec = relay_git::fusion::fusion_mecanica(p.git, p.project, main, head).ok()??;
    let nombres: Vec<&str> = mec.reglas.iter().map(|r| r.nombre()).collect();
    let mensaje = format!(
        "precheck: mechanical fusion ({}) for PR #{}",
        nombres.join(", "),
        p.pr
    );
    let commit = p
        .git
        .correr(
            p.project,
            &[
                "-c",
                "user.name=precheck",
                "-c",
                "user.email=precheck@local",
                "commit-tree",
                mec.arbol.as_str(),
                "-p",
                main,
                "-p",
                head,
                "-m",
                &mensaje,
            ],
        )
        .ok()?;
    let commit = primera_linea(&commit, "");
    let cfg_f = relay_gate::delivery::config_del_arbol(p.git, p.project, &commit)
        .ok()?
        .0;
    // A project without Cargo.toml has nothing to compile (fixtures, other
    // languages): the merge-tree checks and the lock rule still decide.
    if p.git
        .correr(
            p.project,
            &["cat-file", "-e", &format!("{commit}:Cargo.toml")],
        )
        .is_ok()
    {
        con_ranura(|con_ranura| {
            let (cache, _avisos) = relay_config::proyecto::cache_env(&cfg_f);
            let mut extra = cache;
            if con_ranura {
                extra.insert(relay_gate::ranuras::HELD_ENV.to_string(), "1".to_string());
            }
            let setup = relay_gate::tree::Setup {
                project: p.project.to_path_buf(),
                gestion: p.gestion.to_path_buf(),
                tool: p.project.to_path_buf(),
                tip: commit.clone(),
                phases: vec!["cargo check --all-targets".to_string()],
                junit: Vec::new(),
                known_failures: None,
                extra,
                overlay: None,
                state: relay_gate::tree::State::from_config(cfg_f.estado.as_ref()).ok()?,
                timeout_s: cfg_f.topes.gate_tope_s,
                test_max_s: cfg_f.topes.pt_test_max_s,
                failures_max: cfg_f.topes.pt_fallos_max,
                clean_junit: false,
                disco: relay_gate::tree::Disco::Maquina,
            };
            let ran = relay_gate::tree::run(&setup, p.git, false).ok()?;
            if ran.run.code != 0 || ran.run.timed_out {
                return None;
            }
            sin_avisos_en_tocados(&ran.run.output, p, main, head).then_some(())
        })
        .flatten()?;
    }
    let globs = cfg
        .tests_glob
        .clone()
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    match relay_gate::borrados::revisar(p.git, p.project, &commit, p.candados_ok, &globs) {
        Ok(relay_gate::borrados::Salida::Pasa(_)) => Some(commit),
        _ => None,
    }
}

/// Whether the compiler printed no warning in a crate the PR touches: a
/// warning elsewhere is main's own debt and never blocks this merge.
fn sin_avisos_en_tocados(output: &str, p: &Previo, main: &str, head: &str) -> bool {
    let diff =
        relay_git::archivos_de_trabajo(p.git, p.project, main, head, None).unwrap_or_default();
    let mut tocados = std::collections::BTreeSet::new();
    for ruta in &diff {
        if let Some(resto) = ruta.strip_prefix("crates/") {
            if let Some((krate, _)) = resto.split_once('/') {
                tocados.insert(krate.to_string());
            }
        }
    }
    if tocados.is_empty() {
        return true;
    }
    let mut en_aviso = false;
    for linea in output.lines() {
        let t = linea.trim_start();
        if t.starts_with("warning:") || t.starts_with("error:") {
            en_aviso = true;
        } else if let Some(ruta) = t.strip_prefix("--> ") {
            let en_crate_tocado = en_aviso
                && ruta
                    .trim()
                    .strip_prefix("crates/")
                    .and_then(|resto| resto.split_once('/'))
                    .is_some_and(|(krate, _)| tocados.contains(krate));
            if en_crate_tocado {
                return false;
            }
            en_aviso = false;
        }
    }
    true
}

/// `None` when the merge may queue; else the reason of the first check
/// that fails. Order: config, the PR's request, the open PR on that head
/// (already merged is no refusal), signatures, preview (manual merge with
/// UI), text conflict, deleted assertions. Without git or the forge it does
/// not refuse: the worker decides.
#[must_use]
pub fn prechequear(p: &Previo) -> Option<Freno> {
    let cfg = match relay_config::proyecto::leer(p.project) {
        Ok(c) => c,
        Err(e) => {
            return Some(Freno::Otro(primera_linea(
                &e.to_string(),
                "rechazado sin detalle",
            )))
        }
    };
    if recibos::pedidos_de_pr(p.root, p.pr).is_empty() {
        return Some(Freno::Otro(format!(
            "PR #{} sin pedido: la línea o el pedido ya no tiene entregas para mergear",
            p.pr
        )));
    }
    let vista = vista(p);
    if vista.as_ref().is_some_and(|(e, _)| e == "MERGED") {
        return None;
    }
    let actual = vista.as_ref().map(|(_, h)| h.clone());
    if let Some((estado, h)) = &vista {
        if estado != "OPEN" || p.head.is_some_and(|x| x != h) {
            let corto = |s: &str| s.chars().take(12).collect::<String>();
            return Some(Freno::Otro(format!(
                "PR #{} no está abierta con el head {} ({estado}, {}): el head fue modificado",
                p.pr,
                p.head.map_or_else(|| "None".to_string(), corto),
                corto(h)
            )));
        }
    }
    let head = p.head.map(str::to_string).or(actual)?;
    let ui = match firma_nativa::ui_de_pr(p.root, p.pr, p.git) {
        Ok(u) => u != Some(false),
        Err(e) => return Some(Freno::Otro(primera_linea(&e, "rechazado sin detalle"))),
    };
    if !p.merge_auto && ui && falta_preview(p.root, p.pr) {
        return Some(Freno::Otro(
            "registra el preview (relay dev_worktree registrar-preview) o --sin-preview antes del merge"
                .to_string(),
        ));
    }
    let main = p.git.correr(p.project, &["rev-parse", MAIN]).ok()?;
    let main = main.trim();
    p.git
        .correr(
            p.project,
            &["cat-file", "-e", &format!("{head}^{{commit}}")],
        )
        .ok()?;
    let mut hechos = hechos_de(p.root, p.pr);
    if let Some(freno) = atraso_y_arbol(p, &cfg, &mut hechos, &head, main) {
        return Some(freno);
    }
    let globs = cfg
        .tests_glob
        .clone()
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    borrados_con_cache(p, &mut hechos, &head, &globs)
}

/// The wait for a missing approval, naming the command that gives it, in the
/// `faltan aprobaciones` wording the queue reads as a signature wait
/// (`relay_gate::cola::falta_firma`).
#[must_use]
pub fn falta_aprobacion(root: &Path, pr: u64, head: &str) -> String {
    format!(
        "faltan aprobaciones para PR #{pr} sobre HEAD {head}; registra con: \
         relay dev_worktree aprobar {} --pr {pr} --sha {head}",
        root.display()
    )
}
