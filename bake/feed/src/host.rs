use std::path::PathBuf;

use anyhow::Result;

use crate::catalog::Client;
use crate::source::Live;

pub const LOCAL_BASE: &str = "http://127.0.0.1:7412";
const BASE_VAR: &str = "AGENTHAIL_API_URL";
const TOKEN_VAR: &str = "AGENTHAIL_API_TOKEN";
const DASHBOARD_TOKEN: &str = ".agenthail/dashboard.token";

// A file is read again on every resolve, so a daemon that rewrites its key is picked up by the next client.
#[derive(Clone, PartialEq, Eq)]
pub enum TokenSource {
    Given(String),
    File(PathBuf),
}

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TokenSource::Given(_) => f.write_str("Given"),
            TokenSource::File(path) => f.debug_tuple("File").field(path).finish(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub base: String,
    pub token: TokenSource,
    /// The core beside this app; none when the computer is another one.
    pub door: Option<PathBuf>,
}

impl Endpoint {
    pub fn new(base: &str, token: TokenSource) -> Self {
        Self { base: base.trim_end_matches('/').into(), token, door: None }
    }

    pub fn local() -> Result<Self> {
        match crate::computers::with(|book| book.current().map(crate::computers::Computer::endpoint)) {
            Some(paired) => paired.ok_or_else(|| anyhow::anyhow!("this phone isn't paired with a computer")),
            None => Self::local_from(|name| std::env::var(name).ok()),
        }
    }

    pub(crate) fn local_from(var: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let base = var(BASE_VAR).unwrap_or_else(|| LOCAL_BASE.into());
        let token = match var(TOKEN_VAR) {
            Some(token) => TokenSource::Given(token),
            None => TokenSource::File(dashboard_token_path(&var("HOME").ok_or(std::env::VarError::NotPresent)?)),
        };
        // Pointed at another service, the core beside this app is no part of it.
        let door = var("HOME").filter(|_| var(BASE_VAR).is_none()).map(|home| crate::core::door(&home));
        Ok(Self { door, ..Self::new(&base, token) })
    }

    pub fn token(&self) -> Result<String> {
        match &self.token {
            TokenSource::Given(token) => Ok(token.clone()),
            TokenSource::File(path) => Ok(std::fs::read_to_string(path)?.trim().to_string()),
        }
    }

    pub fn client(&self) -> Result<Client> {
        Ok(Client::new(&self.base, &self.token()?).by_way_of(self.door.clone()))
    }

    pub fn live(&self, session: String) -> Result<Live> {
        Ok(Live { base: self.base.clone(), token: self.token()?, session })
    }
}

struct Connection {
    endpoint: Option<Endpoint>,
    client: Option<Client>,
}

pub struct Hosts {
    list: Vec<Connection>,
}

impl Hosts {
    pub fn local() -> Self {
        Self { list: vec![Connection { endpoint: Endpoint::local().ok(), client: None }] }
    }

    pub fn at(endpoint: Endpoint) -> Self {
        Self { list: vec![Connection { endpoint: Some(endpoint), client: None }] }
    }

    pub fn endpoint(&self) -> Option<&Endpoint> {
        self.list.first()?.endpoint.as_ref()
    }

    pub fn client(&self) -> Option<&Client> {
        self.list.first()?.client.as_ref()
    }

    pub fn connected(&mut self, client: Client) {
        if let Some(first) = self.list.first_mut() {
            first.client = Some(client);
        }
    }
}

fn dashboard_token_path(home: &str) -> PathBuf {
    PathBuf::from(home).join(DASHBOARD_TOKEN)
}

pub fn dashboard_token() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let token = std::fs::read_to_string(dashboard_token_path(&home)).ok()?;
    Some(token.trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
