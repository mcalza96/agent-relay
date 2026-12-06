//! Panel parity tests (RUST-80): the Rust text matches the captured Python.
//!
//! `fixtures/foto.json` and `fixtures/machine.json` are frozen
//! `Panel.refresco()` / `PanelMaquina.refresco()` photos captured from
//! Python before the port (TZ=UTC, fixed machine measure). The `render_*`
//! snapshots pin byte-identical text at 60/80/120 columns in plain,
//! ASCII and color modes; the unit tests below pin every behavior the
//! deleted Python suites locked.
#![forbid(unsafe_code)]

use relay_observe::panel::cells::{cell, cells, CellStyle, TABLE_COLS};
use relay_observe::panel::format::{
    celda_sesiones, datum, format_duration, format_ms, format_num, format_pct, nivel, pct_token,
    short_name, texto_ahora, utc_hour,
};
use relay_observe::panel::frame::{footer, render};
use relay_observe::panel::single::block_now;
use relay_observe::panel::tabs::{draw, tab_bar, TabState};
use relay_observe::panel::views::{render_global, render_machine};
use relay_observe::style::{self, Mode};
use serde_json::{json, Value};
use std::path::PathBuf;

fn foto() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("foto.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("foto")).expect("foto json")
}

fn machine() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("machine.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("machine")).expect("machine json")
}

fn hora(foto: &Value) -> String {
    utc_hour(foto_t(foto))
}

fn foto_t(foto: &Value) -> f64 {
    foto["t"].as_f64().unwrap_or(0.0)
}

fn plain() -> Option<Mode> {
    Some(Mode::plain())
}

fn ascii() -> Option<Mode> {
    Some(Mode::ascii())
}

fn color() -> Option<Mode> {
    Some(Mode {
        color: true,
        unicode: true,
    })
}

// --- Parity snapshots: Rust text equals the captured Python text ---

#[test]
fn render_single_view_matches_python_at_60_80_120() {
    let foto = foto();
    let hora = hora(&foto);
    for width in [60, 80, 120] {
        let texto = render(&foto, width, "gestion", 2.0, &hora, plain());
        insta::assert_snapshot!(format!("single_{width}_plain"), texto);
    }
}

#[test]
fn render_single_view_matches_python_ascii_and_color() {
    let foto = foto();
    let hora = hora(&foto);
    insta::assert_snapshot!(
        "single_120_ascii",
        render(&foto, 120, "gestion", 2.0, &hora, ascii())
    );
    insta::assert_snapshot!(
        "single_120_color",
        render(&foto, 120, "gestion", 2.0, &hora, color())
    );
    insta::assert_snapshot!(
        "single_60_color",
        render(&foto, 60, "gestion", 2.0, &hora, color())
    );
}

#[test]
fn render_machine_and_global_match_python() {
    let foto = machine();
    let hora = hora(&foto);
    for width in [80, 120] {
        insta::assert_snapshot!(
            format!("machine_{width}"),
            render_machine(&foto, width, plain(), &hora, 2.0)
        );
        insta::assert_snapshot!(
            format!("global_{width}"),
            render_global(&foto, width, plain(), 0, None, &foto["gates"])
        );
    }
}

#[test]
fn tab_draw_matches_python() {
    let single = foto();
    let machine = machine();
    let state = TabState::new(
        vec![
            "Global".to_string(),
            "proy-a".to_string(),
            "proy-b".to_string(),
        ],
        0,
    );
    let hora_single = hora(&single);
    insta::assert_snapshot!(
        "tabs_global_120",
        draw(&state, &[machine, single], 120, 2.0, &hora_single, plain())
    );
}

// --- Style (replaces test_panel_estilo) ---

#[test]
fn paint_needs_a_mode_with_color() {
    assert_eq!(
        style::paint("12", Some(style::RED), false, false, None),
        "12"
    );
    assert_eq!(
        style::paint("12", Some(style::RED), false, false, plain()),
        "12"
    );
    let got = style::paint("12", Some(style::YELLOW), false, false, color());
    assert_eq!(got, format!("\x1b[{}m12{}", style::YELLOW, style::RESET));
    assert_eq!(style::strip_escapes(&got), "12");
}

#[test]
fn detect_plain_without_tty_and_color_strips_clean() {
    let texto = render(&foto(), 80, "gestion", 2.0, &hora(&foto()), plain());
    assert!(!texto.contains('\x1b'));
    let coloreado = render(&foto(), 80, "gestion", 2.0, &hora(&foto()), color());
    assert_eq!(style::strip_escapes(&coloreado), texto);
}

#[test]
fn no_line_passes_the_width_at_60_80_120() {
    let foto = foto();
    let hora = hora(&foto);
    for width in [60, 80, 120] {
        for mode in [plain(), color()] {
            let texto = render(&foto, width, "gestion", 2.0, &hora, mode);
            assert!(
                texto.lines().all(|l| style::visible_width(l) <= width),
                "{width}"
            );
        }
    }
}

#[test]
fn marks_and_bars_match_python() {
    assert_eq!(style::mark(Some("regular"), plain()), "▲");
    assert_eq!(style::mark(Some("malo"), ascii()), "X");
    assert_eq!(style::mark(None, plain()), "");
    assert_eq!(
        style::bar(Some(8.0), Some(8.0), None, plain(), 8),
        "████████"
    );
    assert_eq!(
        style::bar(Some(4.0), Some(8.0), None, ascii(), 8),
        "####...."
    );
    assert_eq!(style::bar(None, Some(8.0), None, plain(), 8), "");
}

#[test]
fn table_drops_low_priority_columns_first() {
    use relay_observe::style::{table, Column};
    let cols = [
        Column {
            key: "a",
            width: 4,
            right: false,
        },
        Column {
            key: "b",
            width: 4,
            right: true,
        },
        Column {
            key: "c",
            width: 4,
            right: true,
        },
    ];
    let fila = vec![
        ("a".to_string(), "AAA".to_string()),
        ("b".to_string(), "BBB".to_string()),
        ("c".to_string(), "CCC".to_string()),
    ];
    assert_eq!(
        table(&cols, std::slice::from_ref(&fila), 14, " ", None),
        vec!["AAA   BBB  CCC"]
    );
    assert_eq!(
        table(&cols, std::slice::from_ref(&fila), 9, " ", None),
        vec!["AAA   BBB"]
    );
    assert_eq!(table(&cols, &[fila], 4, " ", None), vec!["AAA"]);
}

#[test]
fn units_stay_whole_and_ciego_marks_coverage() {
    assert_eq!(format_duration(&json!(912)), "15,2 m");
    assert_eq!(format_ms(&json!(3110313)), "3110,3 s");
    // Covered gate value renders plain; blind coverage adds the star.
    let foto = foto();
    let gate_p90 = &foto["ventanas"]["hoy"]["gate"]["espera"]["p90"];
    assert_eq!(
        cell(&foto, "gates", gate_p90, "hoy", format_duration, plain()),
        "20 s"
    );
    assert_eq!(
        cell(
            &foto,
            "gates",
            &Value::Null,
            "hoy",
            format_duration,
            plain()
        ),
        "—"
    );
    assert_eq!(
        cell(
            &foto,
            "costo-fondo",
            &Value::Null,
            "hoy",
            format_duration,
            plain()
        ),
        "ciego"
    );
    assert_eq!(
        cell(&foto, "costo-fondo", &json!(5), "hoy", format_num, plain()),
        "5*"
    );
}

// --- Single view details (replaces test_panel_ancho, parts of test_panel) ---

#[test]
fn now_opens_the_frame_with_live_counts() {
    let foto = foto();
    let ahora = block_now(&foto, plain());
    assert!(ahora[0].starts_with("AHORA  vivos 2"), "{ahora:?}");
    assert!(!ahora[0].contains('\x1b'));
}

#[test]
fn footer_names_the_panel_and_the_coverage_gap() {
    let foto = foto();
    let pie = footer(&foto, "gestion", 2.0, &hora(&foto), plain());
    assert!(pie[0].starts_with("relay panel · gestion · "), "{pie:?}");
    assert!(pie
        .iter()
        .any(|l| l.contains("costo-fondo cubre") && l.contains("retención del registro")));
}

#[test]
fn dev_cells_say_ciego_never_zero() {
    assert_eq!(datum(&json!(3), format_num, "ciego"), "3");
    assert_eq!(datum(&Value::Null, format_num, "ciego"), "ciego");
    // A missing share never renders as zero: the caller marks it blind.
    assert_eq!(pct_token(&Value::Null), "—");
    assert_eq!(datum(&Value::Null, pct_token, "ciego"), "ciego");
}

#[test]
fn cells_mark_levels_and_dim_blind_values() {
    let row = cells("x", "1", "ciego", (None, None), plain(), CellStyle::plain());
    assert_eq!(row.len(), 4);
    let row = cells(
        "x",
        "1",
        "2",
        (Some("malo"), None),
        plain(),
        CellStyle::plain(),
    );
    assert!(row[1].1.contains('✖'));
}

// --- Global view (replaces test_panel_gates_en_cola, test_panel_lineas_global) ---

#[test]
fn machine_table_aggregates_queues_once_per_project() {
    let foto = machine();
    let texto = render_global(&foto, 80, plain(), 0, None, &foto["gates"]);
    assert!(texto.contains("0/1 corriendo · 0 en cola"), "{texto}");
    assert!(texto.contains("proy-a") && texto.contains("proy-b"));
}

#[test]
fn blind_gate_queue_keeps_the_table_up() {
    let mut foto = machine();
    foto["maquina"]["gates"] = json!({"ciego": true});
    foto["gates"] = json!({"ciego": true});
    let texto = render_global(&foto, 80, plain(), 0, None, &foto["gates"]);
    assert!(texto.contains("CIEGO:gates"), "{texto}");
}

#[test]
fn global_never_draws_today_lines() {
    let foto = json!({
        "maquina": Value::Null,
        "proyectos": [],
        "roles": [],
        "lineas": {"hoy": [{"pm": "PM-uno"}]},
        "gates": {},
    });
    let texto = render_global(&foto, 120, plain(), 0, None, &foto["gates"]);
    assert!(!texto.contains("LÍNEAS hoy"));
    assert!(!texto.contains("PM-uno"));
}

// --- Tabs (replaces test_panel_pestana_al_tiro, test_panel_pestanas) ---

#[test]
fn tab_bar_frames_the_active_tab() {
    let nombres = vec!["Global".to_string(), "a".to_string()];
    assert!(tab_bar(&nombres, 0, 120, plain()).contains("▌1 Global▐"));
    assert!(tab_bar(&nombres, 1, 120, ascii()).contains("[2 a]"));
}

#[test]
fn tab_state_moves_without_reading() {
    let foto = json!({"proyectos": [{}, {}], "roles": [{}, {}]});
    let mut state = TabState::new(vec!["Global".into(), "a".into()], 0);
    assert!(!state.press("9", &foto));
    assert_eq!(state.active, 0);
    assert!(!state.press("2", &foto));
    assert_eq!(state.active, 1);
    assert!(state.press("q", &foto));
}

// --- Formatting units (replaces test_panel_estilo levels, test_panel_tabla) ---

#[test]
fn numbers_durations_and_levels() {
    assert_eq!(format_num(&json!(2)), "2");
    assert_eq!(format_num(&json!(7.6)), "7,6");
    assert_eq!(format_num(&json!(1500)), "1,5K");
    assert_eq!(format_duration(&json!(20)), "20 s");
    assert_eq!(format_duration(&json!(7200)), "2 h");
    assert_eq!(format_pct(&json!(1.0)), "100%");
    assert_eq!(format_pct(&Value::Null), "—");
    assert_eq!(nivel("carga", Some(0.5)), "bueno");
    assert_eq!(nivel("carga", Some(2.0)), "malo");
    assert_eq!(nivel("primera_pasada", Some(100.0)), "bueno");
    assert_eq!(short_name("modelo-x", 120), "modelo-x");
    assert_eq!(short_name("modelo-extra-largo", 8), "modelo-…");
    assert_eq!(utc_hour(foto_t(&foto())), "19:00:00");
}

#[test]
fn session_cells_and_now_text() {
    assert_eq!(
        celda_sesiones(&json!({"ciego": true}), plain()),
        "CIEGO:sesiones"
    );
    assert_eq!(texto_ahora(&json!({"carga_1m": 2.0}), None), "carga 2");
    assert_eq!(
        texto_ahora(&json!({"carga_1m": null}), None),
        "carga CIEGO:carga"
    );
    assert_eq!(TABLE_COLS.len(), 4);
}
