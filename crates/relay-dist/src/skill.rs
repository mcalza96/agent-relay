//! Freshness of the installed skill (RUST-56): compare, decide, announce.
//!
//! A process reading the skill while it installs sees the old tree complete
//! or the new one complete, never a mix: the staged tree publishes through
//! `<skill>.nuevo` with one rename ([`snapshot::publicar`]). The gate
//! children keep running on their snapshot either way.
//!
//! Decisions live here; the Python bridge gathers the git state and performs
//! the effects (fetch, merge, mailbox sends). Building, signing and
//! publishing the binary run here too (`skill.publish_binary`); freshness
//! is what the installed binary declares (`--build-head`), never a file.
//! User-facing strings stay in Spanish, like the Python
//! they replace (PLAN 6.0: daily operation runs in Spanish, the public
//! surface in English); the signing flow added in RUST-FIRMA-ESTABLE speaks
//! English.

use relay_core::resultado_gate::es_resultado_verde;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// Branch the installed skill is expected to sit on.
pub const EXPECTED_BRANCH: &str = "main";

/// Name of the skill, in its frontmatter and its installed folder.
pub const SKILL_NAME: &str = "agent-relay";

/// Name before the rename to [`SKILL_NAME`]. The migration below
/// moves it away; the entry check still accepts a stub that names it.
pub const SKILL_NAME_VIEJA: &str = "scrum-kanban-agents";

/// Installed skill dir under the home dir, for agents that read
/// `.agents/skills`.
pub const SKILL_DIR_REL: &str = ".agents/skills/agent-relay";

/// Installed skill dir under the home dir, for Claude's `.claude/skills`.
pub const SKILL_CLAUDE_DIR_REL: &str = ".claude/skills/agent-relay";

/// Home-relative bases holding one installed skill dir each.
pub(crate) const SKILL_BASES: [&str; 2] = [".agents/skills", ".claude/skills"];

/// Git state gathered by the bridge (one `rev-parse` batch, no decisions).
#[derive(Debug, Clone, Default)]
pub struct Foto {
    /// Current `HEAD` of the installed skill.
    pub head: String,
    /// `refs/remotes/origin/main` after the last fetch.
    pub remoto: String,
    /// Abbreviated current branch (`HEAD` when detached).
    pub rama: String,
    /// `git status --porcelain` came back empty.
    pub limpio: bool,
    /// `rev-list --count head..remoto`.
    pub atras: u64,
    /// `rev-list --count remoto..head`.
    pub adelante: u64,
    /// Local `main`, when it resolves (the invoker may sit on a dev branch).
    pub esperado: Option<String>,
}

/// Why the skill cannot advance (same words as the Python it replaces).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Causa {
    /// Uncommitted or untracked changes in the installed skill.
    CambiosLocales,
    /// The checkout sits on another branch.
    OtraRama(String),
    /// Local and remote histories diverged.
    Divergencia,
    /// The advance itself failed (merge, compile or publish detail).
    NoAvanza(String),
}

impl Causa {
    /// Short cause for the cost row (`bloqueado: <causa>`).
    #[must_use]
    pub fn corta(&self) -> String {
        match self {
            Causa::CambiosLocales => "cambios locales".to_string(),
            Causa::OtraRama(rama) => format!("otra rama {rama}"),
            Causa::Divergencia => "divergencia".to_string(),
            Causa::NoAvanza(detalle) => format!("no se pudo avanzar: {detalle}"),
        }
    }

    /// Full rejection line the bridge prints and mails to the PO.
    #[must_use]
    pub fn mensaje(&self, atras: u64) -> String {
        format!(
            "[bloqueo] skill atrasada en {atras} commits y no se puede avanzar: {}",
            self.corta()
        )
    }
}

/// What the bridge must do with the installed skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do; `recompilar` flags a stale binary on a fresh head.
    AlDia {
        /// The head the binary declares differs from `HEAD` (or it
        /// declares none): recompile in place.
        recompilar: bool,
    },
    /// Advance to the destination the bridge resolves.
    Avanzar,
    /// Reject with a message; the bridge warns the PO once per sha.
    Rechazo(Causa),
    /// Binary mode or an uncomparable checkout: proceed silently.
    Silencio,
}

/// Classifies the gathered state (mirrors `skill_sync.verificar`).
///
/// `marca` is the head the installed binary declares (`--build-head`,
/// `None` for an old binary or after a manual pull): a mismatch on an
/// otherwise current checkout recompiles in place instead of rejecting.
#[must_use]
pub fn decidir(foto: &Foto, marca: Option<&str>) -> Decision {
    if foto.atras == 0 {
        return Decision::AlDia {
            recompilar: marca != Some(foto.head.as_str()),
        };
    }
    if foto.rama != EXPECTED_BRANCH && foto.esperado.as_deref() == Some(foto.remoto.as_str()) {
        return Decision::AlDia { recompilar: false };
    }
    if foto.rama != EXPECTED_BRANCH {
        let rama = if foto.rama == "HEAD" {
            "detached HEAD".to_string()
        } else {
            foto.rama.clone()
        };
        return Decision::Rechazo(Causa::OtraRama(rama));
    }
    if !foto.limpio {
        return Decision::Rechazo(Causa::CambiosLocales);
    }
    if foto.adelante > 0 {
        return Decision::Rechazo(Causa::Divergencia);
    }
    Decision::Avanzar
}

/// Layer-3 notice listing the `.md` files a version bump touches.
///
/// Empty without `.md` changes: a text-less advance wakes nobody.
#[must_use]
pub fn texto_actualizada(sha: &str, mds: &[String]) -> String {
    let resto: Vec<&str> = mds
        .iter()
        .map(String::as_str)
        .filter(|m| *m != "SKILL.md")
        .collect();
    if !resto.is_empty() {
        return format!(
            "[aviso] skill actualizada a {sha}: relee SKILL.md y {}",
            resto.join(", ")
        );
    }
    if mds.iter().any(|m| m == "SKILL.md") {
        return format!("[aviso] skill actualizada a {sha}: relee SKILL.md");
    }
    String::new()
}

/// `.md` files changed between two versions, ordered and deduplicated.
#[must_use]
pub fn md_cambiados(diff: &str) -> Vec<String> {
    let mut vistos = std::collections::BTreeSet::new();
    for linea in diff.lines() {
        let nombre = linea.trim();
        if !nombre.is_empty() && nombre.ends_with(".md") {
            vistos.insert(nombre.to_string());
        }
    }
    vistos.into_iter().collect()
}

/// Whether the gate book carries a green `mergear` verdict for `sha` (P2).
///
/// Only the `mergear` stage counts, and its `resultado` must be green
/// (`ok` or `ok-incremental`, via the shared predicate): an `entrega` row
/// or a direct merge with no row never counts. The former
/// `mergear-total` branch is gone: no production code writes that stage
/// (the gate writes `mergear`, `entrega` or `merge`); only historical
/// rows carry it, and they no longer let a head through here.
#[must_use]
pub fn merge_ok(filas: &[Value], sha: &str) -> bool {
    filas.iter().any(|f| {
        f.get("sha").and_then(Value::as_str) == Some(sha)
            && f.get("etapa").and_then(Value::as_str) == Some("mergear")
            && f.get("resultado")
                .and_then(Value::as_str)
                .is_some_and(es_resultado_verde)
    })
}

/// Where the skill advances (P2): the newest first-parent tree with a green
/// `mergear` verdict, `refs/remotes/origin/main` under `--forzar` or without
/// a source project. `retenida` carries the held sha when main runs ahead.
#[must_use]
pub fn destino(
    head: &str,
    remoto: &str,
    forzar: bool,
    cadena: &[String],
    filas: &[Value],
) -> (String, Option<String>) {
    if forzar || cadena.is_empty() {
        return (remoto.to_string(), None);
    }
    for sha in cadena {
        if merge_ok(filas, sha) {
            let retenida = if sha == remoto {
                None
            } else {
                Some(sha.clone())
            };
            return (sha.clone(), retenida);
        }
    }
    (head.to_string(), Some(head.to_string()))
}

/// Hold notice: main runs ahead without a gate verdict.
#[must_use]
pub fn mensaje_retenida(retenida: &str, remoto: &str) -> String {
    format!(
        "skill retenida en {}: main {} sin veredicto de `mergear`; \
         `relay skill_al_dia --forzar` o el próximo `mergear` la instalan",
        &retenida[..retenida.len().min(12)],
        &remoto[..remoto.len().min(12)],
    )
}

/// A stale binary on a fresh head warns the PO once per head.
#[must_use]
pub fn mensaje_binario_viejo(detalle: &str) -> String {
    let primera = detalle.lines().next().unwrap_or("falló");
    let primera = if primera.trim().is_empty() {
        "falló"
    } else {
        primera.trim()
    };
    format!("binario de la skill viejo: {primera}")
}

/// Lexically resolves `.` and `..` segments (no filesystem access), so a
/// symlink target can be compared with the paths it may name.
fn normalizar(ruta: &Path) -> PathBuf {
    let mut salida = PathBuf::new();
    for componente in ruta.components() {
        match componente {
            Component::CurDir => {}
            Component::ParentDir => {
                salida.pop();
            }
            otro => salida.push(otro.as_os_str()),
        }
    }
    salida
}

/// Whether anything (file, dir or link) sits at `ruta`.
fn existe(ruta: &Path) -> bool {
    std::fs::symlink_metadata(ruta).is_ok()
}

/// Creates `enlace` pointing at `destino`, creating its parent first.
fn crear_enlace(destino: &Path, enlace: &Path) -> Result<(), String> {
    if let Some(padre) = enlace.parent() {
        std::fs::create_dir_all(padre).map_err(|e| format!("{}: {e}", padre.display()))?;
    }
    relay_core::fs::enlazar_dir(destino, enlace).map_err(|e| format!("{}: {e}", enlace.display()))
}

/// Leaves a compat link at the old name in the `.agents` base (`i == 0`)
/// pointing at the new folder, so paths spelled with the old name keep
/// resolving after the move. No compat link in `.claude/skills`: there
/// the skill would be listed twice. A second run finds the link and
/// changes nothing.
fn dejar_enlace_viejo(i: usize, vieja: &Path, nueva: &Path) -> Result<(), String> {
    if i != 0 || existe(vieja) {
        return Ok(());
    }
    crear_enlace(nueva, vieja)
}

/// Repoints `<casa>/.local/bin/relay` at the new folder when its target
/// passes through an old skill folder. Lexical and idempotent: a target
/// already under the new name, a missing entry or a regular file is
/// left alone.
fn repuntar_entrada(casa: &Path, viejas: &[PathBuf], nuevas: &[PathBuf]) -> Result<(), String> {
    let entry = casa.join(".local/bin/relay");
    let destino_enlace = match std::fs::read_link(&entry) {
        Ok(destino) => destino,
        Err(_) => return Ok(()),
    };
    let absoluta = if destino_enlace.is_absolute() {
        destino_enlace
    } else {
        entry.parent().unwrap_or(&entry).join(&destino_enlace)
    };
    let absoluta = normalizar(&absoluta);
    for (vieja, nueva) in viejas.iter().zip(nuevas.iter()) {
        let Ok(resto) = absoluta.strip_prefix(normalizar(vieja)) else {
            continue;
        };
        let destino = nueva.join(resto);
        let tmp = entry.with_extension("relay-tmp");
        let _ = std::fs::remove_file(&tmp);
        relay_core::fs::enlazar(&destino, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &entry).map_err(|e| format!("{}: {e}", entry.display()))?;
        return Ok(());
    }
    Ok(())
}

/// Moves the pre-rename installed skill under `casa` to [`SKILL_NAME`]:
/// each real folder is renamed, a link into another old skill folder is
/// repointed at its new name, and a link elsewhere (a checkout) keeps its
/// target under the new name. After a move the old `.agents` name stays
/// as a link to the new folder (never in `.claude/skills`, where the
/// skill would be listed twice) and `<casa>/.local/bin/relay` is
/// repointed at the new folder when it passed through the old name.
/// When the new folder already exists nothing is touched, so a second
/// run moves nothing and answers empty.
pub fn migrar_instalacion(casa: &Path) -> Result<Vec<PathBuf>, String> {
    let viejas: Vec<PathBuf> = SKILL_BASES
        .iter()
        .map(|base| casa.join(base).join(SKILL_NAME_VIEJA))
        .collect();
    let nuevas: Vec<PathBuf> = SKILL_BASES
        .iter()
        .map(|base| casa.join(base).join(SKILL_NAME))
        .collect();
    let mut movidas = Vec::new();
    for (i, vieja) in viejas.iter().enumerate() {
        let nueva = &nuevas[i];
        let meta = match std::fs::symlink_metadata(vieja) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", vieja.display())),
        };
        if meta.file_type().is_symlink() {
            let destino =
                std::fs::read_link(vieja).map_err(|e| format!("{}: {e}", vieja.display()))?;
            let destino_abs = if destino.is_absolute() {
                destino.clone()
            } else {
                vieja.parent().unwrap_or(vieja).join(&destino)
            };
            let destino_abs = normalizar(&destino_abs);
            let apuntaba = viejas
                .iter()
                .enumerate()
                .find(|(_, v)| normalizar(v) == destino_abs)
                .map(|(j, _)| j);
            if let Some(j) = apuntaba {
                if existe(nueva) {
                    std::fs::remove_file(vieja).map_err(|e| format!("{}: {e}", vieja.display()))?;
                } else {
                    std::fs::remove_file(vieja).map_err(|e| format!("{}: {e}", vieja.display()))?;
                    crear_enlace(&nuevas[j], nueva)?;
                }
                dejar_enlace_viejo(i, vieja, nueva)?;
                movidas.push(nueva.clone());
                continue;
            }
            if destino_abs == normalizar(nueva) {
                // The old link already points at the new folder (someone
                // deleted the folder by hand, leaving it dangling):
                // leave it — it resolves again when the folder reappears.
                // Renaming it would turn it into a link to itself.
                continue;
            }
            if existe(nueva) {
                continue;
            }
            if let Some(padre) = nueva.parent() {
                std::fs::create_dir_all(padre).map_err(|e| format!("{}: {e}", padre.display()))?;
            }
            relay_core::fs::rename(vieja, nueva)
                .map_err(|e| format!("{} -> {}: {e}", vieja.display(), nueva.display()))?;
            dejar_enlace_viejo(i, vieja, nueva)?;
            movidas.push(nueva.clone());
            continue;
        }
        if existe(nueva) {
            continue;
        }
        if let Some(padre) = nueva.parent() {
            std::fs::create_dir_all(padre).map_err(|e| format!("{}: {e}", padre.display()))?;
        }
        relay_core::fs::rename(vieja, nueva)
            .map_err(|e| format!("{} -> {}: {e}", vieja.display(), nueva.display()))?;
        dejar_enlace_viejo(i, vieja, nueva)?;
        movidas.push(nueva.clone());
    }
    repuntar_entrada(casa, &viejas, &nuevas)?;
    Ok(movidas)
}

/// Rewrites the old skill path in the config files `proyecto` carries
/// (loader stubs and Claude/OpenCode settings) to [`SKILL_NAME`]. Only
/// files named `scrum.js`, `relay.js`, `settings.json`, `settings.local.json` or
/// `opencode.json` are touched, skipping `.git`, `target` and
/// `node_modules`; anything else keeps its bytes. Idempotent: a second
/// run rewrites nothing. Returns how many files changed.
pub fn migrar_configs(proyecto: &Path) -> Result<usize, String> {
    const PARES: [(&str, &str); 3] = [
        (
            ".agents/skills/scrum-kanban-agents",
            ".agents/skills/agent-relay",
        ),
        (
            ".claude/skills/scrum-kanban-agents",
            ".claude/skills/agent-relay",
        ),
        ("skills/scrum-kanban-agents", "skills/agent-relay"),
    ];
    let mut total = 0;
    let mut pendientes = vec![proyecto.to_path_buf()];
    while let Some(dir) = pendientes.pop() {
        let Ok(lectura) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in lectura.flatten() {
            let Ok(tipo) = entrada.file_type() else {
                continue;
            };
            if tipo.is_symlink() {
                continue;
            }
            let ruta = entrada.path();
            if tipo.is_dir() {
                let nombre = ruta
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !matches!(nombre.as_str(), ".git" | "target" | "node_modules") {
                    pendientes.push(ruta);
                }
                continue;
            }
            if !tipo.is_file() {
                continue;
            }
            let nombre = ruta
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !matches!(
                nombre.as_str(),
                "scrum.js" | "relay.js" | "settings.json" | "settings.local.json" | "opencode.json"
            ) {
                continue;
            }
            let Ok(texto) = std::fs::read_to_string(&ruta) else {
                continue;
            };
            let mut nuevo = texto.clone();
            for (vieja, nueva) in PARES {
                nuevo = nuevo.replace(vieja, nueva);
            }
            if nuevo != texto {
                relay_core::fs::write_atomic(&ruta, nuevo)
                    .map_err(|e| format!("{}: {e}", ruta.display()))?;
                total += 1;
            }
        }
    }
    Ok(total)
}

/// Reads an optional string field from a bridge payload.
pub(crate) fn texto_de(carga: &Value, clave: &str) -> String {
    carga
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Reads the gathered [`Foto`] from a bridge payload.
fn foto_de(carga: &Value) -> Foto {
    let numero = |clave: &str| carga.get(clave).and_then(Value::as_u64).unwrap_or(0);
    Foto {
        head: texto_de(carga, "head"),
        remoto: texto_de(carga, "remoto"),
        rama: texto_de(carga, "rama"),
        limpio: carga.get("limpio").and_then(Value::as_bool).unwrap_or(true),
        atras: numero("atras"),
        adelante: numero("adelante"),
        esperado: carga
            .get("esperado")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// Serves one `skill.*` bridge call; `Err` is a usage error for the log.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "skill: la carga trae {\"op\": …}".to_string())?;
    match op {
        "skill.decidir" => {
            let foto = foto_de(payload.get("foto").unwrap_or(&Value::Null));
            let marca = payload
                .get("marca")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty());
            let decision = decidir(&foto, marca);
            Ok(match decision {
                Decision::AlDia { recompilar } => {
                    json!({"decision": "al_dia", "recompilar": recompilar})
                }
                Decision::Avanzar => json!({"decision": "avanzar"}),
                Decision::Rechazo(causa) => json!({
                    "decision": "rechazo",
                    "causa": causa.corta(),
                    "mensaje": causa.mensaje(foto.atras),
                }),
                Decision::Silencio => json!({"decision": "silencio"}),
            })
        }
        "skill.destino" => {
            let cadena: Vec<String> = payload
                .get("cadena")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let filas: Vec<Value> = payload
                .get("filas")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let (destino, retenida) = destino(
                &texto_de(payload, "head"),
                &texto_de(payload, "remoto"),
                payload
                    .get("forzar")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                &cadena,
                &filas,
            );
            Ok(json!({
                "destino": destino,
                "retenida": retenida,
                "mensaje": retenida.as_deref().map(|r| mensaje_retenida(r, &texto_de(payload, "remoto"))).unwrap_or_default(),
            }))
        }
        "skill.texto" => {
            let mds: Vec<String> = payload
                .get("mds")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"texto": texto_actualizada(&texto_de(payload, "sha"), &mds)}))
        }
        "skill.mds" => Ok(json!({"mds": md_cambiados(&texto_de(payload, "diff"))})),
        "skill.binario_viejo" => {
            Ok(json!({"mensaje": mensaje_binario_viejo(&texto_de(payload, "detalle"))}))
        }
        "skill.cambio_ajeno" => {
            let cargados: std::collections::HashSet<String> = payload
                .get("cargados")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let tocados: std::collections::HashSet<String> = payload
                .get("diff")
                .and_then(Value::as_str)
                .map(|d| d.lines().map(str::to_string).collect())
                .unwrap_or_default();
            let ok = payload.get("ok").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({"ajeno": ok && cargados.intersection(&tocados).next().is_none()}))
        }
        "skill.snapshot" | "skill.publicar" => super::snapshot::atender(payload),
        "skill.publish_binary" => super::firma::atender(payload),
        "skill.vigentes" => super::entradas::atender(payload),
        _ => Err(format!("skill: op desconocida ({op})")),
    }
}
