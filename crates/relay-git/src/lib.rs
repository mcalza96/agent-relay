//! Typed git operations over the `git` CLI (D4).
//!
//! Parity with `scripts/gate/merge_row.py` is direct on purpose: the
//! Python port under test shells out the same way. No gix/git2 here.
#![forbid(unsafe_code)]

pub mod ancestro;
pub mod arbol;
pub mod fusion;
pub mod github;
pub mod memo;
pub mod worktree;

pub use ancestro::{
    ancestro, ancestro_cli, ancestro_verified, archivos_de_trabajo, base_de_trabajo, contar_rango,
    en_main, padres, punta_a_salvo, MAIN_REF,
};
pub use arbol::{arbol_fusion, Git, GitCli};
pub use fusion::{
    empujar, es_fallo_credenciales, fusion, fusion_mecanica, fusion_temporal, mensaje_fusion,
    misma_fusion, traer_main, union_de_elementos, Mecanica, Regla, VistaPr, FETCH_SIN_CREDENCIALES,
};
pub use github::pulls::{abiertas, crear, identidad, PullIdentity, PullResumida};
pub use github::{es_repositorio, es_sha40, estado_pr, nombre_origen, retirar_pr, GhCli, PrState};
pub use memo::{ruta_memo, MemoGit, MEMO_NOMBRE};

/// What can fail in this library (`thiserror`, no `anyhow`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The `git` CLI failed or its output did not parse.
    #[error("git {args}: {detalle}")]
    Git {
        /// Arguments as passed after `git -C <repo>`.
        args: String,
        /// Stderr (trimmed) or the parse problem.
        detalle: String,
    },
    /// The merge of `head` onto `main` has text conflicts: nothing was touched.
    #[error("conflicto al fusionar {head} sobre {main}")]
    Conflicto {
        /// Base that was read.
        main: String,
        /// PR head that was tried.
        head: String,
    },
    /// The push was rejected because main moved underneath: rebuild the chain.
    #[error("main avanzo mientras se probaba {fusion}")]
    MainAvanzo {
        /// The tested fusion that could not be pushed.
        fusion: String,
    },
    /// Invalid id (newtypes from `relay-core`).
    #[error("id: {0}")]
    Id(#[from] relay_core::ids::ErrorId),
    /// The `gh` CLI failed or its output did not parse.
    #[error("gh {args}: {detalle}")]
    Forja {
        /// Arguments as passed to `gh` (without the repo).
        args: String,
        /// Stderr (trimmed) or the parse problem.
        detalle: String,
    },
    /// A bridge payload value has an unexpected type.
    #[error("payload: {0}")]
    Payload(String),
}
