//! AVISO-DISCO: under the floor the pass tells the owner, once per day.
#![allow(clippy::unwrap_used)]

use relay_avisos::disco::{aviso, aviso_con, libre_gb, measure_top, DISCO_MIN_GB};
use std::path::PathBuf;

#[test]
fn under_the_floor_tells_the_owner_with_a_daily_key() {
    let (texto, clave) = aviso_con(17.15, DISCO_MIN_GB, "2026-12-08", &[]).unwrap();
    assert!(texto.starts_with("[al-dueño] disco bajo: 17.1 GB libres < 20 GB"));
    assert_eq!(clave, "disco-bajo:2026-12-08");
    let (_, otra) = aviso_con(12.0, DISCO_MIN_GB, "2026-12-08", &[]).unwrap();
    assert_eq!(otra, clave, "same day, same key: one notice");
}

#[test]
fn at_or_over_the_floor_says_nothing_and_an_unreadable_disk_never_alarms() {
    assert!(aviso(DISCO_MIN_GB, DISCO_MIN_GB, "2026-12-08", &[]).is_none());
    assert!(aviso(80.0, DISCO_MIN_GB, "2026-12-08", &[]).is_none());
    let nada = libre_gb(std::path::Path::new("/no/such/path/at/all"));
    assert!(aviso(nada, DISCO_MIN_GB, "2026-12-08", &[]).is_none());
}

#[test]
fn el_minimo_sale_de_la_config_de_maquina_y_si_no_del_defecto() {
    use relay_config::topes::disco_min_gb_en;
    let d = tempfile::tempdir().unwrap();
    assert_eq!(disco_min_gb_en(None), DISCO_MIN_GB);
    assert_eq!(
        disco_min_gb_en(Some(d.path())),
        DISCO_MIN_GB,
        "no config file"
    );
    std::fs::write(
        d.path().join("config.toml"),
        "[topes]\ngate_disco_min_gb = 15\n",
    )
    .unwrap();
    assert_eq!(disco_min_gb_en(Some(d.path())), 15.0);
    std::fs::write(
        d.path().join("config.toml"),
        "[topes]\ngate_disco_min_gb = 0\n",
    )
    .unwrap();
    assert_eq!(
        disco_min_gb_en(Some(d.path())),
        DISCO_MIN_GB,
        "zero is not a floor"
    );
}

/// The notice names the biggest measured dirs, biggest first, with the
/// APFS-clones note; only the top 5 are named.
#[test]
fn notice_names_the_five_biggest_dirs() {
    let medidas = vec![
        (PathBuf::from("/home/big-cache"), Some(12_000_000u64)),
        (PathBuf::from("/home/mid"), Some(900_000u64)),
        (PathBuf::from("/home/small"), Some(500u64)),
        (PathBuf::from("/home/other"), Some(400u64)),
        (PathBuf::from("/home/tiny"), Some(10u64)),
        (PathBuf::from("/home/dropped"), Some(1u64)),
    ];
    let (texto, clave) = aviso_con(17.15, DISCO_MIN_GB, "2026-12-08", &medidas).unwrap();
    assert!(texto.starts_with("[al-dueño] disco bajo: 17.1 GB libres < 20 GB"));
    assert_eq!(clave, "disco-bajo:2026-12-08");
    assert!(texto.contains("clones APFS"), "{texto}");
    let big = texto.find("/home/big-cache").unwrap();
    let mid = texto.find("/home/mid").unwrap();
    let small = texto.find("/home/small").unwrap();
    assert!(big < mid && mid < small, "biggest first: {texto}");
    assert!(texto.contains("/home/big-cache: 12.3 GB"), "{texto}");
    assert!(!texto.contains("/home/dropped"), "only the top 5: {texto}");
    assert!(aviso_con(DISCO_MIN_GB, DISCO_MIN_GB, "2026-12-08", &medidas).is_none());
}

/// Entries whose `du` timed out report `?` instead of a size.
#[test]
fn timeout_entries_report_unknown_size() {
    let medidas = vec![
        (PathBuf::from("/home/big-cache"), Some(12_000_000u64)),
        (PathBuf::from("/tmp/stuck"), None),
    ];
    let (texto, _) = aviso_con(17.15, DISCO_MIN_GB, "2026-12-08", &medidas).unwrap();
    assert!(texto.contains("/tmp/stuck: ?"), "{texto}");
    assert!(texto.contains("/home/big-cache: 12.3 GB"), "{texto}");
}

/// The measuring entry sizes exactly the given dirs, biggest first.
#[test]
fn measuring_entry_sizes_the_given_dirs() {
    let base = tempfile::tempdir().unwrap();
    let big = base.path().join("big");
    let small = base.path().join("small");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::create_dir_all(&small).unwrap();
    std::fs::write(big.join("blob.bin"), vec![7u8; 200_000]).unwrap();
    std::fs::write(small.join("blob.bin"), vec![7u8; 1_000]).unwrap();
    let paths = vec![small.clone(), big.clone()];
    let medidas = measure_top(&paths);
    let (texto, _) = aviso_con(1.0, DISCO_MIN_GB, "2026-12-08", &medidas).unwrap();
    assert!(texto.contains(&big.display().to_string()), "{texto}");
    assert!(texto.contains(&small.display().to_string()), "{texto}");
    assert!(
        texto.find(&big.display().to_string()).unwrap()
            < texto.find(&small.display().to_string()).unwrap(),
        "biggest first: {texto}"
    );
}

/// The candidate list covers the engine extras next to the machine dirs,
/// deduped and sorted, skipping vanished entries and symlinks.
#[cfg(unix)] // needs a real symlink; Windows symlinks require privileges
#[test]
fn candidates_cover_the_engine_extras() {
    use relay_avisos::disco::top_candidates_en;
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("home");
    let tmp = base.path().join("tmp");
    std::fs::create_dir_all(home.join("docs")).unwrap();
    std::fs::write(home.join("notes.txt"), b"hi").unwrap();
    std::fs::create_dir_all(tmp.join("scratch")).unwrap();
    let wt = relay_core::fs::worktrees_dir(&home).join("app/wt-1");
    std::fs::create_dir_all(&wt).unwrap();
    // The new parent under the machine registry dir counts too, while
    // the legacy one drains: pin the registry at this fake home.
    let previo = std::env::var_os("AGENT_RELAY_DIR");
    std::env::set_var("AGENT_RELAY_DIR", home.join(".agent-relay"));
    let wt_nuevo = home.join(".agent-relay/worktrees/app/wt-2");
    std::fs::create_dir_all(&wt_nuevo).unwrap();
    let extra = base.path().join("cache");
    std::fs::create_dir_all(&extra).unwrap();
    std::os::unix::fs::symlink(&extra, tmp.join("link")).unwrap();
    let out = top_candidates_en(
        Some(&home),
        std::slice::from_ref(&tmp),
        std::slice::from_ref(&extra),
    );
    assert!(out.contains(&extra), "{out:?}");
    assert!(out.contains(&home.join("docs")), "{out:?}");
    assert!(out.contains(&home.join("notes.txt")), "{out:?}");
    assert!(out.contains(&tmp.join("scratch")), "{out:?}");
    assert!(out.contains(&wt), "{out:?}");
    assert!(out.contains(&wt_nuevo), "{out:?}");
    assert!(
        !out.iter().any(|p| p.ends_with("link")),
        "no symlinks: {out:?}"
    );
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
        None => std::env::remove_var("AGENT_RELAY_DIR"),
    }
    assert_eq!(out.len(), 8, "{out:?}");
    assert!(out.windows(2).all(|w| w[0] <= w[1]), "sorted: {out:?}");
}

/// Without a notice base nothing counts as already sent.
#[test]
fn no_base_means_not_already_sent() {
    use relay_avisos::disco::ya_avisado;
    let base = tempfile::tempdir().unwrap();
    assert!(!ya_avisado(&base.path().join("nowhere"), "2026-12-08"));
}
