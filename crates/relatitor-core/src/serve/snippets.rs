//! Connection strings and ready-made snippets for a served database, to copy
//! into Neo4j Browser, a driver or an MCP host (issue #332).
//!
//! Every snippet carries [`CREDENTIAL_PLACEHOLDER`] where the credential goes,
//! never the secret: the panel has its own control to copy the credential
//! (provisional). The served database is named [`SERVED_DATABASE`].

use super::{CREDENTIAL_PLACEHOLDER, LOOPBACK, SERVE_USER, SERVED_DATABASE, ServePlan, Surface};

/// What the panel offers to copy for a plan. A surface that is off has no
/// snippet. The MCP stdio host config needs no port, so it is always there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippets {
    /// `bolt://127.0.0.1:7687`.
    pub bolt_uri: Option<String>,
    /// The HTTP Query API endpoint, `http://127.0.0.1:7474/db/neo4j/query/v2`.
    pub http_endpoint: Option<String>,
    /// A `curl` request to the HTTP endpoint.
    pub http_curl: Option<String>,
    /// A Python snippet with the Neo4j driver, over Bolt.
    pub python: Option<String>,
    /// Neo4j Browser's connect URL for the Bolt surface (provisional).
    pub browser_url: Option<String>,
    /// An MCP host's JSON for the streamable HTTP surface.
    pub mcp_http: Option<String>,
    /// An MCP host's JSON that starts `relate serve --mcp stdio` itself,
    /// read-only. The host runs it, not the app.
    pub mcp_stdio: String,
}

impl Snippets {
    /// Every snippet that is there, with its title, in panel order.
    pub fn entries(&self) -> Vec<(&'static str, &str)> {
        [
            ("Bolt URI", self.bolt_uri.as_deref()),
            ("Neo4j Browser", self.browser_url.as_deref()),
            ("Python driver", self.python.as_deref()),
            ("HTTP Query API", self.http_endpoint.as_deref()),
            ("HTTP with curl", self.http_curl.as_deref()),
            ("MCP host (HTTP)", self.mcp_http.as_deref()),
            ("MCP host (stdio)", Some(self.mcp_stdio.as_str())),
        ]
        .into_iter()
        .filter_map(|(title, value)| value.map(|v| (title, v)))
        .collect()
    }
}

/// The snippets for `plan`; `name` names the server in an MCP host's config.
pub fn snippets(plan: &ServePlan, name: &str) -> Snippets {
    let host = LOOPBACK;
    let bolt = plan.port(Surface::Bolt);
    let http = plan.port(Surface::Http);
    let mcp = plan.port(Surface::Mcp);
    let bolt_uri = bolt.map(|p| format!("bolt://{host}:{p}"));
    let http_endpoint = http.map(|p| format!("http://{host}:{p}/db/{SERVED_DATABASE}/query/v2"));
    let http_curl = http_endpoint.as_ref().map(|url| {
        format!(
            "curl -u '{SERVE_USER}:{CREDENTIAL_PLACEHOLDER}' -H 'Content-Type: application/json' \
             -d '{{\"statement\": \"MATCH (n) RETURN count(n)\"}}' {url}"
        )
    });
    let python = bolt_uri.as_ref().map(|uri| {
        format!(
            "from neo4j import GraphDatabase\n\n\
             driver = GraphDatabase.driver(\"{uri}\", auth=(\"{SERVE_USER}\", \"{CREDENTIAL_PLACEHOLDER}\"))\n\
             records, _, _ = driver.execute_query(\"MATCH (n) RETURN count(n) AS nodes\", database_=\"{SERVED_DATABASE}\")\n\
             print(records[0][\"nodes\"])\n\
             driver.close()"
        )
    });
    let browser_url = bolt
        .map(|p| format!("https://browser.neo4j.io/?connectURL=bolt://{SERVE_USER}@{host}:{p}"));
    let key = json_string(name);
    let mcp_http = mcp.map(|p| {
        format!(
            "{{\n  \"mcpServers\": {{\n    {key}: {{\n      \"type\": \"http\",\n      \
             \"url\": \"http://{host}:{p}\",\n      \"headers\": {{ \"Authorization\": \
             \"Basic <base64 of {SERVE_USER}:{CREDENTIAL_PLACEHOLDER}>\" }}\n    }}\n  }}\n}}"
        )
    });
    let database = json_string(&plan.database.to_string_lossy());
    let mcp_stdio = format!(
        "{{\n  \"mcpServers\": {{\n    {key}: {{\n      \"command\": \"relate\",\n      \
         \"args\": [\"serve\", \"--database\", {database}, \"--mcp\", \"stdio\", \"--read-only\"]\n    \
         }}\n  }}\n}}"
    );
    Snippets {
        bolt_uri,
        http_endpoint,
        http_curl,
        python,
        browser_url,
        mcp_http,
        mcp_stdio,
    }
}

/// `text` as a JSON string, quotes included.
fn json_string(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}
