//! Alta sin lista de archivos (la purga).
//!
//! El ticket no necesita lista para ser aceptado: `Ticket::parsear` funciona
//! sin la sección, y la sección en un ticket viejo es texto muerto (no se
//! parsea ni se serializa).
#![allow(clippy::expect_used)]

use relay_rules::ticket::Ticket;

#[test]
fn alta_de_un_ticket_sin_files_pasa() {
    let texto = "# T-9 · x\n\nclase: mejora\n\n**Depende de:** —\n";
    let t = Ticket::parsear(texto).expect("un ticket sin lista se da de alta");
    assert_eq!(t.id.as_deref(), Some("T-9"));
    assert_eq!(t.clase.as_deref(), Some("mejora"));
    assert!(t.depende_de.is_empty());
}

#[test]
fn files_es_texto_muerto_que_el_parser_ignora() {
    let texto = "# T-9 · x\n\nclase: bug\n\n## Files\n\n- `src/a.py`\n";
    let t = Ticket::parsear(texto).expect("parsea");
    let v = serde_json::to_value(&t).expect("serializa");
    assert!(v.get("archivos").is_none(), "la lista no se proyecta: {v}");
    assert_eq!(t.clase.as_deref(), Some("bug"));
}
