#![forbid(unsafe_code)]
//! Forge double for tests: `FakeGitHub` (RUST-62).

/// Scripted forge double (RUST-62): `responses` keys are the `gh`
/// invocation after the repo (`"api repos/o/a/pulls/7"`, `"pr view 7"`,
/// `"pr create --base main …"`); unknown calls fail closed, like a
/// broken network. Mirrors the receipts the RETRY-* seeds replay.
#[derive(Default)]
pub struct FakeGitHub {
    /// Command text to stdout (or `Err` text on failure).
    pub responses: std::collections::HashMap<String, Result<String, String>>,
    /// Closed PRs, in order (the `cerrar_pr` calls the test asserts).
    pub closed: Vec<u64>,
    /// `(number, comment)` of every `cerrar_pr` call, in order.
    pub comments: Vec<(u64, String)>,
    /// Created PRs, in order (`base`, `head`).
    pub created: Vec<(String, String)>,
    /// Next number handed out by `crear_pr` when unscripted.
    pub next: u64,
}

impl FakeGitHub {
    /// A scripted answer.
    pub fn with(mut self, args: &str, output: Result<&str, &str>) -> Self {
        self.responses.insert(
            args.to_string(),
            output.map(str::to_string).map_err(str::to_string),
        );
        self
    }

    fn lookup(&self, key: &str) -> Result<String, String> {
        match self.responses.get(key) {
            Some(Ok(output)) => Ok(output.clone()),
            Some(Err(detail)) => Err(detail.clone()),
            None => Err(format!("no response from the double: {key}")),
        }
    }
}

impl crate::entorno::GitHub for FakeGitHub {
    fn repo_visto(&self, _repo: &str) -> Result<String, String> {
        self.lookup("repo visto")
    }

    fn nombre_forja(&self, _repo: &str) -> Result<String, String> {
        self.lookup("repo view")
    }

    fn api(&self, _repo: &str, path: &str) -> Result<String, String> {
        self.lookup(&format!("api {path}"))
    }

    fn pr_view(&self, _repo: &str, number: u64) -> Result<String, String> {
        self.lookup(&format!("pr view {number}"))
    }

    fn crear_pr(
        &mut self,
        _repo: &str,
        base: &str,
        head: &str,
        _title: &str,
        _body: &str,
    ) -> Result<u64, String> {
        let key = format!("pr create --base {base} --head {head}");
        if let Some(response) = self.responses.get(&key) {
            return match response {
                Ok(output) => output
                    .trim()
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .parse::<u64>()
                    .map_err(|_| format!("unreadable PR number: {output}")),
                Err(detail) => Err(detail.clone()),
            };
        }
        self.created.push((base.to_string(), head.to_string()));
        let number = self.next;
        self.next += 1;
        Ok(number)
    }

    fn cerrar_pr(&mut self, _repo: &str, number: u64, comment: &str) -> Result<(), String> {
        let key = format!("pr close {number}");
        if let Some(response) = self.responses.get(&key) {
            return match response {
                Ok(_) => {
                    self.comments.push((number, comment.to_string()));
                    Ok(())
                }
                Err(detail) => Err(detail.clone()),
            };
        }
        self.closed.push(number);
        self.comments.push((number, comment.to_string()));
        Ok(())
    }

    fn comentar(&self, _repo: &str, number: u64, _text: &str) -> Result<(), String> {
        let key = format!("pr comment {number}");
        if self.responses.contains_key(&key) {
            return self.lookup(&key).map(|_| ());
        }
        Ok(())
    }
}
