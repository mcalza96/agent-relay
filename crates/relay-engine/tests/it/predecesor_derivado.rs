//! A predecessor whose delivery is closed counts as closed even when its
//! written STATUS cell still says `reported`: nothing syncs the cell since
//! SWEEP-OFF (2026-12-08: RUST-91A-LANZADOR merged as #1364, three
//! successors refused with «predecesor abierto»).

#![allow(clippy::expect_used, clippy::unwrap_used)]

#[test]
fn a_closed_delivery_closes_the_predecessor_whatever_the_cell_says() {
    let tmp = tempfile::tempdir().unwrap();
    let g = tmp.path().join("gestion");
    std::fs::create_dir_all(g.join("epic-x/tickets")).unwrap();
    std::fs::create_dir_all(g.join("inbox/.lanzar")).unwrap();
    std::fs::write(
        g.join("epic-x/STATUS.md"),
        "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
         |---|---|---|---|---|---|---|\n\
         | PRED-1 primero | PM-x | — | reported 2026-12-08 | — | epic-x/tickets/PRED-1.md | 2026-12-08 |\n\
         | SUC-1 después | PM-x | PRED-1 | pending 2026-12-08 | — | epic-x/tickets/SUC-1.md | 2026-12-08 |\n",
    )
    .unwrap();
    for t in ["PRED-1", "SUC-1"] {
        std::fs::write(g.join(format!("epic-x/tickets/{t}.md")), format!("# {t}\n")).unwrap();
    }
    let rechazo = relay_engine::launch_check::rechazo_de_pedido(&g, "SUC-1", Some("SUC-1"), false)
        .map(|r| r.mensaje("SUC-1"));
    assert!(
        rechazo
            .as_deref()
            .unwrap_or("")
            .contains("predecesor abierto PRED-1"),
        "{rechazo:?}"
    );
    std::fs::write(
        g.join("inbox/.lanzar/PRED-1--PM-x--20261208000000-1.delivery"),
        r#"{"id":"PRED-1--PM-x--20261208000000-1","ticket":"PRED-1","status":"closed","pr":"1364"}"#,
    )
    .unwrap();
    let rechazo = relay_engine::launch_check::rechazo_de_pedido(&g, "SUC-1", Some("SUC-1"), false)
        .map(|r| r.mensaje("SUC-1"));
    assert!(
        !rechazo.as_deref().unwrap_or("").contains("predecesor"),
        "{rechazo:?}"
    );
}

/// 143 of 231 live receipts carry no `ticket` (2026-12-09): the closed one
/// of RUST-91A-LANZADOR among them, so its successors stayed refused.
#[test]
fn a_receipt_without_ticket_is_read_by_its_id() {
    let tmp = tempfile::tempdir().unwrap();
    let g = tmp.path().join("gestion");
    std::fs::create_dir_all(g.join("epic-x/tickets")).unwrap();
    std::fs::create_dir_all(g.join("inbox/.lanzar")).unwrap();
    std::fs::write(
        g.join("epic-x/STATUS.md"),
        "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
         |---|---|---|---|---|---|---|\n\
         | PRED-1 primero | PM-x | — | reported 2026-12-08 | — | epic-x/tickets/PRED-1.md | 2026-12-08 |\n\
         | SUC-1 después | PM-x | PRED-1 | pending 2026-12-08 | — | epic-x/tickets/SUC-1.md | 2026-12-08 |\n",
    )
    .unwrap();
    for t in ["PRED-1", "SUC-1"] {
        std::fs::write(g.join(format!("epic-x/tickets/{t}.md")), format!("# {t}\n")).unwrap();
    }
    std::fs::write(
        g.join("inbox/.lanzar/PRED-1--PM-x--20261208000000-1.delivery"),
        r#"{"id":"PRED-1--PM-x--20261208000000-1","status":"closed","pr":1364}"#,
    )
    .unwrap();
    let rechazo = relay_engine::launch_check::rechazo_de_pedido(&g, "SUC-1", Some("SUC-1"), false)
        .map(|r| r.mensaje("SUC-1"));
    assert!(
        !rechazo.as_deref().unwrap_or("").contains("predecesor"),
        "{rechazo:?}"
    );
}

/// A dropped predecessor does not hold its successor (RUST-90-HARNESS was
/// dropped premise-false and still refused RUST-91C).
#[test]
fn a_dropped_predecessor_does_not_hold_the_launch() {
    let tmp = tempfile::tempdir().unwrap();
    let g = tmp.path().join("gestion");
    std::fs::create_dir_all(g.join("epic-x/tickets")).unwrap();
    std::fs::create_dir_all(g.join("inbox/.lanzar")).unwrap();
    std::fs::write(
        g.join("epic-x/STATUS.md"),
        "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
         |---|---|---|---|---|---|---|\n\
         | PRED-1 primero | PM-x | — | dropped 2026-12-09 (premise-false) | — | epic-x/tickets/PRED-1.md | 2026-12-09 |\n\
         | SUC-1 después | PM-x | PRED-1 | pending 2026-12-08 | — | epic-x/tickets/SUC-1.md | 2026-12-08 |\n",
    )
    .unwrap();
    for t in ["PRED-1", "SUC-1"] {
        std::fs::write(g.join(format!("epic-x/tickets/{t}.md")), format!("# {t}\n")).unwrap();
    }
    let rechazo = relay_engine::launch_check::rechazo_de_pedido(&g, "SUC-1", Some("SUC-1"), false)
        .map(|r| r.mensaje("SUC-1"));
    assert!(
        !rechazo.as_deref().unwrap_or("").contains("predecesor"),
        "{rechazo:?}"
    );
}
