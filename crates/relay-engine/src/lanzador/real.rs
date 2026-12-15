//! The launch's real effects (RUST-91A-LANZADOR L3): the `Mundo` the
//! launcher runs with outside tests. Each method is one of
//! `launch._launch_entry`'s side effects, delegated to the module that
//! already ports it.

use super::comprobar::{skill, Reales};
use super::lanzar::{FallaCli, Mundo};
use super::prompt::{armar, Contexto};
use super::tick::qdir;
use crate::consumidor::ahora_iso;
use relay_git::arbol::Git;
use relay_harness::arrancar::{arrancar, LIMITE_CLI};
use relay_harness::lanzar_opencode::{Arranque, Lanzar};
use relay_harness::sesion::Opencode;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Minutes a harness stays paused after a quota refusal (`cuota_reanudar`).
pub const CUOTA_REANUDAR_MIN: u64 = 60;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The `relay` argv a dev or PM types: `python3 <pyz>` for a project that
/// ships the zipapp, else the installed skill's native `bin/relay`
/// (`scripts/relay.py` no longer exists).
#[must_use]
pub fn relay_para(project: &Path) -> String {
    if let Some(pyz) = super::comprobar::pyz(project) {
        return format!(
            "python3 {}",
            relay_gate::runner::citar(&pyz.to_string_lossy())
        );
    }
    relay_gate::runner::citar(&skill().join("bin/relay").to_string_lossy())
}

/// Child environment of a dev session: the thread caps of this machine at
/// the declared `[dev_limits]` (or the computed default) under the
/// project's `[entorno_dev]` (declared keys win per variable), under what
/// the launcher already set (same rule as the seeded `.cargo/config.toml`),
/// with the non-interactive session editor pinned: a headless dev must
/// never hang on an editor. The gate never goes through here, so its
/// config and priority stay as they are.
#[must_use]
pub fn dev_child_env(project: &Path) -> BTreeMap<String, String> {
    relay_config::proyecto::dev_launch_env_en(
        project,
        relay_core::dev_limits::machine_cores(),
        super::cupo_maquina::tope(),
    )
}

/// Child environment of a dev session: the declared map under what the
/// launcher already set (same rule as the seeded `.cargo/config.toml`),
/// with the non-interactive session editor pinned: a headless dev must
/// never hang on an editor.
#[must_use]
pub fn entorno_hijo(declarado: BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut entorno: Vec<(String, String)> = declarado
        .into_iter()
        .filter(|(k, _)| std::env::var(k).ok().filter(|v| !v.is_empty()).is_none())
        .collect();
    relay_core::entorno::pin_no_editor(&mut entorno);
    entorno
}

pub(crate) fn cita(partes: &[&str]) -> String {
    partes
        .iter()
        .map(|p| relay_gate::runner::citar(p))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The real world of one launch.
pub struct Real<'a, G: Git> {
    pub root: &'a Path,
    /// `relay` binary for notices and the dev watcher.
    pub relay: Option<&'a Path>,
    pub git: &'a G,
    pub adapter: &'a dyn Lanzar,
    pub harness: &'a str,
    /// CLI of the harness (`opencode`, `claude`).
    pub binario: &'a str,
    pub modelo: Option<&'a str>,
    pub opencode: Option<Opencode>,
    pub corriendo: &'a dyn Fn(&Value) -> Option<bool>,
}

impl<G: Git> Real<'_, G> {
    fn ruta(entry: &Value) -> PathBuf {
        PathBuf::from(s(entry, "_path"))
    }

    /// Spawns `relay lanzar vigia` detached from the launcher; a reaper
    /// thread waits for it so it never lingers as a zombie.
    fn vigilar(&self, entry: &Value, sid: &str, pid: u32, salida: &Path) {
        let Some(relay) = self.relay else { return };
        let mut mando = Command::new(relay);
        mando
            .args(["lanzar", "vigia"])
            .arg(self.root)
            .args([
                "--sid",
                sid,
                "--pid",
                &pid.to_string(),
                "--harness",
                self.harness,
            ])
            .args(["--ticket", s(entry, "ticket"), "--pm", s(entry, "pm")])
            .arg("--salida")
            .arg(salida)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        relay_core::dev_limits::detach(&mut mando);
        let _ = relay_core::proceso::soltar(&mut mando);
    }
}

impl<G: Git> Mundo for Real<'_, G> {
    fn preparar(&mut self, entry: &Value) -> Result<Value, String> {
        let mut pedido = entry.clone();
        let extra = super::rama_pr::reusar(self.root, entry);
        if let (Some(p), Some(e)) = (
            pedido.as_object_mut(),
            extra.as_ref().and_then(Value::as_object),
        ) {
            p.extend(e.clone());
        }
        let c = Reales {
            root: self.root,
            git: self.git,
        };
        let mut marca = super::preparar::preparar(
            self.git,
            &c,
            self.root,
            Path::new(s(entry, "project")),
            &pedido,
        )?;
        if let (Some(m), Some(e)) = (
            marca.as_object_mut(),
            extra.as_ref().and_then(Value::as_object),
        ) {
            for (k, v) in e {
                m.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        Ok(marca)
    }

    fn escribir(&mut self, entry: &Value) -> Result<(), String> {
        let _candado = relay_request::lineas_descarte::candado_lanzar(self.root)?;
        super::reserva::escribir(self.root, &Self::ruta(entry), entry, &ahora_iso()).map(|_| ())
    }

    fn arrancar(&mut self, entry: &Value, prompt: &str) -> Result<String, FallaCli> {
        let a = Arranque {
            binario: self.binario,
            titulo: s(entry, "title"),
            perfil: entry.get("perfil").and_then(Value::as_str),
            expected: entry.get("expected").and_then(Value::as_str),
            buzon: &format!("dev-{}", s(entry, "ticket")),
            modelo: self.modelo,
        };
        let cmd = self.adapter.comando(&a).map_err(FallaCli::Otra)?;
        let salida = qdir(self.root).join(format!("{}.out", s(entry, "id")));
        // TARGET-COMPARTIDO: the thread caps plus the project's
        // `[entorno_dev]` reach the dev child; what the user already set on
        // the launcher wins (same rule as the seeded `.cargo/config.toml`).
        let proyecto = Path::new(s(entry, "project"));
        let entorno = entorno_hijo(dev_child_env(proyecto));
        let adapter = self.adapter;
        match arrancar(
            &cmd,
            prompt,
            Path::new(s(entry, "directory")),
            &salida,
            &entorno,
            &|l| adapter.sesion_de_linea(l),
            LIMITE_CLI,
        ) {
            Ok((sid, pid)) => {
                self.vigilar(entry, &sid, pid, &salida);
                Ok(sid)
            }
            Err(f) if adapter.cuota_agotada(&f.salida) => {
                let ahora = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                Err(FallaCli::Cuota {
                    harness: self.harness.to_string(),
                    reanudar: Some(relay_gate::delivery::iso_utc(
                        ahora + CUOTA_REANUDAR_MIN * 60,
                    )),
                })
            }
            Err(f) => Err(FallaCli::Otra(if f.salida.is_empty() {
                format!("el CLI terminó sin sessionID (código {:?})", f.codigo)
            } else {
                f.salida
            })),
        }
    }

    fn sesion_recuperada(&mut self, entry: &Value) -> Option<String> {
        self.opencode
            .as_ref()?
            .sesion_por_titulo(s(entry, "title"))
            .ok()
            .flatten()
    }

    fn registrar(&mut self, entry: &Value, sid: &str) -> Result<(), String> {
        super::registrar::registrar(self.root, entry, sid, self.harness, &ahora_iso())
    }

    fn registrada(&mut self, id: &str) -> Option<String> {
        super::cuota::registros(self.root)
            .into_iter()
            .find(|e| s(e, "id") == id)
            .and_then(|e| e.get("session")?.as_str().map(str::to_string))
    }

    fn mover(&mut self, entry: &mut Value, sufijo: &str) -> Result<(), String> {
        let origen = Self::ruta(entry);
        let base = origen.to_string_lossy();
        let raiz = base.trim_end_matches(".claim").trim_end_matches(".json");
        let destino = if sufijo == ".json" {
            format!("{raiz}.json")
        } else {
            format!("{raiz}.json{sufijo}")
        };
        // The move is a transition, not a rename: the single writer lands
        // the destination row + file (the row suffix moves with it), then
        // the claim compat file is retired. A table-served entry may have
        // no origin file at all.
        let destino_ruta = PathBuf::from(&destino);
        super::reserva::escribir(self.root, &destino_ruta, entry, &ahora_iso())?;
        if origen != destino_ruta {
            let _ = std::fs::remove_file(&origen);
        }
        if let Some(m) = entry.as_object_mut() {
            m.insert("_path".into(), json!(destino));
        }
        Ok(())
    }

    fn pausar_harness(&mut self, harness: &str, reanudar: Option<&str>) {
        let _ = super::pausa::atender(
            self.root,
            self.relay,
            harness,
            reanudar.unwrap_or(""),
            self.corriendo,
        );
    }

    fn avisar(&mut self, entry: &Value, msg: &str) {
        super::aviso::avisar(self.root, self.relay, entry, msg);
    }

    fn omitir_tick(&mut self, motivo: &str) {
        println!("{}", super::tick::omitido(self.root, motivo));
    }

    fn prompt(&mut self, entry: &Value) -> String {
        let (root, project, id, ticket, pm) = (
            self.root.to_string_lossy().to_string(),
            s(entry, "project"),
            s(entry, "id"),
            s(entry, "ticket"),
            s(entry, "pm"),
        );
        let relay = relay_para(Path::new(if project.is_empty() {
            root.as_str()
        } else {
            project
        }));
        let helper = format!("{relay} dev_worktree");
        let cerrar = format!(
            "{relay} dev_worktree {}",
            cita(&[
                "cerrar",
                &self
                    .root
                    .canonicalize()
                    .unwrap_or_else(|_| self.root.into())
                    .to_string_lossy(),
                "--pedido",
                id,
                "--sin-merge",
                "--reporte",
                "<ruta-del-reporte>"
            ])
        );
        let solo = crate::proyeccion::status::lane(Path::new(s(entry, "gestion")), ticket)
            .as_deref()
            == Some(crate::proyeccion::status::SOLO_LECTURA);
        let mapa_cfg = if project.is_empty() {
            None
        } else {
            relay_config::proyecto::leer(Path::new(project))
                .ok()
                .and_then(|c| c.mapa)
        };
        let titulo = match s(entry, "title") {
            "" => ticket,
            t => t,
        };
        let (mapa, medicion) =
            super::mapa::generar(mapa_cfg.as_ref(), titulo, s(entry, "directory"), project);
        super::mapa::registrar(self.root, &medicion);
        // MAPA-AREA-EN-ENCARGO: el encargo trae el mapa del área que cita
        // el ticket (orient por objetivo citado, fail-open con motivo).
        let (area, medicion_area) =
            super::mapa::generar_area(s(entry, "_prompt_text"), s(entry, "directory"));
        super::mapa::registrar_area(self.root, &medicion_area);
        // LANZAR-TRAE-DEVOLUCION: todo lanzamiento del ticket trae las
        // devoluciones vigentes (también sin `--retry`): la devolución
        // pertenece al ticket, no a la forma de lanzarlo. Lo ya integrado no
        // vuelve a aparecer (`previas` filtra por el corte de `Mergeada`).
        let propias = super::devolucion::previas(self.root, ticket, Some(id));
        let vistas: Vec<super::prompt::Devolucion<'_>> = propias
            .iter()
            .map(|d| super::prompt::Devolucion {
                pedido: &d.pedido,
                por: &d.por,
                causa: &d.causa,
                fecha: &d.fecha,
                motivo: &d.motivo,
                sha: &d.sha,
            })
            .collect();
        // The ticket's points travel with the prompt, already extracted:
        // the dev fills one `## Criterios` row per point (`delivery_check`
        // refuses a missing row naming the point).
        let puntos = {
            let gestion = s(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::delivery_check::puntos_para_prompt(Path::new(gestion), ticket)
            }
        };
        armar(
            s(entry, "_prompt_text"),
            &Contexto {
                id,
                ticket,
                pm,
                root: &root,
                project,
                gestion: s(entry, "gestion"),
                directorio: s(entry, "directory"),
                rama: s(entry, "branch"),
                base: s(entry, "base"),
                helper: &helper,
                mapa: mapa.as_deref(),
                area: area.as_deref(),
                puntos: puntos.as_deref(),
                solo_lectura: solo.then_some(cerrar.as_str()),
                devoluciones: &vistas,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{dev_child_env, entorno_hijo};
    use std::collections::BTreeMap;
    /// Without a project zipapp the dev and PM commands name the skill's
    /// native binary: `scripts/relay.py` is gone.
    #[test]
    fn relay_for_a_project_without_zipapp_is_the_native_binary() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let relay = super::relay_para(dir.path());
        assert!(relay.trim_matches('\'').ends_with("/bin/relay"), "{relay}");
        assert!(!relay.contains("python"), "{relay}");
        Ok(())
    }

    #[test]
    fn the_dev_child_pins_a_non_interactive_editor() {
        // A unique launcher-side variable passes through; the pinned
        // editor wins over both the launcher and the declared project env.
        let declarado = BTreeMap::from([
            ("RELAY_TEST_ENTORNO_HIJO_X".to_string(), "1".to_string()),
            ("GIT_EDITOR".to_string(), "vi".to_string()),
        ]);
        let entorno = entorno_hijo(declarado);
        let git_editor = entorno
            .iter()
            .filter(|(k, _)| k == "GIT_EDITOR")
            .collect::<Vec<_>>();
        assert_eq!(
            git_editor,
            [("GIT_EDITOR".to_string(), "true".to_string())]
                .iter()
                .collect::<Vec<_>>()
        );
        assert!(entorno.contains(&("RELAY_TEST_ENTORNO_HIJO_X".to_string(), "1".to_string())));
        for (k, v) in relay_core::entorno::SESSION_NO_EDITOR {
            assert!(
                entorno.contains(&(k.to_string(), v.to_string())),
                "dev child pins {k}={v}"
            );
        }
    }

    #[test]
    fn the_dev_child_without_limits_gets_the_computed_caps() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let env = dev_child_env(dir.path());
        let n = relay_core::dev_limits::dev_threads(super::super::cupo_maquina::tope());
        for (k, v) in relay_core::dev_limits::thread_env(n) {
            assert_eq!(env.get(&k), Some(&v), "{k}");
        }
        Ok(())
    }

    #[test]
    fn declared_limits_rule_and_declared_keys_win_per_variable() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir_all(dir.path().join(".agent-relay"))?;
        std::fs::write(
            dir.path().join(".agent-relay/proyecto.toml"),
            "[dev_limits]\nthreads = 9\n[entorno_dev]\nCARGO_BUILD_JOBS = \"5\"\n",
        )?;
        let env = dev_child_env(dir.path());
        assert_eq!(env.get("RAYON_NUM_THREADS").map(String::as_str), Some("9"));
        assert_eq!(env.get("OMP_NUM_THREADS").map(String::as_str), Some("9"));
        assert_eq!(env.get("MAKEFLAGS").map(String::as_str), Some("-j9"));
        assert_eq!(env.get("UV_THREADPOOL_SIZE").map(String::as_str), Some("9"));
        assert_eq!(
            env.get("CARGO_BUILD_JOBS").map(String::as_str),
            Some("5"),
            "a declared key wins over the cap"
        );
        Ok(())
    }
}
