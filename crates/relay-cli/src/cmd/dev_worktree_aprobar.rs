//! `relay dev_worktree aprobar <root> --pr N --sha SHA [--nota T]
//! [--candados-ok MOTIVO] [--sin-preview] [--completo]`: the signature is
//! native. `--candados-ok` is the owner's: it needs a decision or typed
//! authorization that cites it.

use crate::args::{flag_present, flag_validado, posicional};
use relay_config::roles;
use relay_engine::aprobar::{aprobar, Aprobacion};
use relay_engine::avisos_real::config_de;
use relay_engine::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_engine::firmante::{adapters, dir_adapters, Firmante, SistemaReal};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use std::path::{Path, PathBuf};

fn falla(e: &str) -> i32 {
    eprintln!(
        "error: {e}\nNo retires manualmente la entrega. Usa el inbox registrado y \
         conserva el error completo (sin ocultarlo con tail)."
    );
    2
}

/// `args` start at `aprobar`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(&args[1..], &["--pr", "--sha", "--nota", "--candados-ok"]);
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree aprobar <root> --pr N --sha SHA");
        return 2;
    };
    let root = match relay_config::raiz_buzon(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => return falla(&e),
    };
    match ejecutar(args, &root) {
        Ok(fila) => {
            if flag_present(args, "--completo") {
                println!("{fila}");
            } else {
                println!("{}", crate::dev_worktree::resumir(fila, Path::new(&root)));
            }
            0
        }
        Err(e) => falla(&e),
    }
}

fn ejecutar(args: &[String], root: &Path) -> Result<serde_json::Value, String> {
    // Every flag with a value goes through the validated primitive, so a
    // present-but-valueless flag is an error here — before anything is
    // stamped, signed or registered — instead of looking like absent.
    let pr = flag_validado(args, "--pr")?
        .and_then(|p| p.parse::<u64>().ok())
        .ok_or("--pr debe ser entero positivo")?;
    let sha = flag_validado(args, "--sha")?.ok_or("--sha es obligatorio")?;
    let candados = flag_validado(args, "--candados-ok")?;
    let nota = flag_validado(args, "--nota")?;
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    if let Some(motivo) = candados.filter(|m| !m.trim().is_empty()) {
        exigir_decision_dueno(&Exigencia {
            buzon,
            accion: "candados-ok",
            motivo,
            root,
            base: root,
            tipo: Some("candados-ok"),
            ticket: None,
        })?;
    }
    let repo = crate::raiz::raiz_repo().ok_or(crate::raiz::ROOT_NOT_FOUND)?;
    let lista = adapters(&dir_adapters(&repo));
    let propio = roles::harness(&config_de(&repo).roles_vigentes(), "dev")
        .unwrap_or_default()
        .to_string();
    let firmante = Firmante {
        root,
        adapters: &lista,
        propio: &propio,
        sistema: &SistemaReal,
    };
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    aprobar(&Aprobacion {
        root,
        pr,
        sha,
        nota,
        candados_ok: candados,
        sin_preview: flag_present(args, "--sin-preview"),
        buzon,
        firmante: &firmante,
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    })
}
