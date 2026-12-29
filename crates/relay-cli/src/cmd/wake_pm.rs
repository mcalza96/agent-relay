//! `relay wake --pm` (native): the session registry of the supervisor, from
//! the CLI.
//!
//! Lists the registry, shows one mailbox with its candidate sessions, and
//! adopts, creates or replaces the bound session. The decision is
//! [`decision::plan`]; this module only gathers the store evidence, creates
//! the session through the opencode service and binds it with
//! [`decision::finish`]. A creation that fails during a replacement puts
//! the previous card back: a mailbox never stays at `creating`.
#![forbid(unsafe_code)]

use crate::args::tomar_validado;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use regex::Regex;
use relay_avisos::identidad::{destinatario_de, plain, poner_sucesora, poner_token};
use relay_core::entorno::{Entorno, Sistema};
use relay_engine_servicio::despertar::registrar;
use relay_harness::harness_opencode::{ApiOpencode, CliApi};
use relay_harness::sesion::Opencode;
use relay_harness::sesiones::{self, Error};
use relay_harness::sesiones_decision as decision;
use relay_notify::mailbox::Mailbox;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::inbox_relevada::{comandos, firmas};
use crate::texto_usuario::texto_usuario;

/// Harness whose store proves a session for `--adoptar`.
const ADOPTABLE: &str = "opencode";

const USO: &str =
    "uso: relay wake --pm <inbox> [<buzon> [--adoptar ID | --repo R] [--reemplazar ID]]";

/// Store and service the registry decisions read from.
struct Puerto {
    db: Connection,
    tienda: Opencode,
    api: CliApi,
}

impl Puerto {
    fn abrir() -> Result<Self, String> {
        let tienda = Opencode::del_entorno(&Sistema)
            .ok_or_else(|| "sin HOME para la base de opencode".to_string())?;
        let db = relay_harness::sesion::abrir_lectura(tienda.ruta())
            .map_err(|e| format!("base de opencode ilegible: {e}"))?;
        Ok(Self {
            db,
            tienda,
            api: CliApi::del_sistema(),
        })
    }

    /// Working directory of a live top-level session.
    fn directorio(&self, sid: &str) -> Option<String> {
        self.db
            .query_row(
                "select directory from session_v2 where id = ?1 and parent_id is null \
                 and time_archived is null",
                [sid],
                |f| f.get::<_, Option<String>>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(Option::unwrap_or_default)
    }

    fn existe(&self, sid: &str) -> bool {
        self.directorio(sid).is_some()
    }

    /// Lives in the app checkout that declares this inbox.
    fn elegible(&self, root: &Path, sid: &str) -> bool {
        self.directorio(sid)
            .is_some_and(|d| !d.is_empty() && es_casa(Path::new(&d), root))
    }

    fn ocupada(&mut self, sid: &str) -> bool {
        let Ok(Some(datos)) = self.api.api("session.active", None, None, &[]) else {
            return false;
        };
        match serde_json::from_str::<Value>(&datos) {
            Ok(Value::Object(m)) => m.contains_key(sid),
            Ok(Value::Array(a)) => a.iter().any(|v| v.as_str() == Some(sid)),
            _ => false,
        }
    }

    fn crear(&mut self, sid: &str, titulo: &str, repo: &Path) -> Result<(), String> {
        let datos = json!({
            "id": sid,
            "title": titulo,
            "location": {"directory": repo.to_string_lossy()},
        })
        .to_string();
        let respuesta = self.api.api("session.create", None, Some(&datos), &[])?;
        let nacida = respuesta
            .and_then(|d| serde_json::from_str::<Value>(&d).ok())
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        if nacida == sid {
            Ok(())
        } else {
            Err(format!("OpenCode devolvió un ID inesperado: {nacida}"))
        }
    }

    /// Sessions that read `pm`'s mailbox, newest first; another PM checking
    /// on this mailbox does not count. `solo` asks about one session only.
    fn candidatas(&self, root: &Path, pm: &str, solo: Option<&str>) -> Vec<String> {
        let ids: Vec<String> = match solo {
            Some(s) => vec![s.to_string()],
            None => self
                .db
                .prepare(
                    "select id from session_v2 where parent_id is null and time_archived is null \
                     order by time_created desc limit 500",
                )
                .and_then(|mut st| {
                    st.query_map([], |f| f.get::<_, String>(0))
                        .map(|it| it.filter_map(Result::ok).collect())
                })
                .unwrap_or_default(),
        };
        if ids.is_empty() {
            return Vec::new();
        }
        let Ok(lectura) = Regex::new(&format!(
            r"relay\s+inbox\s+read\s+(\S+)\s+{}(?:$|[^\w.-])",
            regex::escape(pm)
        )) else {
            return Vec::new();
        };
        if solo.is_some_and(|s| !self.existe(s)) {
            return Vec::new();
        }
        let like = format!("%relay inbox read %{pm}%");
        let mut filas =
            relay_harness::reclamo::filas_normalizadas(&self.db, &ids, &like, Some(500));
        filas.sort_by(|a, b| {
            b.creado
                .cmp(&a.creado)
                .then_with(|| b.ordinal.cmp(&a.ordinal))
        });
        filas.truncate(500);
        let real = canon(root);
        let propio = plain(pm);
        let mut identidades: BTreeMap<String, bool> = BTreeMap::new();
        let mut out: Vec<String> = Vec::new();
        for fila in filas {
            let (sid, cwd, data) = (fila.sesion, fila.directorio, fila.data);
            if out.contains(&sid) {
                continue;
            }
            let suya = *identidades
                .entry(sid.clone())
                .or_insert_with(|| self.de_este_buzon(&sid, &propio));
            if !suya {
                continue;
            }
            let cwd = cwd.unwrap_or_default();
            let lee = comandos(&data).iter().any(|cmd| {
                lectura.captures_iter(cmd).any(|c| {
                    let crudo = c[1].trim_matches(['"', '\'']);
                    let expandida = match crudo.strip_prefix("~/") {
                        Some(resto) if let Some(casa) = relay_core::entorno::casa() => {
                            casa.join(resto)
                        }
                        _ => PathBuf::from(crudo),
                    };
                    let ruta = Path::new(&cwd).join(expandida);
                    let nombrada = relay_core::inbox::resolve_inbox(&ruta);
                    canon(&ruta) == real || canon(&nombrada) == real
                })
            });
            if lee {
                out.push(sid);
            }
        }
        out
    }

    /// The session's own addressee and signatures leave room for `pm`.
    fn de_este_buzon(&self, sid: &str, pm: &str) -> bool {
        let Some(ctx) = self.tienda.contexto_reclamo(sid) else {
            return true;
        };
        let primera = ctx
            .primera
            .as_deref()
            .map(texto_usuario)
            .unwrap_or_default();
        let para = destinatario_de(&primera).map(|b| plain(&b));
        match para {
            Some(b) => b == pm,
            None => ctx
                .firmantes
                .iter()
                .flat_map(|f| comandos(f))
                .flat_map(|c| firmas(&c))
                .all(|f| f == pm),
        }
    }
}

fn canon(p: &Path) -> PathBuf {
    relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The app checkout: a git tree (not a worktree) whose declared gestion
/// owns this inbox.
fn es_casa(dir: &Path, root: &Path) -> bool {
    let sistema = Sistema;
    let por_entorno = ["AGENT_RELAY_GESTION", "GESTION"]
        .iter()
        .any(|v| sistema.var(v).is_some_and(|s| !s.trim().is_empty()));
    let declarada = por_entorno || relay_config::leer(dir).is_ok_and(|c| c.gestion.is_some());
    if !declarada {
        return false;
    }
    let inbox = relay_board::ancla_ruta::raiz_gestion(&sistema, dir)
        .ok()
        .map(|g| g.join("inbox").to_string_lossy().into_owned());
    sesiones::is_home(dir.join(".git").is_dir(), inbox.as_deref(), root)
}

fn gestionada(root: &Path, pm: &str) -> bool {
    let gestion = root.parent().unwrap_or(root);
    relay_engine_servicio::wakeup_config::leer_para(Some(gestion))
        .is_ok_and(|cfg| relay_engine_servicio::wakeup_config::gestionada(pm, &cfg))
}

/// Supervisor harness: the role bound to `buzon` (else `po` for the PO
/// mailbox) on the app checkout first, then the gestion's `[roles.dev]`
/// legacy chain. No `pm` role fallback (RETIRO-PMS-CODIGO).
fn propio(
    root: &Path,
    repo: Option<&Path>,
    buzon: &str,
    entrada: Option<&Value>,
) -> Result<String, String> {
    let de_pm = || {
        let cfg = relay_config::leer(repo.as_ref()?).ok()?;
        let general = (buzon == relay_config::po_de(&cfg)).then_some("po");
        relay_config::roles::roles_de_buzon(buzon, &cfg)
            .iter()
            .map(String::as_str)
            .chain(general)
            .find_map(|rol| {
                relay_config::roles::harness(&cfg.roles_vigentes(), rol).map(str::to_string)
            })
    };
    let de_repo = || {
        let cfg = relay_config::leer(repo.as_ref()?).ok()?;
        relay_config::roles::harness(&cfg.roles_vigentes(), "dev").map(str::to_string)
    };
    let de_ficha = || {
        entrada?
            .get("harness")
            .and_then(Value::as_str)
            .filter(|h| sesiones::valid_harness(h))
            .map(str::to_string)
    };
    de_pm()
        .or_else(|| crate::sesiones::propio(root).ok())
        .or_else(de_repo)
        .or_else(de_ficha)
        .ok_or_else(|| "sin harness propio declarado en la config del proyecto".to_string())
}

fn grok_registro_vigente(entrada: &Value) -> bool {
    sesiones::entry_id(entrada)
        .is_some_and(|id| !id.is_empty() && !sesiones::truthy(entrada.get("creating")))
}

fn pm_arranque_grok(ent: &dyn Entorno, gestion: &Path, pm: &str) -> String {
    crate::ancla::ancla_completa(ent, gestion, pm, None)
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("TO: {pm}"))
}

fn lanzar_pm_grok(
    repo: &Path,
    pm: &str,
    sid: &str,
    modelo: Option<&str>,
    gestion: &Path,
    prompt: &str,
    token: &str,
) -> Result<(), String> {
    let skill = relay_core::fs::skill_dir();
    let hook_js = skill.join("adapters/grok/hook.js");
    let dir =
        relay_harness::cli_harness::dir_hooks_grok().ok_or("sin HOME para el guard de grok")?;
    let hook = relay_harness::cli_harness::hook_grok(&hook_js);
    relay_harness::cli_harness::instalar_guard_grok(&dir, &hook)?;
    let mut cmd = relay_harness::cli_harness::comando_grok(
        &relay_harness::fabrica::binario_de("grok"),
        sid,
        pm,
        modelo,
        Some(&repo.to_string_lossy()),
    );
    // IDENTIDAD-AGENTE: el token va delante del binario, junto al buzón.
    cmd.insert(2, format!("{}={token}", relay_core::identidad::VARIABLE));
    cmd.push(prompt.to_string());
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".despertar")).map_err(|e| e.to_string())?;
    let log = inbox.join(".despertar").join(format!("{sid}-alta.log"));
    let pid = relay_harness::despertar_grok::spawn_desacoplado(&cmd, &log, repo)?;
    let pid_path = inbox.join(".despertar").join(format!("{sid}.pid"));
    std::fs::write(pid_path, pid.to_string()).map_err(|e| e.to_string())
}

fn ocupada_grok(inbox: &Path, sid: &str) -> bool {
    relay_harness::despertar_grok::ocupada_por_pid(inbox, sid)
        || relay_harness::despertar_grok::activa_en_store_grok(sid)
}

fn configurar_grok(
    root: &Path,
    pm: &str,
    replace: Option<&str>,
    repo: Option<&Path>,
) -> Result<String, String> {
    let candado = File::options()
        .create(true)
        .append(true)
        .open(root.join(".pm-sessions.lock"))
        .map_err(|e| format!("sin candado del registro: {e}"))?;
    candado
        .lock()
        .map_err(|e| format!("sin candado del registro: {e}"))?;
    let mut registros = sesiones::load(root).map_err(error)?;
    let entrada = registros.get(pm).cloned();
    // IDENTIDAD-AGENTE: mismo token que el resto de los harnesses; el id
    // del proveedor puede cambiar sin perder el buzón.
    let token = entrada
        .as_ref()
        .and_then(|e| e.get(relay_avisos::identidad::CAMPO_TOKEN))
        .and_then(Value::as_str)
        .filter(|t| relay_core::identidad::token_valido(t))
        .map(str::to_string)
        .unwrap_or_else(fresco);
    let mut vinculado = registros.clone();
    if let Some(e) = vinculado.get_mut(pm) {
        poner_token(e, &token);
    }
    if vinculado != registros {
        sesiones::save(root, &vinculado).map_err(error)?;
        registros = vinculado;
    }
    let previous = entrada
        .as_ref()
        .and_then(sesiones::entry_id)
        .map(str::to_string);
    let creating = sesiones::truthy(entrada.as_ref().and_then(|e| e.get("creating")));
    let replaces = entrada
        .as_ref()
        .and_then(|e| e.get("replaces"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let propio = "grok";
    let repo = repo.ok_or_else(|| "crear una sesión requiere --repo".to_string())?;
    let gestion = root.parent().unwrap_or(root);
    let fresh = relay_harness::cli_harness::uuid_sesion();
    let ficha = entrada.as_ref().unwrap_or(&Value::Null);
    let ev = decision::PlanEvidence {
        managed: gestionada(root, pm),
        previous: previous.clone(),
        creating,
        replaces,
        adopt: None,
        replace: replace.map(str::to_string),
        replace_exists: replace.is_some(),
        replace_busy: replace.is_some_and(|r| ocupada_grok(root, r)),
        previous_eligible: !creating && grok_registro_vigente(ficha),
        eligible_readers: Vec::new(),
        taken: false,
        adopt_eligible: false,
        candidates: Vec::new(),
    };
    let modelo = crate::despertar::modelo_del_rol_en(
        gestion,
        relay_core::entorno::agent_relay_dir().as_deref(),
        pm,
        "grok",
    );
    let enlazar = |sid: &str| -> Result<(), String> {
        decision::finish(
            root,
            pm,
            propio,
            sid,
            replace,
            true,
            &relay_engine_base::consumidor::ahora_iso(),
        )
        .map_err(error)?;
        let mut vuelta = sesiones::load(root).map_err(error)?;
        if let Some(e) = vuelta.get_mut(pm) {
            poner_token(e, &token);
            poner_sucesora(e, sid);
        }
        sesiones::save(root, &vuelta).map_err(error)
    };
    match decision::plan(pm, &ev, &fresh) {
        decision::Plan::Keep { sid } => Ok(sid),
        decision::Plan::Refuse(motivo) => Err(motivo),
        decision::Plan::Adopt { .. } => Err("grok no adopta sesiones por ID".to_string()),
        decision::Plan::Stage { sid } => {
            let mut escenario = registros.clone();
            let mut ficha = decision::stage_card(propio, &sid, replace, ev.replaces.as_deref());
            poner_token(&mut ficha, &token);
            poner_sucesora(&mut ficha, &sid);
            escenario.insert(pm.to_string(), ficha);
            sesiones::save(root, &escenario).map_err(error)?;
            let prompt = pm_arranque_grok(&Sistema, gestion, pm);
            let nacida =
                lanzar_pm_grok(repo, pm, &sid, modelo.as_deref(), gestion, &prompt, &token)
                    .and_then(|()| enlazar(&sid));
            if let Err(motivo) = nacida {
                if let (Some(_), Some(vieja)) = (replace, entrada) {
                    if !creating {
                        let mut vuelta = sesiones::load(root).map_err(error)?;
                        vuelta.insert(pm.to_string(), vieja);
                        sesiones::save(root, &vuelta).map_err(error)?;
                    }
                }
                return Err(motivo);
            }
            Ok(sid)
        }
    }
}

pub(crate) fn fresco() -> String {
    let mut bytes = [0u8; 16];
    let leido = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if leido.is_err() {
        let semilla = format!("{}{:?}", std::process::id(), std::time::SystemTime::now());
        for (i, b) in semilla.bytes().enumerate() {
            bytes[i % 16] ^= b;
        }
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("ses_{hex}")
}

fn error(e: Error) -> String {
    match e {
        Error::Rejected(m) => m,
        otro => otro.to_string(),
    }
}

/// Adopts, keeps, creates or replaces the session bound to `pm`; returns
/// the bound id. `repo` is the app checkout (required to create).
fn configurar(
    root: &Path,
    pm: &str,
    adopt: Option<&str>,
    replace: Option<&str>,
    repo: Option<&Path>,
) -> Result<String, String> {
    let _candado = relay_core::fs::lock_path(&root.join(".pm-sessions.lock"))
        .map_err(|e| format!("sin candado del registro: {e}"))?;
    let mut registros = sesiones::load(root).map_err(error)?;
    let entrada = registros.get(pm).cloned();
    // IDENTIDAD-AGENTE: el token sobrevive a `/clear` y a los relevos; se
    // conserva si ya estaba y se acuña una sola vez por buzón.
    let token = entrada
        .as_ref()
        .and_then(|e| e.get(relay_avisos::identidad::CAMPO_TOKEN))
        .and_then(Value::as_str)
        .filter(|t| relay_core::identidad::token_valido(t))
        .map(str::to_string)
        .unwrap_or_else(fresco);
    let mut vinculado = registros.clone();
    if let Some(e) = vinculado.get_mut(pm) {
        poner_token(e, &token);
    }
    if vinculado != registros {
        sesiones::save(root, &vinculado).map_err(error)?;
        registros = vinculado;
    }
    // An adopted session is proven against this store, so its harness is the
    // store's own: never the one of the card it takes over (a card from
    // another harness would refuse every later signature).
    let propio = match adopt {
        Some(_) => ADOPTABLE.to_string(),
        None => propio(root, repo, pm, entrada.as_ref())?,
    };
    if propio == "grok" {
        return configurar_grok(root, pm, replace, repo);
    }
    let mut puerto = Puerto::abrir()?;
    let previous = entrada
        .as_ref()
        .and_then(sesiones::entry_id)
        .map(str::to_string);
    let creating = sesiones::truthy(entrada.as_ref().and_then(|e| e.get("creating")));
    let replaces = entrada
        .as_ref()
        .and_then(|e| e.get("replaces"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let candidatas = puerto.candidatas(root, pm, adopt);
    let elegibles: Vec<String> = candidatas
        .iter()
        .filter(|s| puerto.elegible(root, s))
        .cloned()
        .collect();
    let ev = decision::PlanEvidence {
        managed: gestionada(root, pm),
        previous: previous.clone(),
        creating,
        replaces,
        adopt: adopt.map(str::to_string),
        replace: replace.map(str::to_string),
        replace_exists: replace.is_some_and(|r| puerto.existe(r)),
        replace_busy: replace.is_some_and(|r| puerto.ocupada(r)),
        previous_eligible: !creating
            && previous
                .as_deref()
                .is_some_and(|p| puerto.elegible(root, p)),
        eligible_readers: elegibles.clone(),
        taken: adopt.is_some_and(|a| {
            registros
                .iter()
                .any(|(b, e)| b != pm && sesiones::entry_id(e) == Some(a))
        }),
        adopt_eligible: adopt.is_some_and(|a| elegibles.iter().any(|s| s == a)),
        candidates: candidatas,
    };
    let enlazar = |sid: &str, elegible: bool| -> Result<(), String> {
        decision::finish(
            root,
            pm,
            &propio,
            sid,
            replace,
            elegible,
            &relay_engine_base::consumidor::ahora_iso(),
        )
        .map_err(error)?;
        // La proyección de `finish` reescribe la entrada: el token y el
        // linaje se reponen en el mismo candado para que `/clear` no los pierda.
        let mut vuelta = sesiones::load(root).map_err(error)?;
        if let Some(e) = vuelta.get_mut(pm) {
            poner_token(e, &token);
            poner_sucesora(e, sid);
        }
        sesiones::save(root, &vuelta).map_err(error)?;
        if let Some(viejo) = replace {
            let _ = registrar(
                root,
                pm,
                &format!("relevo {viejo} -> {sid}"),
                relay_core::entorno::epoch_now(),
                0,
            );
        }
        Ok(())
    };
    let titulo = relay_core::identidad::titulo_con_token(pm, &token);
    let misma_ficha = entrada
        .as_ref()
        .and_then(|e| e.get("harness"))
        .and_then(Value::as_str)
        .is_none_or(|h| h == propio);
    match decision::plan(pm, &ev, &fresco()) {
        // Adopting the bound session again repairs a card left with the
        // harness of the session it replaced.
        decision::Plan::Keep { sid } if adopt.is_some() && !misma_ficha => {
            enlazar(&sid, true).map(|()| sid)
        }
        decision::Plan::Keep { sid } => Ok(sid),
        decision::Plan::Refuse(motivo) => Err(motivo),
        decision::Plan::Adopt { sid } => enlazar(&sid, true).map(|()| sid),
        decision::Plan::Stage { sid } => {
            let repo = repo.ok_or_else(|| "crear una sesión requiere --repo".to_string())?;
            let mut escenario = registros.clone();
            let mut ficha = decision::stage_card(&propio, &sid, replace, ev.replaces.as_deref());
            poner_token(&mut ficha, &token);
            poner_sucesora(&mut ficha, &sid);
            escenario.insert(pm.to_string(), ficha);
            sesiones::save(root, &escenario).map_err(error)?;
            let nacida = if puerto.elegible(root, &sid) {
                Ok(())
            } else {
                puerto.crear(&sid, &titulo, repo)
            }
            .and_then(|()| enlazar(&sid, puerto.elegible(root, &sid)));
            if let Err(motivo) = nacida {
                // A failed replacement keeps the mailbox on its old session.
                if let (Some(_), Some(vieja)) = (replace, entrada) {
                    if !creating {
                        let mut vuelta = sesiones::load(root).map_err(error)?;
                        vuelta.insert(pm.to_string(), vieja);
                        sesiones::save(root, &vuelta).map_err(error)?;
                    }
                }
                return Err(motivo);
            }
            Ok(sid)
        }
    }
}

fn vigente(puerto: &Puerto, root: &Path, pm: &str, entrada: &Value) -> bool {
    if gestionada(root, pm) {
        let elegible = sesiones::entry_id(entrada).is_some_and(|id| puerto.elegible(root, id));
        sesiones::current_id(Some(entrada), elegible).is_some()
    } else {
        !puerto.candidatas(root, pm, None).is_empty()
    }
}

fn repo_validado(arg: &str, root: &Path) -> Result<PathBuf, String> {
    let repo = std::path::absolute(arg).unwrap_or_else(|_| PathBuf::from(arg));
    if !repo.join(".git").exists() {
        return Err(format!(
            "{arg}: no es un repo (sin .git); el barrido toma el repo de la app"
        ));
    }
    let repo = canon(&repo);
    if !es_casa(&repo, root) {
        return Err(
            "--repo debe ser el checkout principal de la app, que declara su \
                    gestión en .agent-relay/local.toml y usa el inbox indicado"
                .to_string(),
        );
    }
    Ok(repo)
}

fn ejecutar(args: &[String]) -> Result<(), String> {
    let adoptar = tomar_validado(args, "--adoptar")?;
    let repo_arg = tomar_validado(args, "--repo")?;
    let reemplazar = tomar_validado(args, "--reemplazar")?;
    let mut posicionales = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if matches!(args[i].as_str(), "--adoptar" | "--repo" | "--reemplazar") {
            i += 2;
            continue;
        }
        if args[i].starts_with('-') {
            return Err(USO.to_string());
        }
        posicionales.push(args[i].clone());
        i += 1;
    }
    let (inbox, buzon) = match posicionales.as_slice() {
        [inbox] => (inbox.clone(), None),
        [inbox, buzon] => (inbox.clone(), Some(buzon.clone())),
        _ => return Err(USO.to_string()),
    };
    if adoptar.is_some() && repo_arg.is_some() {
        return Err("--adoptar y --repo se excluyen".to_string());
    }
    let root = relay_core::inbox::require_inbox_arg(Some(&inbox), USO)?;
    let Some(buzon) = buzon else {
        if adoptar.is_some() || repo_arg.is_some() || reemplazar.is_some() {
            return Err("indica el buzón".to_string());
        }
        let puerto = Puerto::abrir()?;
        for (pm, entrada) in sesiones::load(&root).map_err(error)? {
            let id = sesiones::entry_id(&entrada).unwrap_or_default().to_string();
            let estado = if vigente(&puerto, &root, &pm, &entrada) {
                "vigente"
            } else {
                "bloqueado"
            };
            println!("{pm} {id} {estado}");
        }
        return Ok(());
    };
    let pm = plain(&buzon);
    let nombre_valido = pm.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && pm
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !nombre_valido {
        return Err(format!("bad mailbox name {pm:?}"));
    }
    if adoptar.is_none() && repo_arg.is_none() {
        if reemplazar.is_some() {
            return Err("--reemplazar requiere --adoptar o --repo".to_string());
        }
        let entrada = sesiones::load(&root)
            .map_err(error)?
            .get(&pm)
            .cloned()
            .unwrap_or(Value::Null);
        let harness = entrada
            .get("harness")
            .and_then(Value::as_str)
            .unwrap_or("opencode");
        let id = sesiones::entry_id(&entrada).unwrap_or("sin registro");
        if harness == "grok" {
            let estado = if grok_registro_vigente(&entrada) {
                "vigente"
            } else {
                "bloqueado"
            };
            println!("{pm} {id} {estado}");
            return Ok(());
        }
        let puerto = Puerto::abrir()?;
        let estado = if vigente(&puerto, &root, &pm, &entrada) {
            "vigente"
        } else {
            "bloqueado"
        };
        println!("{pm} {id} {estado}");
        if sesiones::entry_id(&entrada).is_none() {
            // A session registered before mailboxes were assigned keeps its
            // role row but is attended by nobody here.
            eprintln!(
                "{pm} has no assigned session: from the session that attends it run \
                 `relay registrar --rol <rol>`"
            );
        }
        for sid in puerto.candidatas(&root, &pm, None) {
            println!("candidata {sid}");
        }
        return Ok(());
    }
    let repo = repo_arg
        .as_deref()
        .map(|r| repo_validado(r, &root))
        .transpose()?;
    let sid = configurar(
        &root,
        &pm,
        adoptar.as_deref(),
        reemplazar.as_deref(),
        repo.as_deref(),
    )?;
    // The pending mail reaches the new session at once.
    let pendiente = Mailbox::new(&root, &pm)
        .and_then(|b| b.messages())
        .is_ok_and(|ms| ms.iter().any(|m| m.unread()));
    if pendiente {
        let _ = crate::despertar::despertar(&root, &pm);
    }
    println!("{pm} {sid}");
    Ok(())
}

/// CLI entry: `args` are what follows `--pm`.
pub fn run(args: &[String]) -> i32 {
    match ejecutar(args) {
        Ok(()) => 0,
        Err(motivo) => {
            eprintln!("error: {motivo}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn propio_prefers_grok_harness_from_app_repo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let gestion = dir.path().join("gestion");
        let inbox = gestion.join("inbox");
        let repo = dir.path().join("app");
        for d in [&gestion, &inbox, &repo] {
            std::fs::create_dir_all(d.join(".agent-relay")).expect("relay dir");
        }
        std::fs::create_dir_all(repo.join(".git")).expect("git");
        std::fs::write(
            repo.join(".agent-relay/proyecto.toml"),
            "[roles.sup-x]\nbuzon = \"PM-x\"\nharness = \"grok\"\nmodelo = \"composer-2.5\"\n",
        )
        .expect("proyecto");
        let harness = propio(&inbox, Some(&repo), "PM-x", None).expect("propio");
        assert_eq!(harness, "grok");
    }

    #[test]
    fn fresh_ids_are_valid_and_distinct() {
        let a = fresco();
        let b = fresco();
        assert!(decision::valid_id(&a), "{a}");
        assert_eq!(a.len(), "ses_".len() + 32);
        assert_ne!(a, b);
    }

    #[test]
    fn missing_flag_values_are_refused() {
        let args = vec![
            "/g/inbox".to_string(),
            "PM-x".to_string(),
            "--repo".to_string(),
        ];
        assert_eq!(
            tomar_validado(&args, "--repo").unwrap_err(),
            "--repo requiere un valor"
        );
    }

    #[test]
    fn adopt_and_repo_exclude_each_other() {
        let args: Vec<String> = ["/g/inbox", "PM-x", "--adoptar", "ses_a", "--repo", "/r"]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            ejecutar(&args).unwrap_err(),
            "--adoptar y --repo se excluyen"
        );
    }

    fn puerto_sintetico(path: &Path) -> Puerto {
        Puerto {
            db: Connection::open(path).expect("db"),
            tienda: Opencode::en(path.to_path_buf()),
            api: CliApi::nuevo(PathBuf::from("opencode")),
        }
    }

    fn tienda_candidatas(con_partes: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).expect("root");
        let path = dir.path().join("opencode.db");
        let db = Connection::open(&path).expect("db");
        db.execute_batch(
            "create table session_v2 (id text primary key, parent_id text, title text, \
             directory text, time_archived integer, time_created integer); \
             create table session_message (id text, session_id text, type text, \
             time_created integer, data text);",
        )
        .expect("tablas");
        if con_partes {
            db.execute_batch(
                "create table session_part (message_id text, session_id text, ordinal integer, \
                 type text, data text, time_created integer, time_updated integer);",
            )
            .expect("partes");
        }
        let cwd = dir.path().to_string_lossy().into_owned();
        let sesion = |id: &str, creado: i64| {
            db.execute(
                "insert into session_v2 values (?1, null, '', ?2, null, ?3)",
                rusqlite::params![id, cwd, creado],
            )
            .expect("sesion");
        };
        let mensaje = |sid: &str, creado: i64, command: String| {
            let data = format!(
                r#"{{"content":[{{"type":"tool","state":{{"input":{{"command":{command:?}}}}}}}]}}"#
            );
            db.execute(
                "insert into session_message values ('m', ?1, 'assistant', ?2, ?3)",
                rusqlite::params![sid, creado, data],
            )
            .expect("mensaje");
        };
        let parte = |sid: &str, creado: i64, command: String| {
            if !con_partes {
                return;
            }
            let data =
                format!(r#"{{"type":"tool","state":{{"input":{{"command":{command:?}}}}}}}"#);
            db.execute(
                "insert into session_part values ('m', ?1, ?2, 'tool', ?3, ?4, ?4)",
                rusqlite::params![sid, creado, data, creado],
            )
            .expect("parte");
        };
        let lee = |buzon: &str| format!("relay inbox read '{}' {buzon}", root.display());
        for (id, creado) in [
            ("ses-vieja", 100),
            ("ses-part", 200),
            ("ses-firmapropia", 300),
            ("ses-firmaotra", 400),
            ("ses-otraruta", 500),
            ("ses-otrobuzon", 600),
        ] {
            sesion(id, creado);
        }
        db.execute(
            "insert into session_v2 values ('ses-archivada', null, '', ?1, 9, 700)",
            [&cwd],
        )
        .expect("archivada");
        parte("ses-archivada", 700, lee("PM-sintetica"));
        mensaje("ses-vieja", 100, lee("PM-sintetica"));
        parte("ses-part", 200, lee("PM-sintetica"));
        parte("ses-firmapropia", 300, lee("PM-sintetica"));
        parte(
            "ses-firmapropia",
            301,
            "relay inbox send /g/inbox --from PM-sintetica".to_string(),
        );
        parte("ses-firmaotra", 400, lee("PM-sintetica"));
        parte(
            "ses-firmaotra",
            401,
            "relay inbox send /g/inbox --from PM-otra".to_string(),
        );
        parte(
            "ses-otraruta",
            500,
            "relay inbox read '/otra/gestion/inbox' PM-sintetica".to_string(),
        );
        parte("ses-otrobuzon", 600, lee("PM-otra"));
        (dir, root, path)
    }

    #[test]
    fn candidatas_lee_las_dos_formas_con_el_mismo_criterio() {
        let (_dir, root, path) = tienda_candidatas(true);
        let puerto = puerto_sintetico(&path);
        assert_eq!(
            puerto.candidatas(&root, "PM-sintetica", None),
            vec![
                "ses-firmapropia".to_string(),
                "ses-part".to_string(),
                "ses-vieja".to_string(),
            ]
        );
        assert_eq!(
            puerto.candidatas(&root, "PM-sintetica", Some("ses-part")),
            vec!["ses-part".to_string()]
        );
        assert!(puerto
            .candidatas(&root, "PM-sintetica", Some("ses-archivada"))
            .is_empty());
    }

    #[test]
    fn candidatas_sin_session_part_usa_la_forma_antigua() {
        let (_dir, root, path) = tienda_candidatas(false);
        let puerto = puerto_sintetico(&path);
        assert_eq!(
            puerto.candidatas(&root, "PM-sintetica", None),
            vec!["ses-vieja".to_string()]
        );
    }

    #[test]
    fn firma_en_session_part_como_otro_buzon_no_es_de_este_buzon() {
        let (_dir, _root, path) = tienda_candidatas(true);
        let puerto = puerto_sintetico(&path);
        assert!(!puerto.de_este_buzon("ses-firmaotra", "PM-sintetica"));
        assert!(puerto.de_este_buzon("ses-firmapropia", "PM-sintetica"));
    }

    #[test]
    fn replace_without_mode_is_refused() {
        let dir = std::env::temp_dir().join(format!("wake-pm-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".relay")).expect("mailbox marker");
        let args: Vec<String> = [dir.to_str().expect("utf8"), "PM-x", "--reemplazar", "ses_a"]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            ejecutar(&args).unwrap_err(),
            "--reemplazar requiere --adoptar o --repo"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
