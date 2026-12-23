#![forbid(unsafe_code)]
//! Observed PR identity: the `pull_identity` / `_pulls` checks over
//! already gathered inputs, plus the orchestrators that gather them
//! through [`relay_core::GitHub`].

use relay_core::ids::{NumeroPr, Sha};
use relay_core::GitHub;
use serde_json::Value;

use super::{es_repositorio, es_sha40, texto};
use crate::Error;

/// Detail of a PR the forge reports closed or merged.
pub const NO_ABIERTO: &str = "el PR ya no está abierto para revisión";

/// The observed identity of a PR (port of `pull_identity`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullIdentity {
    /// PR number.
    pub numero: u64,
    /// `owner/name` of the forge remote.
    pub repo: String,
    /// Head branch.
    pub rama: String,
    /// Exact head sha.
    pub head: Sha,
    /// PR title.
    pub titulo: String,
}

/// An open PR against `main`, as listed by the forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResumida {
    /// PR number.
    pub numero: u64,
    /// Head branch.
    pub rama: String,
    /// Exact head sha.
    pub head: Sha,
    /// Web URL of the PR (`html_url`).
    pub url: String,
    /// PR title.
    pub titulo: String,
    /// Last update time of the PR (`updated_at`); empty when the forge
    /// answer omits it, which reads as "unknown, always re-read".
    pub actualizada: String,
}
/// The checks of `pull_identity`, over already gathered inputs.
///
/// `origen` is the `origin` remote name, `forja` what the forge reports,
/// `crudo` the raw `gh api repos/<name>/pulls/<n>` body. Git and `gh` stay
/// caller-side (RUST-43 pattern): this only validates.
pub fn validar_identidad(
    numero: u64,
    origen: &str,
    forja: &str,
    crudo: &str,
    require_open: bool,
) -> Result<PullIdentity, Error> {
    let numero = NumeroPr::nuevo(numero).map_err(Error::Id)?;
    if !es_repositorio(forja) || forja.to_lowercase() != origen.to_lowercase() {
        return Err(Error::Forja {
            args: "repo view".to_string(),
            detalle: "GitHub devolvió un repositorio distinto de origin".to_string(),
        });
    }
    let pr: Value = serde_json::from_str(crudo).map_err(|_| Error::Forja {
        args: format!("api repos/{forja}/pulls/{}", numero.get()),
        detalle: "respuesta de PR inválida".to_string(),
    })?;
    if !pr.is_object() {
        return Err(Error::Forja {
            args: format!("api repos/{forja}/pulls/{}", numero.get()),
            detalle: "respuesta de PR inválida".to_string(),
        });
    }
    if require_open
        && (texto(pr.get("state")) != Some("open")
            || pr
                .get("merged")
                .is_some_and(|m| m.as_bool().unwrap_or(false)))
    {
        return Err(Error::Forja {
            args: format!("api repos/{forja}/pulls/{}", numero.get()),
            detalle: NO_ABIERTO.to_string(),
        });
    }
    let base = pr.get("base").filter(|b| b.is_object());
    let head = pr.get("head").filter(|h| h.is_object());
    let (Some(base), Some(head)) = (base, head) else {
        return Err(Error::Forja {
            args: format!("api repos/{forja}/pulls/{}", numero.get()),
            detalle: "PR sin base/head verificable".to_string(),
        });
    };
    if !base.get("repo").is_some_and(|r| r.is_object())
        || !head.get("repo").is_some_and(|r| r.is_object())
    {
        return Err(Error::Forja {
            args: format!("api repos/{forja}/pulls/{}", numero.get()),
            detalle: "PR sin repositorio verificable".to_string(),
        });
    }
    let url = texto(pr.get("html_url")).unwrap_or("");
    let (esquema, resto) = url.split_once("://").unwrap_or(("", ""));
    let (anfitrion, ruta) = resto.split_once('/').unwrap_or(("", ""));
    let head_sha = texto(head.get("sha")).unwrap_or("");
    let head_ref = texto(head.get("ref")).unwrap_or("");
    let base_repo = texto(base.get("repo").and_then(|r| r.get("full_name"))).unwrap_or("");
    let head_repo = texto(head.get("repo").and_then(|r| r.get("full_name"))).unwrap_or("");
    let valido = pr
        .get("number")
        .is_some_and(|n| n.as_u64() == Some(numero.get()))
        && texto(base.get("ref")) == Some("main")
        && base_repo == forja
        && head_repo == forja
        && !head_ref.is_empty()
        && es_sha40(head_sha)
        && esquema == "https"
        && !anfitrion.is_empty()
        && ruta.trim_end_matches('/') == format!("{forja}/pull/{}", numero.get());
    if !valido {
        return Err(Error::Forja {
            args: format!("api repos/{forja}/pulls/{}", numero.get()),
            detalle: "PR no corresponde al número/repositorio/main o carece de head verificable"
                .to_string(),
        });
    }
    let titulo = texto(pr.get("title")).unwrap_or("").trim().to_string();
    if titulo.is_empty() {
        return Err(Error::Forja {
            args: format!("api repos/{forja}/pulls/{}", numero.get()),
            detalle: "PR sin título verificable".to_string(),
        });
    }
    let head = Sha::nuevo(head_sha).map_err(Error::Id)?;
    Ok(PullIdentity {
        numero: numero.get(),
        repo: forja.to_string(),
        rama: head_ref.to_string(),
        head,
        titulo,
    })
}

/// The `_pulls` listing filter, over one already fetched page.
pub fn filtrar_abiertas(forja: &str, pagina: &Value) -> Result<Vec<PullResumida>, Error> {
    let lista = pagina.as_array().ok_or_else(|| Error::Forja {
        args: "api pulls".to_string(),
        detalle: "respuesta de PRs paginada inválida".to_string(),
    })?;
    let mut encontradas = Vec::new();
    for pr in lista {
        if !pr.is_object() {
            return Err(Error::Forja {
                args: "api pulls".to_string(),
                detalle: "PR sin objeto de datos".to_string(),
            });
        }
        if texto(pr.get("state")) == Some("closed")
            || pr
                .get("draft")
                .is_some_and(|d| d.as_bool().unwrap_or(false))
        {
            continue;
        }
        if texto(pr.get("base").and_then(|b| b.get("ref"))) != Some("main") {
            continue;
        }
        let numero = pr.get("number").and_then(Value::as_u64).unwrap_or(0);
        let head = pr.get("head").filter(|h| h.is_object());
        let url = texto(pr.get("html_url")).unwrap_or("");
        let head_sha = head.and_then(|h| texto(h.get("sha"))).unwrap_or("");
        let base_repo = texto(
            pr.get("base")
                .and_then(|b| b.get("repo"))
                .and_then(|r| r.get("full_name")),
        )
        .unwrap_or("");
        let (esquema, resto) = url.split_once("://").unwrap_or(("", ""));
        let (anfitrion, ruta) = resto.split_once('/').unwrap_or(("", ""));
        let valido = texto(pr.get("state")) == Some("open")
            && pr.get("draft").is_some_and(|d| d.as_bool() == Some(false))
            && numero >= 1
            && pr.get("title").is_some_and(|t| t.is_string())
            && !url.is_empty()
            && es_sha40(head_sha)
            && base_repo == forja
            && esquema == "https"
            && !anfitrion.is_empty()
            && ruta.trim_end_matches('/') == format!("{forja}/pull/{numero}");
        if !valido {
            return Err(Error::Forja {
                args: "api pulls".to_string(),
                detalle: "PR sin identidad, estado o repositorio verificable".to_string(),
            });
        }
        let rama = texto(head.and_then(|h| h.get("ref"))).unwrap_or("");
        encontradas.push(PullResumida {
            numero,
            rama: rama.to_string(),
            head: Sha::nuevo(head_sha).map_err(Error::Id)?,
            url: url.to_string(),
            titulo: texto(pr.get("title")).unwrap_or("").to_string(),
            actualizada: texto(pr.get("updated_at")).unwrap_or("").to_string(),
        });
    }
    Ok(encontradas)
}

/// The raw PR body, with the origin/forge agreement every read shares:
/// `identidad` and [`vista`] never gather twice.
fn leer(
    gh: &(impl GitHub + ?Sized),
    repo: &str,
    numero: u64,
) -> Result<(String, String, String), Error> {
    let origen = gh.repo_visto(repo).map_err(|detalle| Error::Forja {
        args: "config --get remote.origin.url".to_string(),
        detalle,
    })?;
    let forja = gh.nombre_forja(repo).map_err(|detalle| Error::Forja {
        args: "repo view".to_string(),
        detalle,
    })?;
    if !es_repositorio(&forja) || forja.to_lowercase() != origen.to_lowercase() {
        return Err(Error::Forja {
            args: "repo view".to_string(),
            detalle: "GitHub devolvió un repositorio distinto de origin".to_string(),
        });
    }
    let crudo = gh
        .api(repo, &format!("repos/{forja}/pulls/{numero}"))
        .map_err(|detalle| Error::Forja {
            args: format!("api repos/{forja}/pulls/{numero}"),
            detalle,
        })?;
    Ok((origen, forja, crudo))
}

/// Observed state of PR `numero`: open, or finished (merged or closed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vista {
    /// Exact head sha the forge reports.
    pub head: Sha,
    /// Still open: not merged and not closed.
    pub abierta: bool,
    /// The forge merged it (a closed PR with a merge is merged).
    pub mergeada: bool,
    /// Merge commit oid, when the forge reports it.
    pub merge: Option<String>,
}

/// The PR's state with the same origin/forge checks as [`identidad`], for
/// the paths that must tell an open PR from a finished one (the merge queue
/// row that finds its PR already merged). Read failures stay errors: the
/// caller decides whether doubt runs or stops.
pub fn vista(gh: &(impl GitHub + ?Sized), repo: &str, numero: u64) -> Result<Vista, Error> {
    let (_, forja, crudo) = leer(gh, repo, numero)?;
    let pr: Value = serde_json::from_str(&crudo).map_err(|_| Error::Forja {
        args: format!("api repos/{forja}/pulls/{numero}"),
        detalle: "respuesta de PR inválida".to_string(),
    })?;
    let merged = pr.get("merged").and_then(Value::as_bool).unwrap_or(false)
        || texto(pr.get("merged_at")).is_some_and(|m| !m.is_empty());
    let estado = texto(pr.get("state")).unwrap_or("");
    let head = texto(pr.get("head").and_then(|h| h.get("sha"))).unwrap_or("");
    let head = Sha::nuevo(head.to_string()).map_err(Error::Id)?;
    Ok(Vista {
        head,
        abierta: !merged && estado == "open",
        mergeada: merged,
        merge: texto(pr.get("merge_commit_sha"))
            .filter(|s| es_sha40(s))
            .map(str::to_string),
    })
}

/// Observed identity of PR `numero` against `main` (port of `pull_identity`).
pub fn identidad(
    gh: &(impl GitHub + ?Sized),
    repo: &str,
    numero: u64,
    require_open: bool,
) -> Result<PullIdentity, Error> {
    let (origen, forja, crudo) = leer(gh, repo, numero)?;
    validar_identidad(numero, &origen, &forja, &crudo, require_open)
}

/// One forge read of PR `numero`, with every field a registration photo
/// needs: the identity plus closed-without-merge and merged facts. One
/// read, one photo: re-asking `pulls/<n>` moments later for the state or
/// the merge commit would only spend a GitHub call on the same answer.
pub struct Observada {
    /// Validated identity of the PR.
    pub identidad: PullIdentity,
    /// Closed, not merged: `state` is `closed`, no `merged` and no
    /// `merged_at`.
    pub cerrada_sin_fusion: bool,
    /// The forge reports the PR merged (`merged_at` present).
    pub fundida: bool,
    /// Merge commit oid when the forge reports a valid one.
    pub merge: Option<String>,
}

/// [`Observada`] of PR `numero`: a single `pulls/<n>` read.
pub fn observada(
    gh: &(impl GitHub + ?Sized),
    repo: &str,
    numero: u64,
    require_open: bool,
) -> Result<Observada, Error> {
    let (origen, forja, crudo) = leer(gh, repo, numero)?;
    let identidad = validar_identidad(numero, &origen, &forja, &crudo, require_open)?;
    let pr: Value = serde_json::from_str(&crudo).unwrap_or(Value::Null);
    let cerrada_sin_fusion = texto(pr.get("state")) == Some("closed")
        && pr.get("merged") != Some(&Value::Bool(true))
        && pr.get("merged_at").is_none_or(Value::is_null);
    let fundida = texto(pr.get("merged_at")).is_some_and(|s| !s.is_empty());
    let merge = texto(pr.get("merge_commit_sha"))
        .filter(|s| es_sha40(s))
        .map(str::to_string);
    Ok(Observada {
        identidad,
        cerrada_sin_fusion,
        fundida,
        merge,
    })
}

/// Open PRs against `main` (port of `pulls`).
pub fn abiertas(
    gh: &(impl GitHub + ?Sized),
    repo: &str,
) -> Result<(String, Vec<PullResumida>), Error> {
    let origen = gh.repo_visto(repo).map_err(|detalle| Error::Forja {
        args: "config --get remote.origin.url".to_string(),
        detalle,
    })?;
    let forja = gh.nombre_forja(repo).map_err(|detalle| Error::Forja {
        args: "repo view".to_string(),
        detalle,
    })?;
    if !es_repositorio(&forja) || forja.to_lowercase() != origen.to_lowercase() {
        return Err(Error::Forja {
            args: "repo view".to_string(),
            detalle: "GitHub devolvió un repositorio distinto de origin o sin identidad válida"
                .to_string(),
        });
    }
    let crudo = gh
        .api_paginada(
            repo,
            &format!("repos/{forja}/pulls?state=open&base=main&per_page=100"),
        )
        .map_err(|detalle| Error::Forja {
            args: "api pulls".to_string(),
            detalle,
        })?;
    let paginas: Value = serde_json::from_str(&crudo).map_err(|_| Error::Forja {
        args: "api pulls".to_string(),
        detalle: "respuesta de PRs paginada inválida".to_string(),
    })?;
    let lista = paginas.as_array().ok_or_else(|| Error::Forja {
        args: "api pulls".to_string(),
        detalle: "respuesta de PRs paginada inválida".to_string(),
    })?;
    let mut todas = Vec::new();
    for pagina in lista {
        if !pagina.is_array() {
            return Err(Error::Forja {
                args: "api pulls".to_string(),
                detalle: "respuesta de PRs paginada inválida".to_string(),
            });
        }
        todas.extend(filtrar_abiertas(&forja, pagina)?);
    }
    Ok((forja, todas))
}

/// Opens the PR (`crear`, same URL parsing as the Python port).
pub fn crear(
    gh: &mut impl GitHub,
    repo: &str,
    base: &str,
    rama: &str,
    titulo: &str,
    cuerpo: &str,
) -> Result<u64, Error> {
    gh.crear_pr(repo, base, rama, titulo, cuerpo)
        .map_err(|detalle| Error::Forja {
            args: format!("pr create --base {base} --head {rama}"),
            detalle,
        })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use relay_core::testkit::github::FakeGitHub;

    fn identidad_cruda(numero: u64, rama: &str, sha: &str) -> String {
        format!(
            "{{\"number\":{numero},\"state\":\"open\",\"draft\":false,\"title\":\"T-1\",\
             \"html_url\":\"https://github.com/owner/app/pull/{numero}\",\
             \"base\":{{\"ref\":\"main\",\"repo\":{{\"full_name\":\"owner/app\"}}}},\
             \"head\":{{\"ref\":\"{rama}\",\"sha\":\"{sha}\",\"repo\":{{\"full_name\":\"owner/app\"}}}}}}"
        )
    }

    fn doble(numero: u64, rama: &str, sha: &str) -> FakeGitHub {
        FakeGitHub::default()
            .with("repo visto", Ok("owner/app"))
            .with("repo view", Ok("owner/app"))
            .with(
                &format!("api repos/owner/app/pulls/{numero}"),
                Ok(&identidad_cruda(numero, rama, sha)),
            )
    }

    #[test]
    fn identidad_observa_la_pr_abierta() {
        let gh = doble(7, "dev/x", &"a".repeat(40));
        let Ok(id) = identidad(&gh, "/repo", 7, true) else {
            panic!("el doble entrega identidad");
        };
        assert_eq!((id.numero, id.rama.as_str()), (7, "dev/x"));
        assert_eq!(id.head.as_str(), "a".repeat(40));
    }

    #[test]
    fn forja_distinta_de_origin_falla_cerrado() {
        let gh = FakeGitHub::default()
            .with("repo visto", Ok("owner/app"))
            .with("repo view", Ok("otra/app"));
        assert!(matches!(
            identidad(&gh, "/repo", 7, false),
            Err(Error::Forja { .. })
        ));
    }

    #[test]
    fn cerrada_con_require_open_se_rechaza() {
        let crudo = identidad_cruda(7, "dev/x", &"a".repeat(40)).replace("\"open\"", "\"closed\"");
        let gh = FakeGitHub::default()
            .with("repo visto", Ok("owner/app"))
            .with("repo view", Ok("owner/app"))
            .with("api repos/owner/app/pulls/7", Ok(&crudo));
        let Err(err) = identidad(&gh, "/repo", 7, true) else {
            panic!("la cerrada se rechaza");
        };
        assert!(err.to_string().contains("ya no está abierto"));
    }

    fn doble_vista(cuerpo: &str) -> FakeGitHub {
        FakeGitHub::default()
            .with("repo visto", Ok("owner/app"))
            .with("repo view", Ok("owner/app"))
            .with("api repos/owner/app/pulls/7", Ok(cuerpo))
    }

    #[test]
    fn vista_lee_abierta_mergeada_y_cerrada() {
        let head = "a".repeat(40);
        let merge = "b".repeat(40);
        for (cuerpo, abierta, mergeada, esperado) in [
            (
                format!(
                    "{{\"number\":7,\"state\":\"open\",\"merged\":false,\"merged_at\":null,\
                     \"merge_commit_sha\":null,\"head\":{{\"sha\":\"{head}\"}}}}"
                ),
                true,
                false,
                None,
            ),
            (
                format!(
                    "{{\"number\":7,\"state\":\"closed\",\"merged\":true,\
                     \"merged_at\":\"2026-12-21T00:00:00Z\",\"merge_commit_sha\":\"{merge}\",\
                     \"head\":{{\"sha\":\"{head}\"}}}}"
                ),
                false,
                true,
                Some(merge.clone()),
            ),
            (
                format!(
                    "{{\"number\":7,\"state\":\"closed\",\"merged\":false,\"merged_at\":null,\
                     \"merge_commit_sha\":null,\"head\":{{\"sha\":\"{head}\"}}}}"
                ),
                false,
                false,
                None,
            ),
        ] {
            let gh = doble_vista(&cuerpo);
            let Ok(v) = vista(&gh, "/repo", 7) else {
                panic!("vista de {cuerpo}");
            };
            assert_eq!(
                (v.abierta, v.mergeada, v.merge.as_deref()),
                (abierta, mergeada, esperado.as_deref()),
                "{cuerpo}"
            );
            assert_eq!(v.head.as_str(), head.as_str(), "{cuerpo}");
        }
        // A read failure stays an error: the caller decides.
        let gh = FakeGitHub::default()
            .with("repo visto", Ok("owner/app"))
            .with("repo view", Ok("owner/app"))
            .with("api repos/owner/app/pulls/7", Err("HTTP 502"));
        assert!(matches!(vista(&gh, "/repo", 7), Err(Error::Forja { .. })));
    }

    #[test]
    fn identidad_trae_el_titulo_y_rechaza_uno_vacio() {
        let gh = doble(7, "dev/x", &"a".repeat(40));
        let Ok(id) = identidad(&gh, "/repo", 7, false) else {
            panic!("el doble entrega identidad");
        };
        assert_eq!(id.titulo, "T-1");
        for ausente in ["null", "\"\"", "\"   \"", "123", "[]", "{}"] {
            let crudo = identidad_cruda(7, "dev/x", &"a".repeat(40))
                .replace("\"title\":\"T-1\"", &format!("\"title\":{ausente}"));
            let gh = FakeGitHub::default()
                .with("repo visto", Ok("owner/app"))
                .with("repo view", Ok("owner/app"))
                .with("api repos/owner/app/pulls/7", Ok(&crudo));
            let Err(err) = identidad(&gh, "/repo", 7, false) else {
                panic!("título {ausente} se rechaza");
            };
            assert!(
                err.to_string().contains("PR sin título verificable"),
                "{err}"
            );
        }
    }
}
