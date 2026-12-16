//! `relay dev_worktree linea abrir|podar-remotas|sincronizar` (RUST-66 paso 2, A2):
//! `retener|soltar` and `aprobar` (`dev_worktree_aprobar.rs`) are native. Same argv as
//! the retired `scripts/cli/dev_worktree.py`: `linea <op> <root> [--linea N] [--completo]`.
//! Every action is native since PY-RESIDUO-WORKTREE deleted the Python CLI.

use crate::args::flag;
use relay_core::ids::PedidoId;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::{lineas_remotas, lineas_sync};
use serde_json::{Map, Value};
use std::path::Path;

/// Native ops of `dev_worktree linea`.
pub(crate) const NATIVAS: &[&str] = &["abrir", "descartar", "podar-remotas", "sincronizar"];

/// Trailer of every `dev_worktree` usage/root error: the delivery is never
/// retired by hand; the registered inbox and the full error are kept.
pub(crate) const AVISO_NO_RETIRAR: &str = "No retires manualmente la entrega. Usa el inbox registrado y conserva el error completo (sin ocultarlo con tail).";

/// Native top-level actions (they take `<root> --pedido ID`).
const ACCIONES: &[&str] = &["retener", "soltar"];

/// Keys the Python CLI keeps in its short summary (`resumir`).
const CLAVES: &[&str] = &[
    "id",
    "status",
    "linea",
    "pr",
    "pr_head",
    "head",
    "commit",
    "sha",
    "integrado",
    "main",
    "branch",
    "project",
    "directory",
    "cwd",
    "gate_pedido",
    "merge_auto",
    "motivo",
    "causa",
    "aviso",
    "avisos",
    "despliegue",
    "preview",
    "preview_current",
    "accion",
    "url",
    "estado_portada",
    "log",
    "reporte",
    "firma",
    "por",
    "harness",
    "sesion",
    "fecha",
    "nota",
    "sin_rojo",
    "candados_ok",
    "retoque",
    "manual",
    "verified",
    "detenido",
    "puerto",
    "borradas",
    "conservadas",
    "ramas_conservadas",
    "rama-rescatada",
];

/// Dropped in this order while the summary exceeds 2 KB.
const PRESCINDIBLES: &[&str] = &[
    "preview",
    "despliegue",
    "nota",
    "firma",
    "aviso",
    "avisos",
    "motivo",
    "reporte",
    "log",
    "estado_portada",
    "url",
    "accion",
    "preview_current",
    "candados_ok",
    "sin_rojo",
    "fecha",
    "harness",
    "sesion",
    "por",
    "cwd",
    "directory",
    "project",
    "branch",
    "main",
];

/// True when `relay dev_worktree <args>` is served here.
pub fn is_native(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("linea") => args.get(1).is_some_and(|op| NATIVAS.contains(&op.as_str())),
        Some(
            "aprobar" | "registrar-pr" | "registrar-preview" | "integrar" | "revisar" | "mergear"
            | "retocar" | "entregar" | "cerrar",
        ) => true,
        Some("descartar") => true,
        Some("reubicar" | "cerrar_tras_merge" | "fusionar" | "migrar-descartes") => true,
        Some("retirar_ticket" | "retirar_restos") => true,
        Some(a) => ACCIONES.contains(&a),
        None => false,
    }
}

fn solo(v: &Value, claves: &[&str]) -> Value {
    Value::Object(
        claves
            .iter()
            .filter_map(|k| {
                v.get(*k)
                    .filter(|x| !x.is_null())
                    .map(|x| (k.to_string(), x.clone()))
            })
            .collect(),
    )
}

/// The short summary of the Python CLI: known keys only, nested previews
/// trimmed, receipt path, `estado`/`head` aliases, strings capped at 400
/// chars and the whole capped at 2 KB.
pub(crate) fn resumir(valor: Value, root: &Path) -> Value {
    let m = match valor {
        Value::Array(xs) => {
            return Value::Array(xs.into_iter().map(|x| resumir(x, root)).collect())
        }
        Value::Object(m) => m,
        otro => return otro,
    };
    let mut corto: Map<String, Value> = CLAVES
        .iter()
        .filter_map(|k| {
            m.get(*k)
                .filter(|v| !v.is_null())
                .map(|v| (k.to_string(), v.clone()))
        })
        .collect();
    if let Some(d) = corto.get("despliegue").filter(|d| d.is_object()) {
        let estado = d
            .get("estado")
            .cloned()
            .unwrap_or_else(|| "desconocido".into());
        corto.insert("despliegue".into(), estado);
    }
    for (k, sub) in [
        ("preview", &["pid", "puerto", "port", "sha", "cwd"][..]),
        (
            "merge_auto",
            &["estado", "motivo", "aviso", "accion", "codigo"][..],
        ),
    ] {
        if let Some(v) = corto.get(k).filter(|v| v.is_object()) {
            let recorte = solo(v, sub);
            corto.insert(k.into(), recorte);
        }
    }
    if let Some(id) = corto
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        // The display path through the single receipt-path constructor: the
        // same live path as before, no `.lanzar` literal left in the reader.
        if let Ok(pid) = PedidoId::nuevo(id) {
            let ruta = recibo_escritor::ruta_recibo(root, &pid);
            corto.insert("recibo".into(), Value::String(ruta.display().to_string()));
        }
    }
    for (alias, de) in [("estado", "status"), ("head", "pr_head")] {
        if !corto.contains_key(alias) {
            if let Some(v) = corto.get(de).cloned() {
                corto.insert(alias.into(), v);
            }
        }
    }
    for v in corto.values_mut() {
        if let Value::String(s) = v {
            if s.chars().count() > 400 {
                *s = format!("{}...", s.chars().take(397).collect::<String>());
            }
        }
    }
    while Value::Object(corto.clone()).to_string().len() > 2048 {
        match PRESCINDIBLES.iter().find(|k| corto.contains_key(**k)) {
            Some(k) => {
                corto.remove(*k);
            }
            None => break,
        }
    }
    Value::Object(corto)
}

fn posicionales(args: &[String], desde: usize) -> Vec<&String> {
    args.iter()
        .enumerate()
        .skip(desde)
        .filter(|(i, a)| {
            !a.starts_with("--")
                && !matches!(args[i - 1].as_str(), "--linea" | "--pedido" | "--motivo")
        })
        .map(|(_, a)| a)
        .collect()
}

/// COMPROMISO-RETENIDO: `retener`/`soltar` are progress of the ticket's
/// open commitments: the stored retention fact follows the receipt and the
/// quiet clock restarts at this moment, so the next drain pass sees no
/// transition to re-stamp. Fail-open: the receipt write already landed.
fn marcar_retenido(root: &Path, pedido: &str, motivo: Option<&str>) {
    let ticket = pedido.split("--").next().unwrap_or("");
    if ticket.is_empty() {
        return;
    }
    let objeto = format!("ticket:{ticket}");
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(root)) else {
        return;
    };
    let Ok(abiertas) = relay_log::compromiso::abiertas_objeto(&base, &objeto) else {
        return;
    };
    if abiertas.is_empty() {
        return;
    }
    let maximo: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))
        .unwrap_or(0);
    let ahora = relay_core::fmt_cuando(relay_core::entorno::epoch_now() as i64);
    for e in abiertas {
        let mut hechos = relay_avisos::siguiente::hechos_de(&e);
        hechos.retenido = motivo.map(str::to_string);
        let Ok(json) = serde_json::to_string(&hechos) else {
            continue;
        };
        let _ = relay_log::compromiso::fijar_hechos(&base, &e, &json);
        let _ = relay_log::compromiso::avanzar(
            &base,
            &e,
            maximo,
            &ahora,
            relay_log::compromiso::PLAZO_SECS,
        );
    }
}

pub fn run(args: &[String]) -> i32 {
    let accion = args.first().map_or("", String::as_str);
    if accion == "aprobar" {
        return crate::dev_worktree_aprobar::run(args);
    }
    if accion == "registrar-pr" {
        return crate::dev_worktree_registrar::run(args);
    }
    if accion == "registrar-preview" {
        return crate::dev_worktree_preview::run(args);
    }
    if accion == "mergear" {
        return crate::dev_worktree_mergear::run(args);
    }
    if accion == "retocar" {
        return crate::dev_worktree_retocar::run(args);
    }
    if accion == "entregar" {
        return crate::dev_worktree_entregar::run(args);
    }
    if accion == "descartar" {
        return crate::dev_worktree_descartar::run(args);
    }
    if accion == "migrar-descartes" {
        return crate::dev_worktree_migrar_descartes::run(args);
    }
    if accion == "reubicar" {
        return crate::dev_worktree_reubicar::run(args);
    }
    if accion == "retirar_ticket" || accion == "retirar_restos" {
        return crate::dev_worktree_retirar_ticket::run(args);
    }
    if accion == "fusionar" {
        return crate::dev_worktree_fusionar::run(args);
    }
    if accion == "cerrar_tras_merge" {
        return crate::dev_worktree_tras_merge::run(args);
    }
    if accion == "revisar" {
        return crate::dev_worktree_revisar::run(args);
    }
    if accion == "integrar" {
        return crate::dev_worktree_integrar::run(args);
    }
    if accion == "cerrar" {
        // RUST-ENTREGAR-NATIVO: malformed `cerrar` answers the native `uso:`
        // too, so `cargo test -p relay-cli` stays hermetic (no Python bridge,
        // no session needed for a usage error).
        return crate::dev_worktree_cerrar::run(args);
    }
    let (op, desde) = if accion == "linea" {
        (args.get(1).map_or("", String::as_str), 2)
    } else {
        (accion, 1)
    };
    let Some(root) = posicionales(args, desde).into_iter().next() else {
        eprintln!("uso: relay dev_worktree {accion} <root> ...");
        return 2;
    };
    let buzon = match relay_core::inbox::require_inbox(Path::new(root.as_str())) {
        Ok(buzon) => buzon,
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            return 2;
        }
    };
    let root: &Path = &buzon;
    let linea = flag(args, "--linea");
    let pedido = flag(args, "--pedido");
    let resultado = match op {
        "abrir" => {
            crate::dev_worktree_abrir::run(root, linea, flag(args, "--pm"), flag(args, "--repo"))
        }
        "podar-remotas" => lineas_remotas::podar_remotas(root, linea),
        "descartar" if accion == "linea" => match (linea, flag(args, "--motivo")) {
            (Some(nombre), Some(motivo)) => {
                crate::dev_worktree_descartar_linea::descartar(root, nombre, motivo)
            }
            (None, _) => Err("linea descartar requiere --linea".to_string()),
            (_, None) => Err("linea descartar exige --motivo no vacío".to_string()),
        },
        "sincronizar" => match linea {
            Some(nombre) => lineas_sync::sincronizar_linea(root, nombre, false),
            None => Err("linea sincronizar requiere --linea".to_string()),
        },
        _ => match (pedido, op, flag(args, "--motivo")) {
            (None, _, _) => Err(format!("{op} requiere --pedido")),
            (Some(_), "retener", None) => Err("retener requiere --motivo".to_string()),
            (Some(id), "retener", Some(motivo)) => {
                let mut cambio = Cambio::default();
                cambio
                    .datos
                    .insert("retenido".into(), Value::String(motivo.into()));
                let valor = recibo_escritor::actualizar(root, id, &cambio, "relay-cli");
                valor.inspect(|_valor| {
                    marcar_retenido(root, id, Some(motivo));
                })
            }
            (Some(id), op, _) => {
                let cambio = Cambio {
                    quitar: vec!["retenido".into()],
                    ..Cambio::default()
                };
                let valor = recibo_escritor::actualizar(root, id, &cambio, "relay-cli");
                valor.inspect(|_valor| {
                    if op == "soltar" {
                        marcar_retenido(root, id, None);
                    }
                })
            }
        },
    };
    match resultado {
        Ok(valor) => {
            if args.iter().any(|a| a == "--completo") {
                println!("{valor}");
            } else {
                println!("{}", resumir(valor, root));
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_native, resumir};
    use serde_json::json;
    use std::path::Path;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn the_native_actions_are_known() {
        assert!(is_native(&v(&["entregar", "/g/inbox"])));
        assert!(is_native(&v(&["entregar", "/g/inbox", "--pedido", "p"])));
        assert!(is_native(&v(&["linea", "podar-remotas", "/g/inbox"])));
        assert!(is_native(&v(&[
            "linea",
            "sincronizar",
            "/g/inbox",
            "--linea",
            "x"
        ])));
        assert!(is_native(&v(&["linea", "abrir", "/g/inbox"])));
        assert!(is_native(&v(&["linea", "descartar", "/g/inbox"])));
        assert!(is_native(&v(&["descartar", "/g/inbox"])));
        assert!(is_native(&v(&["descartar", "/g/inbox", "--detener"])));
        assert!(is_native(&v(&["reubicar", "/g/inbox", "--pedido", "X"])));
        assert!(is_native(&v(&["registrar-pr", "/g/inbox"])));
        assert!(is_native(&v(&[
            "retener", "/g/inbox", "--pedido", "p", "--motivo", "m"
        ])));
        assert!(is_native(&v(&["soltar", "/g/inbox", "--pedido", "p"])));
        assert!(is_native(&v(&["aprobar", "/g/inbox", "--pr", "7"])));
        assert!(is_native(&v(&["integrar", "/g/inbox", "--pedido", "p"])));
        assert!(is_native(&v(&["retocar", "/g/inbox", "--pedido", "p"])));
        assert!(is_native(&v(&["mergear", "/g/inbox", "--pr", "7"])));
    }

    /// Was `test_salida_corta` («PO mergear»): the queued merge reads short;
    /// like the Python summary, only the known `gate_pedido` survives.
    #[test]
    fn the_queued_merge_summary_keeps_the_gate() {
        let corto = resumir(
            json!({"estado": "merge-encolado", "gate_pedido": "G-1"}),
            Path::new("/g/inbox"),
        );
        assert_eq!(corto, json!({"gate_pedido": "G-1"}));
    }

    /// MERGE-MOTIVO-PERDIDO: a rejecting precheck keeps its literal motive
    /// in the short `merge_auto` summary.
    #[test]
    fn the_rejected_merge_summary_keeps_the_motive() {
        let corto = resumir(
            json!({"merge_auto": {"estado": "merge-rechazado", "motivo": "test-types rule 2 (D-334): rename"}}),
            Path::new("/g/inbox"),
        );
        assert_eq!(
            corto["merge_auto"],
            json!({"estado": "merge-rechazado", "motivo": "test-types rule 2 (D-334): rename"})
        );
    }

    #[test]
    fn the_summary_keeps_known_keys_and_adds_aliases() {
        let largo = "x".repeat(500);
        let corto = resumir(
            json!({"id": "p1", "status": "ok", "pr_head": "abc", "ruido": 1, "nota": largo,
                   "pr": null, "preview": {"pid": 3, "otro": 1}, "despliegue": {"estado": "vivo"}}),
            Path::new("/g/inbox"),
        );
        assert_eq!(corto["estado"], "ok");
        assert_eq!(corto["head"], "abc");
        assert_eq!(
            corto["recibo"],
            Path::new("/g/inbox")
                .join(".lanzar")
                .join("p1.delivery")
                .display()
                .to_string()
        );
        assert_eq!(corto["preview"], json!({"pid": 3}));
        assert_eq!(corto["despliegue"], "vivo");
        assert!(corto.get("ruido").is_none() && corto.get("pr").is_none());
        assert_eq!(corto["nota"].as_str().map(|s| s.chars().count()), Some(400));
    }

    #[test]
    fn the_summary_drops_optional_keys_past_two_kilobytes() {
        let texto = "y".repeat(390);
        let corto = resumir(
            json!({"id": "p", "nota": texto, "firma": texto, "aviso": texto, "motivo": texto,
                   "reporte": texto, "log": texto, "url": texto}),
            Path::new("/r"),
        );
        assert!(corto.to_string().len() <= 2048);
        assert!(corto.get("nota").is_none() && corto.get("url").is_some());
    }
}
