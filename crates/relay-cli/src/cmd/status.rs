//! `relay status` (RUST-70-STATUS): the board as a native command.
//!
//! `marcar|reactivar|alta|depende|reasignar|revisar|migrar|sincronizar|sin-retroceso`
//! with the Python flags.
//! readers that stay alive (`reportado`, `tiene_fila`, `hay_status`,
//! `ticket_de_pedido`, `lane`, `filas_derivadas`, `alta`).
//!
//! Writes are atomic per row ([`relay_board::escribir`]); they never commit
//! the gestion (Python `commitear` has no native port: the caller commits,
//! like the `entregar` flow does). `sin-retroceso` derives once with this
//! binary: a single implementation cannot drift from itself, so without two
//! code trees the verdict is `ok` over the compared tickets.
//!
//! `PR closed` needs the forge and stays `false` here, like the Python
//! without a forge port: receipts, `Cierra:` trailers and `origin/main`
//! decide. The clock comes from `relay-core::Sistema` only for stamps.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use relay_board::{filas, reunir};
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_engine::vida;
use relay_engine::vida_lecturas;
use relay_git::Git as _;
use serde_json::Value;

pub(crate) fn uso() -> i32 {
    eprintln!(
        "uso: relay status <marcar|reactivar|alta|depende|reasignar|revisar|migrar|sincronizar|sin-retroceso> RAIZ ..."
    );
    2
}

/// Gestion of `raiz`: the dir itself when it carries the board, else the
/// declared one (`SCRUM_GESTION`, `GESTION` or the project config's
/// `gestion`, as `relay_config::gestion_declarada` resolves it), else the dir itself.
pub(crate) fn gestion_raiz(raiz: &str) -> PathBuf {
    let base = PathBuf::from(raiz);
    if base.join("inbox").is_dir() || !filas::tableros(&base, "STATUS.md").is_empty() {
        return base;
    }
    relay_config::gestion_declarada(&base)
}

/// `ahora` stamps: `RELAY_AHORA` (tests) or the system clock, `store.FMT` shape.
pub(crate) fn sellos() -> (String, String) {
    if let Some(fijo) = Sistema.var("RELAY_AHORA").filter(|s| !s.trim().is_empty()) {
        let f = fijo.trim().to_string();
        return (f.clone(), f.get(..10).unwrap_or(&f).to_string());
    }
    let iso = Sistema.ahora().as_str().to_string();
    let actualizado = iso
        .get(..16)
        .map_or(iso.clone(), |m| format!("{} +0000", m.replace('T', " ")));
    let hoy = iso.get(..10).unwrap_or(&iso).to_string();
    (actualizado, hoy)
}

/// Current instant in RFC 3339 (`Sistema`), for event timestamps.
pub(crate) fn ahora_iso() -> String {
    Sistema.ahora().as_str().to_string()
}

/// Latest hand decisions of the gestion (`ticket.decidido` events in
/// `inbox/.relay/eventos.db`); empty while the gestion has no base yet.
pub(crate) fn cargar_decisiones(
    gestion: &Path,
) -> std::collections::BTreeMap<String, reunir::Decision> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&gestion.join("inbox")))
    else {
        return std::collections::BTreeMap::new();
    };
    relay_log::latest_ticket_decisions(&base)
        .unwrap_or_default()
        .into_iter()
        .map(|(ticket, d)| {
            (
                ticket,
                reunir::Decision {
                    estado: d.state,
                    nota: d.note,
                    fecha: d.ts,
                },
            )
        })
        .collect()
}

/// Ancestors of `origin/main` in one read, with short-sha prefix match.
struct Main {
    repo: String,
    conjunto: Option<BTreeSet<String>>,
}

impl Main {
    fn is_on_main(&self, sha: &str) -> bool {
        if !relay_rules::trailer::sha_valido(sha) {
            return false;
        }
        if let Some(c) = &self.conjunto {
            if sha.len() < 40 {
                let bajo = sha.to_lowercase();
                return c.iter().filter(|s| s.starts_with(&bajo)).count() == 1;
            }
            return c.contains(&sha.to_lowercase());
        }
        relay_git::en_main(&relay_git::GitCli, Path::new(&self.repo), sha)
    }
}

fn main_de(repo: &str) -> Main {
    let conjunto = relay_git::GitCli
        .correr(Path::new(repo), &["rev-list", "origin/main"])
        .ok()
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| relay_rules::trailer::sha_valido(l))
                .map(|l| l.to_lowercase())
                .collect()
        });
    Main {
        repo: repo.to_string(),
        conjunto,
    }
}

fn fusion_vacia(repo: &str, sha: &str) -> bool {
    relay_rules::trailer::sha_valido(sha)
        && relay_engine::cierre_main::fusion_vacia(&relay_git::GitCli, Path::new(repo), sha)
}

/// `Cierra:` tickets in `origin/main` of the app repo (local, no fetch).
fn trailers_de(gestion: &Path) -> BTreeSet<String> {
    let casa =
        relay_core::entorno::agent_relay_dir().unwrap_or_else(|| PathBuf::from(".agent-relay"));
    let Some(repo) = relay_config::repo_de_registro(gestion, &casa) else {
        return BTreeSet::new();
    };
    let log = relay_git::GitCli
        .correr(Path::new(&repo), &["log", "origin/main", "--format=%x00%B"])
        .unwrap_or_default();
    relay_rules::trailer::tickets_con_cierra(&log)
}

/// Gather the board once: rows, receipts with `en_main`, launch liveness.
pub(crate) fn tablero_de(gestion: &Path) -> reunir::Tablero {
    let inbox = gestion.join("inbox");
    let filas = filas::filas(gestion, None, "STATUS.md");
    let crudos = reunir::leer_recibos(&inbox);
    let lanzamientos = reunir::leer_lanzamientos(&inbox);
    let en_log: BTreeSet<String> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let procesados: BTreeSet<String> =
        std::fs::read_to_string(inbox.join(".lanzar").join(".aviso-dev"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
    let por_id: BTreeMap<&str, &Value> = lanzamientos
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(|id| (id, e)))
        .collect();
    // Liveness per launch id, observed through the same sources as `vida`.
    let mut vivos = BTreeSet::new();
    for e in &lanzamientos {
        let Some(pid) = e.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let entry = por_id.get(pid).copied().unwrap_or(e);
        let recibo = crudos.get(pid);
        let en_cola = vida_lecturas::en_cola(&inbox, Some(pid), None);
        let en_puerta = vida_lecturas::en_gate(gestion, Some(pid), None);
        let en_log_aqui = en_log.contains(pid);
        let procesado = procesados.clone();
        let sin_cola: Option<vida::Estado> = None;
        let o = vida::Observado {
            recibo,
            en_cola: &|| en_cola,
            lanzado: &|| en_log_aqui,
            en_gate: &|| en_puerta,
            procesado: &|s: &str| procesado.contains(s),
            firmado: &|_: &Value| false,
            corriendo: &|| None,
            nacio_muerta: &|| false,
        };
        let _ = sin_cola;
        let (estado, observado) = vida::estado(entry, &o);
        if vida::vida(estado, observado).cuenta(false) {
            vivos.insert(pid.to_string());
        }
    }
    // One `rev-list` per project repo, shared by every receipt.
    let mut mains: BTreeMap<String, Main> = BTreeMap::new();
    let mut en_main_de = |project: &str, sha: &str| -> bool {
        if project.is_empty() || !Path::new(project).join(".git").exists() {
            return false;
        }
        let m = mains
            .entry(project.to_string())
            .or_insert_with(|| main_de(project));
        m.is_on_main(sha) || fusion_vacia(project, sha)
    };
    let mut recibos = BTreeMap::new();
    for (id, datos) in crudos {
        let estado = datos.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let cerrado_final = matches!(estado, "closed");
        let project = datos.get("project").and_then(|v| v.as_str()).unwrap_or("");
        let mut en_main = cerrado_final;
        if !en_main {
            for clave in ["commit", "integrado"] {
                if let Some(sha) = datos.get(clave).and_then(|v| v.as_str()) {
                    if en_main_de(project, sha) {
                        en_main = true;
                        break;
                    }
                }
            }
        }
        if let Some(ticket) = reunir::ticket_de_datos(&id, &datos) {
            recibos.insert(
                id.clone(),
                reunir::Recibo {
                    id,
                    ticket,
                    datos,
                    en_main,
                },
            );
        }
    }
    reunir::Tablero {
        filas,
        decisiones: cargar_decisiones(gestion),
        recibos,
        lanzamientos,
        vivos,
        trailers: trailers_de(gestion),
    }
}

/// `(ruta, ticket, celdas, derivado, motivo)` stale rows, with parts counted.
pub(crate) fn diferencias(
    gestion: &Path,
    tablero: &reunir::Tablero,
) -> Vec<(PathBuf, String, Vec<String>, String, String)> {
    reunir::diferencias(tablero, &|t| relay_board::partes::partes(gestion, t).len())
}

pub(crate) fn cmd_revisar(gestion: &Path) -> i32 {
    let flags = filas::revisar(gestion);
    if flags.is_empty() {
        println!("ok");
        return 0;
    }
    for f in flags {
        println!("FLAG {f}");
    }
    1
}

pub(crate) fn cmd_migrar(gestion: &Path) -> i32 {
    let tablero = tablero_de(gestion);
    let diff = diferencias(gestion, &tablero);
    if diff.is_empty() {
        println!("ok");
        return 0;
    }
    for (ruta, ticket, celdas, derivado, motivo) in diff {
        println!(
            "{}",
            reunir::linea_migrar(&ruta, &ticket, &celdas, &derivado, &motivo)
        );
    }
    0
}

/// `0` on success, `1` on flagged rows, `2` on misuse.
pub fn run(args: &[String]) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        return uso();
    };
    if args.iter().skip(1).any(|a| a == "--help" || a == "-h") {
        return uso();
    }
    // Args past `sub RAIZ`, empty when absent: each writer prints its own usage.
    let resto = |desde: usize| args.get(desde..).unwrap_or(&[]);
    match sub {
        "revisar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            cmd_revisar(&gestion_raiz(raiz))
        }
        "migrar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            cmd_migrar(&gestion_raiz(raiz))
        }
        "sincronizar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_sincronizar(&gestion_raiz(raiz))
        }
        "marcar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_marcar(&gestion_raiz(raiz), resto(2))
        }
        "reactivar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_reactivar(&gestion_raiz(raiz), resto(2))
        }
        "alta" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            let mut resto = Vec::new();
            if let Some(t) = args.get(2) {
                resto.push(t.clone());
            }
            resto.extend(args.get(3..).unwrap_or(&[]).to_vec());
            crate::status_escrituras::cmd_alta(&gestion_raiz(raiz), &resto)
        }
        "depende" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_depende(&gestion_raiz(raiz), resto(2))
        }
        "reasignar" => {
            let raiz = args.get(1).map(String::as_str).unwrap_or(".");
            crate::status_escrituras::cmd_reasignar(&gestion_raiz(raiz), resto(2))
        }
        "sin-retroceso" => crate::status_escrituras::cmd_sin_retroceso(args),
        _ => uso(),
    }
}
