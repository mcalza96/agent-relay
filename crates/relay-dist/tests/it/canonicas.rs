//! The adapter mark for the canonical entries (ADAPTER-MARCA-TOML): only
//! adapters carrying `adapter.toml` ship hooks. A `harness.py` without the
//! mark ships nothing.

#![allow(clippy::expect_used)]

use relay_dist::canonicas;

fn adapters() -> tempfile::TempDir {
    let d = tempfile::tempdir().expect("tempdir");
    let marcada = d.path().join("opencode");
    std::fs::create_dir_all(&marcada).expect("mkdir");
    std::fs::write(marcada.join("adapter.toml"), "variables_sesion = []\n").expect("mark");
    std::fs::write(marcada.join("guard.js"), "G = 1\n").expect("guard");
    let muda = d.path().join("mudo");
    std::fs::create_dir_all(&muda).expect("mkdir");
    std::fs::write(muda.join("harness.py"), "H = 1\n").expect("old mark");
    std::fs::write(muda.join("guard.js"), "G = 1\n").expect("guard");
    d
}

#[test]
fn only_marked_adapters_ship_hooks() {
    let d = adapters();
    let mapa = canonicas::entradas(d.path());
    assert!(
        !mapa.keys().any(|k| k.starts_with("scripts/")),
        "freshness never requires Python shortcuts: {mapa:?}"
    );
    assert!(mapa.contains_key(".opencode/plugin/guard.js"), "{mapa:?}");
    assert!(
        !mapa.keys().any(|k| k.starts_with(".mudo/")),
        "a harness.py without adapter.toml ships nothing: {mapa:?}"
    );
}

#[test]
fn the_launcher_check_demands_exactly_what_install_writes() {
    // 2026-12-14: the launcher kept its own copy of the entries and
    // demanded `.claude/plugin/hook.test.js`, which install never writes,
    // so every consumer launch was refused.
    let d = adapters();
    let marcada = d.path().join("opencode");
    std::fs::write(marcada.join("hook.js"), "H = 1\n").expect("hook");
    std::fs::write(marcada.join("hook.test.js"), "T = 1\n").expect("test");
    std::fs::write(marcada.join("guard.test.js"), "T = 1\n").expect("test");
    let mapa = canonicas::entradas(d.path());
    assert!(
        !mapa
            .keys()
            .any(|k| k.ends_with(".test.js") || k.ends_with("/hook.js")),
        "tests and hook.js never ship: {mapa:?}"
    );
    assert_eq!(mapa, relay_dist::entradas::entries(d.path(), d.path()));
}

#[test]
fn a_loader_written_before_the_rename_still_lets_the_project_launch() {
    // 2026-12-22: renaming the installed skill changed the loader template,
    // and every project that had not reinstalled its entries was refused.
    let d = adapters();
    let project = tempfile::tempdir().expect("tempdir");
    let mut builder = relay_core::testkit::repo::Builder::new();
    let loader = ".opencode/lib/relay.js";
    for (rel, contenido) in canonicas::entradas(d.path()) {
        let texto = if rel == loader {
            contenido.replace("skills/agent-relay", "skills/scrum-kanban-agents")
        } else {
            contenido
        };
        builder = builder.file(rel, texto);
    }
    let mut repo = builder.build().expect("repo");
    let faltan = |raiz: &std::path::Path| {
        canonicas::errores(
            raiz,
            &canonicas::Instalacion {
                adapters: d.path(),
                gestion: project.path(),
            },
        )
    };
    assert!(faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
    assert_eq!(
        canonicas::validar_consumidor(repo.app(), "HEAD", d.path()),
        Ok(())
    );
    // Any other difference is still refused.
    repo.write(
        loader,
        "// edited by hand\n\".agents/skills/scrum-kanban-agents\"\n",
    )
    .expect("write");
    repo.commit("edit").expect("commit");
    assert_eq!(faltan(repo.app()), [loader]);
    assert!(canonicas::validar_consumidor(repo.app(), "HEAD", d.path()).is_err());

    // The complete set under the old loader filename also counts: the
    // loader file itself and the stubs importing it by its old path.
    let loader_viejo = relay_dist::entradas::ruta_loader_vieja(loader).expect("old loader");
    let import_viejo = format!("../lib/{}", relay_dist::entradas::LOADER_VIEJO);
    let skill_vieja = format!("skills/{}", relay_dist::skill::SKILL_NAME_VIEJA);
    let mut builder = relay_core::testkit::repo::Builder::new();
    for (rel, contenido) in canonicas::entradas(d.path()) {
        if rel == loader {
            let texto = contenido.replace("skills/agent-relay", &skill_vieja);
            builder = builder.file(&loader_viejo, texto);
        } else {
            builder = builder.file(rel, contenido.replace("../lib/relay.js", &import_viejo));
        }
    }
    builder = builder.file("SKILL.md", "skill\n");
    let skill = tempfile::tempdir().expect("tempdir");
    std::fs::write(skill.path().join("SKILL.md"), "skill\n").expect("skill");
    let mut repo = builder.build().expect("repo");
    assert!(faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
    assert_eq!(
        canonicas::validar_consumidor(repo.app(), "HEAD", d.path()),
        Ok(())
    );
    assert_eq!(
        canonicas::validar_auto_hospedada(repo.app(), "HEAD", "HEAD", d.path(), skill.path(),),
        Ok(())
    );
    // Any other difference in the old set is still refused.
    repo.write(&loader_viejo, "// edited by hand\n")
        .expect("write");
    repo.commit("edit").expect("commit");
    // Neither generation is complete now, so the check answers with what
    // the new generation misses: the loader and the stub importing the
    // old file by its old path.
    assert_eq!(faltan(repo.app()), [loader, ".opencode/plugin/guard.js"]);
    assert!(canonicas::validar_consumidor(repo.app(), "HEAD", d.path()).is_err());
    assert!(
        canonicas::validar_auto_hospedada(repo.app(), "HEAD", "HEAD", d.path(), skill.path(),)
            .is_err()
    );

    // Currency is decided per complete generation: the new set, the new
    // set with the old skill folder name in the loader, and the complete
    // old set above pass all three checks; a mixed set does not, in
    // either direction, because its stub import would dangle.
    let construir = |transform: &dyn Fn(&str, String) -> (String, String)| {
        let mut builder = relay_core::testkit::repo::Builder::new();
        for (rel, contenido) in canonicas::entradas(d.path()) {
            let (ruta, texto) = transform(&rel, contenido);
            builder = builder.file(ruta, texto);
        }
        builder = builder.file("SKILL.md", "skill\n");
        builder.build().expect("repo")
    };
    let acepta = |repo: &relay_core::testkit::repo::Repo| {
        assert!(faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
        assert_eq!(
            canonicas::validar_consumidor(repo.app(), "HEAD", d.path()),
            Ok(())
        );
        assert_eq!(
            canonicas::validar_auto_hospedada(repo.app(), "HEAD", "HEAD", d.path(), skill.path(),),
            Ok(())
        );
    };
    let rechaza = |repo: &relay_core::testkit::repo::Repo| {
        assert!(!faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
        assert!(canonicas::validar_consumidor(repo.app(), "HEAD", d.path()).is_err());
        assert!(canonicas::validar_auto_hospedada(
            repo.app(),
            "HEAD",
            "HEAD",
            d.path(),
            skill.path(),
        )
        .is_err());
    };

    // The complete new set.
    let repo = construir(&|rel, contenido| (rel.to_string(), contenido));
    acepta(&repo);

    // The new set with the old skill folder name in the loader.
    let repo = construir(&|rel, contenido| {
        let texto = if rel == loader {
            contenido.replace("skills/agent-relay", &skill_vieja)
        } else {
            contenido
        };
        (rel.to_string(), texto)
    });
    acepta(&repo);

    // Mixed, new loader with stubs importing the old loader file.
    let repo = construir(&|rel, contenido| {
        (
            rel.to_string(),
            contenido.replace("../lib/relay.js", &import_viejo),
        )
    });
    assert_eq!(faltan(repo.app()), [".opencode/plugin/guard.js"]);
    rechaza(&repo);

    // Mixed, old loader path with stubs importing the new loader file.
    let repo = construir(&|rel, contenido| {
        if rel == loader {
            (loader_viejo.clone(), contenido)
        } else {
            (rel.to_string(), contenido)
        }
    });
    assert_eq!(faltan(repo.app()), [loader]);
    rechaza(&repo);
}

/// #2556: a new pointer plugin template must not stop the launches of the
/// projects that still have the old one committed.
#[test]
fn a_project_with_the_old_pointer_plugin_still_launches() {
    let d = adapters();
    let gestion = tempfile::tempdir().expect("tempdir");
    let skill = tempfile::tempdir().expect("tempdir");
    std::fs::write(skill.path().join("SKILL.md"), "skill\n").expect("skill");
    let plugin = relay_dist::entradas::POINTER_PLUGIN;
    let mut builder = relay_core::testkit::repo::Builder::new().file("SKILL.md", "skill\n");
    for (rel, content) in canonicas::entradas(d.path()) {
        let text = if rel == plugin {
            format!("export default {{}}; // {}", canonicas::PUNTERO)
        } else {
            content
        };
        builder = builder.file(rel, text);
    }
    let mut repo = builder.build().expect("repo");
    let stale = |root: &std::path::Path| {
        canonicas::errores(
            root,
            &canonicas::Instalacion {
                adapters: d.path(),
                gestion: gestion.path(),
            },
        )
    };
    assert!(stale(repo.app()).is_empty(), "{:?}", stale(repo.app()));
    assert_eq!(
        canonicas::validar_consumidor(repo.app(), "HEAD", d.path()),
        Ok(())
    );
    assert_eq!(
        canonicas::validar_auto_hospedada(repo.app(), "HEAD", "HEAD", d.path(), skill.path()),
        Ok(())
    );

    repo.write(plugin, "export default {};\n").expect("write");
    repo.commit("edit").expect("commit");
    assert_eq!(stale(repo.app()), [plugin]);
    assert!(canonicas::validar_consumidor(repo.app(), "HEAD", d.path()).is_err());
}

/// A Windows checkout (`core.autocrlf=true`) leaves every entry with CRLF:
/// the set still counts as current (both generations and the old pointer
/// plugin), and a real content difference under CRLF is still refused.
#[test]
fn entradas_con_finales_windows_siguen_vigentes() {
    let d = adapters();
    let gestion = tempfile::tempdir().expect("tempdir");
    let a_crlf = |t: &str| t.replace('\n', "\r\n");
    let faltan = |raiz: &std::path::Path| {
        canonicas::errores(
            raiz,
            &canonicas::Instalacion {
                adapters: d.path(),
                gestion: gestion.path(),
            },
        )
    };
    let construir = |transform: &dyn Fn(&str, String) -> (String, String)| {
        let mut builder = relay_core::testkit::repo::Builder::new();
        for (rel, contenido) in canonicas::entradas(d.path()) {
            let (ruta, texto) = transform(&rel, contenido);
            builder = builder.file(ruta, texto);
        }
        builder.build().expect("repo")
    };

    // The complete new set, every file CRLF.
    let mut repo = construir(&|rel, contenido| (rel.to_string(), a_crlf(&contenido)));
    assert!(faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
    assert_eq!(
        canonicas::validar_consumidor(repo.app(), "HEAD", d.path()),
        Ok(())
    );
    // A real difference under CRLF is still refused.
    repo.write(".opencode/plugin/guard.js", "editado a mano\r\n")
        .expect("write");
    repo.commit("edit").expect("commit");
    assert_eq!(faltan(repo.app()), [".opencode/plugin/guard.js"]);

    // The complete old-loader set, every file CRLF.
    let loader = ".opencode/lib/relay.js";
    let loader_viejo = relay_dist::entradas::ruta_loader_vieja(loader).expect("old loader");
    let import_viejo = format!("../lib/{}", relay_dist::entradas::LOADER_VIEJO);
    let skill_vieja = format!("skills/{}", relay_dist::skill::SKILL_NAME_VIEJA);
    let repo = construir(&|rel, contenido| {
        if rel == loader {
            (
                loader_viejo.clone(),
                a_crlf(&contenido.replace("skills/agent-relay", &skill_vieja)),
            )
        } else {
            (
                rel.to_string(),
                a_crlf(&contenido.replace("../lib/relay.js", &import_viejo)),
            )
        }
    });
    assert!(faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
    assert_eq!(
        canonicas::validar_consumidor(repo.app(), "HEAD", d.path()),
        Ok(())
    );

    // The old pointer plugin, CRLF.
    let plugin = relay_dist::entradas::POINTER_PLUGIN;
    let repo = construir(&|rel, contenido| {
        let texto = if rel == plugin {
            format!("export default {{}}; // {}", relay_dist::entradas::PUNTERO)
        } else {
            contenido
        };
        (rel.to_string(), a_crlf(&texto))
    });
    assert!(faltan(repo.app()).is_empty(), "{:?}", faltan(repo.app()));
}
