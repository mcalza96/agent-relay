//! The launch's real effects (RUST-91A-LANZADOR L3): the `Mundo` the
//! launcher runs with outside tests. Each method is one of
//! `launch._launch_entry`'s side effects, delegated to the module that
//! already ports it.

use super::comprobar::{skill, Reales};
use super::lanzar::{FallaCli, Mundo};
use super::prompt::{armar, Contexto};
use super::tick::qdir;
use crate::consumidor::ahora_iso;
use relay_core::json::texto;
use relay_git::arbol::Git;
use relay_harness::arrancar::{arrancar_con, LIMITE_CLI};
use relay_harness::lanzar_opencode::{Arranque, Lanzar};
use relay_harness::sesion::Opencode;
use relay_harness::superficie::{comando, Hospedar, Superficie};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Minutes a harness stays paused after a quota refusal (`cuota_reanudar`).
pub const CUOTA_REANUDAR_MIN: u64 = 60;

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

/// Declared dev environment with the thread caps filled in: the caps of
/// this machine at the declared `[dev_limits]` (or the computed default)
/// under the project's `[entorno_dev]` (declared keys win per variable).
/// This is the `declarado` map for `super::entorno_dev`, which then applies
/// the harness allowlist (launcher values win per key, credentials and
/// foreign model keys never pass). The gate never goes through here, so its
/// config and priority stay as they are.
#[must_use]
pub fn dev_child_env(project: &Path) -> BTreeMap<String, String> {
    relay_config::proyecto::dev_launch_env_en(
        project,
        relay_core::dev_limits::machine_cores(),
        super::cupo_maquina::tope(),
    )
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
    /// Optional surface hosting the dev process (ORCA-ADAPTER): it only
    /// shows the tab; the harness keeps identity, life and stop.
    pub superficie: Option<&'a dyn Superficie>,
    /// The dev process `arrancar` started, recorded by `registrar`.
    pub dev: Option<u32>,
}

impl<G: Git> Real<'_, G> {
    fn ruta(entry: &Value) -> PathBuf {
        PathBuf::from(texto(entry, "_path"))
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
            .args([
                "--ticket",
                texto(entry, "ticket"),
                "--pedido",
                texto(entry, "id"),
                "--pm",
                texto(entry, "pm"),
            ])
            .arg("--salida")
            .arg(salida)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        relay_core::proceso::detach(&mut mando);
        let _ = relay_core::proceso::soltar(&mut mando);
    }

    /// Starts the dev inside a surface tab instead of as this process's
    /// child. The tab gets the harness argv plus its environment on the
    /// command line (the surface daemon inherits nothing); identity still
    /// comes from the harness: its argv when it fixes an id, else its store
    /// by the request title. No watcher: there is no child pid to watch, and
    /// the harness store keeps answering whether the session lives.
    fn arrancar_en_superficie(
        &mut self,
        sup: &dyn Superficie,
        entry: &Value,
        prompt: &str,
        cmd: &[String],
        entorno: &[(String, String)],
        salida: &Path,
    ) -> Result<String, FallaCli> {
        let titulo = format!("dev {}", texto(entry, "ticket"));
        // The tab inherits nothing from the launcher: the whole dev env goes
        // on the command line, plus the mailbox the guard adapters read.
        let mut entorno = entorno.to_vec();
        if !entorno.iter().any(|(k, _)| k == "AGENT_RELAY_BUZON") {
            entorno.push((
                "AGENT_RELAY_BUZON".to_string(),
                format!("dev-{}", texto(entry, "ticket")),
            ));
        }
        // The receipt's readers expect the launch output files even when the
        // tab, not this process, owns the agent's output.
        let _ = std::fs::File::create(salida);
        let _ = std::fs::File::create(relay_core::logs_dev::ruta_err(salida));
        sup.crear(&Hospedar {
            directorio: Path::new(texto(entry, "directory")),
            titulo: &titulo,
            comando: &comando(&entorno, cmd, prompt),
        })
        .map_err(FallaCli::Otra)?;
        if let Some(sid) = self.adapter.sesion_del_comando(cmd) {
            return Ok(sid);
        }
        let Some(o) = self.opencode.as_ref() else {
            return Err(FallaCli::Otra(format!(
                "{titulo}: la superficie no expone el id de sesión y {} no lo fija en su argv",
                self.harness
            )));
        };
        let inicio = std::time::Instant::now();
        while inicio.elapsed() < LIMITE_CLI {
            match o.sesion_por_titulo(texto(entry, "title")) {
                Ok(Some(sid)) => return Ok(sid),
                Err(e) => return Err(FallaCli::Otra(e)),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            }
        }
        Err(FallaCli::Otra(format!(
            "{titulo}: sin sesión en la tienda de {} tras {}s",
            self.harness,
            LIMITE_CLI.as_secs()
        )))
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
            Path::new(texto(entry, "project")),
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
        let _candado = relay_request::candado::candado_lanzar(self.root)?;
        super::reserva::escribir(self.root, &Self::ruta(entry), entry, &ahora_iso()).map(|_| ())
    }

    fn arrancar(&mut self, entry: &Value, prompt: &str) -> Result<String, FallaCli> {
        let a = Arranque {
            binario: self.binario,
            titulo: texto(entry, "title"),
            perfil: entry.get("perfil").and_then(Value::as_str),
            expected: entry.get("expected").and_then(Value::as_str),
            buzon: &format!("dev-{}", texto(entry, "ticket")),
            modelo: self.modelo,
            directorio: entry.get("directory").and_then(Value::as_str),
        };
        let cmd = self.adapter.comando(&a).map_err(FallaCli::Otra)?;
        let salida = relay_core::logs_dev::ruta_out(&qdir(self.root), texto(entry, "id"));
        // TARGET-COMPARTIDO + DEV-SIN-CREDENCIALES + DEV-RECURSOS-ACOTADOS:
        // the thread caps plus the project's `[entorno_dev]` reach the dev
        // child through the explicit allowlist of the harness's
        // `adapter.toml`; launcher credentials never do (known limit:
        // `~/.ssh` stays visible, no real sandbox).
        let proyecto = Path::new(texto(entry, "project"));
        let mut entorno =
            super::entorno_dev::entorno_dev_para(self.harness, self.relay, dev_child_env(proyecto));
        if let Ok(config) = relay_config::leer(proyecto) {
            let (recursos, avisos) = relay_config::proyecto::cache_env(&config);
            for aviso in avisos {
                eprintln!("[aviso] {aviso}");
            }
            super::entorno_dev::con_recursos(&mut entorno, recursos);
            let worktree = Path::new(texto(entry, "directory"));
            if let Some(tmp) = crate::recursos::dev_tmpdir(&config, worktree) {
                super::entorno_dev::con_recursos(
                    &mut entorno,
                    BTreeMap::from([("TMPDIR".to_string(), tmp.to_string_lossy().into_owned())]),
                );
            }
        }
        if let Some(sup) = self.superficie {
            return self.arrancar_en_superficie(sup, entry, prompt, &cmd, &entorno, &salida);
        }
        let adapter = self.adapter;
        let conocida = adapter.sesion_del_comando(&cmd);
        match arrancar_con(
            &cmd,
            prompt,
            Path::new(texto(entry, "directory")),
            &salida,
            &entorno,
            &|l| adapter.sesion_de_linea(l),
            conocida.as_deref(),
            LIMITE_CLI,
        ) {
            Ok((sid, pid)) => {
                self.dev = Some(pid);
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
            .sesion_por_titulo(texto(entry, "title"))
            .ok()
            .flatten()
    }

    fn registrar(&mut self, entry: &Value, sid: &str) -> Result<(), String> {
        super::registrar::registrar(self.root, entry, sid, self.harness, self.dev, &ahora_iso())
    }

    fn registrada(&mut self, id: &str) -> Option<String> {
        relay_log::launches_at(self.root)
            .into_iter()
            .find(|e| texto(e, "id") == id)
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
            texto(entry, "project"),
            texto(entry, "id"),
            texto(entry, "ticket"),
            texto(entry, "pm"),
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
        let solo = crate::proyeccion::status::lane(Path::new(texto(entry, "gestion")), ticket)
            .as_deref()
            == Some(crate::proyeccion::status::SOLO_LECTURA);
        let mapa_cfg = if project.is_empty() {
            None
        } else {
            relay_config::proyecto::leer(Path::new(project))
                .ok()
                .and_then(|c| c.mapa)
        };
        let titulo = match texto(entry, "title") {
            "" => ticket,
            t => t,
        };
        let (mapa, medicion) = super::mapa::generar(
            mapa_cfg.as_ref(),
            titulo,
            texto(entry, "directory"),
            project,
        );
        super::mapa::registrar(self.root, &medicion);
        // MAPA-AREA-EN-ENCARGO: el encargo trae el mapa del área que cita
        // el ticket (orient por objetivo citado, fail-open con motivo).
        let (area, medicion_area) =
            super::mapa::generar_area(texto(entry, "_prompt_text"), texto(entry, "directory"));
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
            let gestion = texto(entry, "gestion");
            if ticket.is_empty() || gestion.is_empty() {
                None
            } else {
                crate::delivery_check::puntos_para_prompt(Path::new(gestion), ticket)
            }
        };
        armar(
            texto(entry, "_prompt_text"),
            &Contexto {
                id,
                ticket,
                pm,
                root: &root,
                project,
                gestion: texto(entry, "gestion"),
                directorio: texto(entry, "directory"),
                rama: texto(entry, "branch"),
                base: texto(entry, "base"),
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
    use super::dev_child_env;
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
    fn the_dev_child_without_limits_gets_the_computed_caps() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let env = dev_child_env(dir.path());
        let n = relay_core::dev_limits::dev_threads(super::super::cupo_maquina::tope());
        for (k, v) in relay_core::dev_limits::thread_env(n) {
            assert_eq!(env.get(&k), Some(&v), "{k}");
        }
        Ok(())
    }

    /// ORCA-ADAPTER: under a surface the tab hosts the harness process, the
    /// command carries the dev environment (the surface daemon inherits
    /// nothing) and the session id still comes from the harness store.
    #[test]
    fn la_superficie_hospeda_el_dev_y_la_sesion_sale_del_harness() -> std::io::Result<()> {
        use super::Real;
        use crate::lanzador::lanzar::Mundo;
        use relay_harness::sesion::Opencode;
        use relay_harness::superficie::{Hospedar, Pestana, Superficie};
        use serde_json::{json, Value};
        use std::cell::RefCell;

        #[derive(Default)]
        struct Falsa {
            creados: RefCell<Vec<(std::path::PathBuf, String, String)>>,
        }
        impl Superficie for Falsa {
            fn nombre(&self) -> &'static str {
                "falsa"
            }
            fn crear(&self, h: &Hospedar<'_>) -> Result<(), String> {
                self.creados.borrow_mut().push((
                    h.directorio.to_path_buf(),
                    h.titulo.to_string(),
                    h.comando.to_string(),
                ));
                Ok(())
            }
            fn pestanas(&self) -> Result<Vec<Pestana>, String> {
                Ok(Vec::new())
            }
            fn cerrar_id(&self, _id: &str) -> Result<(), String> {
                Ok(())
            }
        }

        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("inbox");
        std::fs::create_dir_all(root.join(".lanzar"))?;
        let proyecto = tmp.path().join("proyecto");
        std::fs::create_dir_all(&proyecto)?;
        let worktree = tmp.path().join("wt");
        std::fs::create_dir_all(&worktree)?;
        let db = tmp.path().join("opencode.db");
        let c = rusqlite::Connection::open(&db).map_err(std::io::Error::other)?;
        c.execute_batch(
            "create table session_v2 (id text, title text);\n\
             insert into session_v2 values ('ses_1', 'dev T-1');",
        )
        .map_err(std::io::Error::other)?;
        drop(c);

        let git = relay_git::arbol::GitCli;
        let adapter = relay_harness::lanzar_opencode::LanzarOpencode;
        let corriendo = |_: &Value| None;
        let sup = Falsa::default();
        let mut real = Real {
            root: root.as_path(),
            relay: None,
            git: &git,
            adapter: &adapter,
            harness: "opencode",
            binario: "opencode",
            modelo: None,
            opencode: Some(Opencode::en(&db)),
            corriendo: &corriendo,
            superficie: Some(&sup),
            dev: None,
        };
        let entry = json!({
            "id": "T-1--PM-x--1", "ticket": "T-1", "pm": "PM-x",
            "title": "dev T-1", "project": proyecto.to_string_lossy(),
            "directory": worktree.to_string_lossy(), "harness": "opencode"
        });
        let sid = Mundo::arrancar(&mut real, &entry, "haz el ticket")
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        assert_eq!(sid, "ses_1", "la sesión sale de la tienda del harness");
        assert_eq!(real.dev, None, "sin hijo no hay vigía");
        let creados = sup.creados.borrow();
        assert_eq!(creados.len(), 1);
        let (dir, titulo, comando) = &creados[0];
        assert_eq!(dir, &worktree);
        assert_eq!(titulo, "dev T-1");
        for parte in [
            "AGENT_RELAY_BUZON=dev-T-1",
            "OPENCODE_CONFIG_CONTENT=",
            "opencode run",
            "haz el ticket",
        ] {
            assert!(comando.contains(parte), "{parte}: {comando}");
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
