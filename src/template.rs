//! App templates: `apps/<id>/manifest.toml` + `compose.yaml`.
//! Loading validates the manifest and lints the compose file (see the template spec).

#![allow(dead_code)] // manifest fields are consumed by upcoming UI, post-start and update code

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::Deserialize;

const RESERVED_VARS: &[&str] = &["INSTANCE_NAME"];

/// Catalog categories as `(slug, label)`, in the order the filter chips appear.
pub const CATEGORIES: &[(&str, &str)] = &[
    ("files", "Files & documents"),
    ("notes", "Notes & wikis"),
    ("reading", "Reading & bookmarks"),
    ("media", "Photos & media"),
    ("work", "Work & mail"),
    ("home", "Home & money"),
    ("monitoring", "Monitoring & alerts"),
    ("network", "Network & security"),
    ("dashboards", "Start pages"),
    ("web", "Web & dev"),
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub app: App,
    #[serde(default)]
    pub fields: Vec<Field>,
    #[serde(default)]
    pub secrets: Vec<Secret>,
    /// Variables computed from a `select` field (one choice, several app settings).
    #[serde(default)]
    pub derived: Vec<Derived>,
    /// How to make the running app send a test e-mail with its saved settings.
    #[serde(default)]
    pub mail_test: Option<MailTest>,
    #[serde(default)]
    pub services: Vec<Service>,
    #[serde(default)]
    pub post_start: Vec<PostStart>,
    /// Commands run once after an update that crosses `to_version`.
    #[serde(default)]
    pub migrations: Vec<Migration>,
    #[serde(default)]
    pub backup: Backup,
    #[serde(default)]
    pub update: Update,
    /// Host ports the app publishes on every network interface (not just loopback).
    /// Opt-in: the install form lists them and needs an explicit confirmation.
    #[serde(default)]
    pub lan_ports: Vec<LanPort>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanPort {
    pub port: u16,
    /// `tcp` or `udp`.
    pub protocol: String,
    /// What the port is for, shown in the install form (for example "DNS").
    pub label: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Slug from `CATEGORIES`; the Add an app page offers it as a filter chip. Optional for
    /// third-party templates (they then show only under "All").
    #[serde(default)]
    pub category: Option<String>,
    pub version: u32,
    #[serde(default)]
    pub homepage: Option<String>,
    /// https page with the upstream release notes; linked from the update preview.
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub needs_public_https: bool,
    /// Key of the field that holds the app's address. When the installer gives a public
    /// hostname, this field is set to `https://<hostname>` and hidden from the form.
    #[serde(default)]
    pub public_url_field: Option<String>,
    /// For apps that need no address setting but can still be published: shows the install
    /// form's "Public hostname" field without filling any variable. Implied by `public_url_field`.
    #[serde(default)]
    pub accepts_public_host: bool,
    /// One or two sentences shown at the top of the install form.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    String,
    Password,
    Int,
    Bool,
    Port,
    Url,
    Email,
    Select,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default = "yes")]
    pub required: bool,
    #[serde(default)]
    pub help: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    /// Can be changed after install from the app's Settings page. Only for values the
    /// running app reads from its environment on every start (not first-run bootstrap values).
    #[serde(default)]
    pub editable: bool,
    /// Heading of a collapsed section of the form; fields without one are always visible.
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailTest {
    pub service: String,
    /// Command in that service; `${TEST_EMAIL}` is the address typed by the user.
    pub run: Vec<String>,
    /// Field that must have a value before a test makes sense (the SMTP server).
    pub requires: String,
    /// Text the output must contain, for commands that exit 0 even when sending failed.
    #[serde(default)]
    pub success: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Derived {
    pub key: String,
    /// Key of the `select` field the value comes from.
    pub from: String,
    /// Value of the variable for each option of that field.
    pub values: BTreeMap<String, String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Secret {
    pub key: String,
    pub kind: SecretKind,
    #[serde(default = "default_len")]
    pub length: usize,
    #[serde(default)]
    pub reveal: bool,
    /// The app reads this value from its environment on every start, so a new value plus a
    /// restart really changes the password (unlike admin passwords applied only at first run).
    #[serde(default)]
    pub rotate: bool,
}

fn default_len() -> usize {
    32
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecretKind {
    Password,
    Hex,
    Argon2,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub name: String,
    #[serde(default)]
    pub main: bool,
    pub health: Health,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "source", rename_all = "lowercase", deny_unknown_fields)]
pub enum Health {
    Image,
    Panel {
        test: Vec<String>,
        #[serde(default)]
        interval: Option<String>,
        #[serde(default)]
        start_period: Option<String>,
    },
}

/// A command run (via `compose exec`) after updating an instance to a
/// template version `>= to_version`, when the instance was older than that.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Migration {
    pub to_version: u32,
    pub name: String,
    pub service: String,
    pub run: Vec<String>,
    #[serde(default)]
    pub user: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostStart {
    pub name: String,
    pub service: String,
    pub run: Vec<String>,
    #[serde(default)]
    pub user: Option<String>,
    /// Pull a value out of the command's stdout and show it once (not stored).
    #[serde(default)]
    pub capture: Option<Capture>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub label: String,
    /// Regex with exactly one capture group, matched against stdout.
    pub regex: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub dumps: Vec<Dump>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dump {
    pub service: String,
    pub run: Vec<String>,
    pub output: String,
    /// Command that reads the dump on stdin to restore it (via `compose exec`).
    #[serde(default)]
    pub restore: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    #[serde(default)]
    pub image_pins: Vec<String>,
    #[serde(default)]
    pub pre_update: Vec<String>,
    #[serde(default)]
    pub pinned_major: Vec<String>,
}

#[derive(Debug)]
pub struct Template {
    pub manifest: Manifest,
    pub compose: String,
    /// Optional `icon.svg` shown in the catalog and instance list.
    pub icon: Option<String>,
    /// `url@sha` of a pinned third-party source; None for bundled and local templates.
    pub source: Option<String>,
}

/// Parse and validate a template from its two files' contents.
pub fn parse(manifest: &str, compose: &str) -> Result<Template, String> {
    let manifest: Manifest = toml::from_str(manifest).map_err(|e| format!("manifest.toml: {e}"))?;
    validate(&manifest, compose)?;
    Ok(Template {
        manifest,
        compose: compose.to_string(),
        icon: None,
        source: None,
    })
}

/// Load and validate one template directory.
pub fn load(dir: &Path) -> Result<Template, String> {
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name))
            .map_err(|e| format!("{}: {name}: {e}", dir.display()))
    };
    let mut t = parse(&read("manifest.toml")?, &read("compose.yaml")?)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    t.icon = std::fs::read_to_string(dir.join("icon.svg")).ok();
    Ok(t)
}

/// Load every template under `root` (one sub-directory each), sorted by id.
pub fn load_all(root: &Path) -> Result<Vec<Template>, String> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            out.push(load(&path)?);
        }
    }
    out.sort_by(|a, b| a.manifest.app.id.cmp(&b.manifest.app.id));
    Ok(out)
}

/// Templates shipped inside the binary.
const BUNDLED: &[(&str, &str, &str)] = &[
    (
        include_str!("../apps/adguard-home/manifest.toml"),
        include_str!("../apps/adguard-home/compose.yaml"),
        include_str!("../apps/adguard-home/icon.svg"),
    ),
    (
        include_str!("../apps/custom/manifest.toml"),
        include_str!("../apps/custom/compose.yaml"),
        include_str!("../apps/custom/icon.svg"),
    ),
    (
        include_str!("../apps/ghost/manifest.toml"),
        include_str!("../apps/ghost/compose.yaml"),
        include_str!("../apps/ghost/icon.svg"),
    ),
    (
        include_str!("../apps/gitea/manifest.toml"),
        include_str!("../apps/gitea/compose.yaml"),
        include_str!("../apps/gitea/icon.svg"),
    ),
    (
        include_str!("../apps/vaultwarden/manifest.toml"),
        include_str!("../apps/vaultwarden/compose.yaml"),
        include_str!("../apps/vaultwarden/icon.svg"),
    ),
    (
        include_str!("../apps/uptime-kuma/manifest.toml"),
        include_str!("../apps/uptime-kuma/compose.yaml"),
        include_str!("../apps/uptime-kuma/icon.svg"),
    ),
    (
        include_str!("../apps/miniflux/manifest.toml"),
        include_str!("../apps/miniflux/compose.yaml"),
        include_str!("../apps/miniflux/icon.svg"),
    ),
    (
        include_str!("../apps/open-webui/manifest.toml"),
        include_str!("../apps/open-webui/compose.yaml"),
        include_str!("../apps/open-webui/icon.svg"),
    ),
    (
        include_str!("../apps/ntfy/manifest.toml"),
        include_str!("../apps/ntfy/compose.yaml"),
        include_str!("../apps/ntfy/icon.svg"),
    ),
    (
        include_str!("../apps/memos/manifest.toml"),
        include_str!("../apps/memos/compose.yaml"),
        include_str!("../apps/memos/icon.svg"),
    ),
    (
        include_str!("../apps/freshrss/manifest.toml"),
        include_str!("../apps/freshrss/compose.yaml"),
        include_str!("../apps/freshrss/icon.svg"),
    ),
    (
        include_str!("../apps/trilium/manifest.toml"),
        include_str!("../apps/trilium/compose.yaml"),
        include_str!("../apps/trilium/icon.svg"),
    ),
    (
        include_str!("../apps/bookstack/manifest.toml"),
        include_str!("../apps/bookstack/compose.yaml"),
        include_str!("../apps/bookstack/icon.svg"),
    ),
    (
        include_str!("../apps/paperless-ai/manifest.toml"),
        include_str!("../apps/paperless-ai/compose.yaml"),
        include_str!("../apps/paperless-ai/icon.svg"),
    ),
    (
        include_str!("../apps/paperless-ngx/manifest.toml"),
        include_str!("../apps/paperless-ngx/compose.yaml"),
        include_str!("../apps/paperless-ngx/icon.svg"),
    ),
    (
        include_str!("../apps/pi-hole/manifest.toml"),
        include_str!("../apps/pi-hole/compose.yaml"),
        include_str!("../apps/pi-hole/icon.svg"),
    ),
    (
        include_str!("../apps/roundcube/manifest.toml"),
        include_str!("../apps/roundcube/compose.yaml"),
        include_str!("../apps/roundcube/icon.svg"),
    ),
    (
        include_str!("../apps/grafana/manifest.toml"),
        include_str!("../apps/grafana/compose.yaml"),
        include_str!("../apps/grafana/icon.svg"),
    ),
    (
        include_str!("../apps/homepage/manifest.toml"),
        include_str!("../apps/homepage/compose.yaml"),
        include_str!("../apps/homepage/icon.svg"),
    ),
    (
        include_str!("../apps/immich/manifest.toml"),
        include_str!("../apps/immich/compose.yaml"),
        include_str!("../apps/immich/icon.svg"),
    ),
    (
        include_str!("../apps/jellyfin/manifest.toml"),
        include_str!("../apps/jellyfin/compose.yaml"),
        include_str!("../apps/jellyfin/icon.svg"),
    ),
    (
        include_str!("../apps/navidrome/manifest.toml"),
        include_str!("../apps/navidrome/compose.yaml"),
        include_str!("../apps/navidrome/icon.svg"),
    ),
    (
        include_str!("../apps/n8n/manifest.toml"),
        include_str!("../apps/n8n/compose.yaml"),
        include_str!("../apps/n8n/icon.svg"),
    ),
    (
        include_str!("../apps/nextcloud/manifest.toml"),
        include_str!("../apps/nextcloud/compose.yaml"),
        include_str!("../apps/nextcloud/icon.svg"),
    ),
    (
        include_str!("../apps/snappymail/manifest.toml"),
        include_str!("../apps/snappymail/compose.yaml"),
        include_str!("../apps/snappymail/icon.svg"),
    ),
    (
        include_str!("../apps/stirling-pdf/manifest.toml"),
        include_str!("../apps/stirling-pdf/compose.yaml"),
        include_str!("../apps/stirling-pdf/icon.svg"),
    ),
    (
        include_str!("../apps/syncthing/manifest.toml"),
        include_str!("../apps/syncthing/compose.yaml"),
        include_str!("../apps/syncthing/icon.svg"),
    ),
    (
        include_str!("../apps/wikijs/manifest.toml"),
        include_str!("../apps/wikijs/compose.yaml"),
        include_str!("../apps/wikijs/icon.svg"),
    ),
    (
        include_str!("../apps/wordpress/manifest.toml"),
        include_str!("../apps/wordpress/compose.yaml"),
        include_str!("../apps/wordpress/icon.svg"),
    ),
    (
        include_str!("../apps/actual-budget/manifest.toml"),
        include_str!("../apps/actual-budget/compose.yaml"),
        include_str!("../apps/actual-budget/icon.svg"),
    ),
    (
        include_str!("../apps/audiobookshelf/manifest.toml"),
        include_str!("../apps/audiobookshelf/compose.yaml"),
        include_str!("../apps/audiobookshelf/icon.svg"),
    ),
    (
        include_str!("../apps/kavita/manifest.toml"),
        include_str!("../apps/kavita/compose.yaml"),
        include_str!("../apps/kavita/icon.svg"),
    ),
    (
        include_str!("../apps/linkding/manifest.toml"),
        include_str!("../apps/linkding/compose.yaml"),
        include_str!("../apps/linkding/icon.svg"),
    ),
    (
        include_str!("../apps/listmonk/manifest.toml"),
        include_str!("../apps/listmonk/compose.yaml"),
        include_str!("../apps/listmonk/icon.svg"),
    ),
    (
        include_str!("../apps/silverbullet/manifest.toml"),
        include_str!("../apps/silverbullet/compose.yaml"),
        include_str!("../apps/silverbullet/icon.svg"),
    ),
    (
        include_str!("../apps/mealie/manifest.toml"),
        include_str!("../apps/mealie/compose.yaml"),
        include_str!("../apps/mealie/icon.svg"),
    ),
    (
        include_str!("../apps/homebox/manifest.toml"),
        include_str!("../apps/homebox/compose.yaml"),
        include_str!("../apps/homebox/icon.svg"),
    ),
    (
        include_str!("../apps/linkwarden/manifest.toml"),
        include_str!("../apps/linkwarden/compose.yaml"),
        include_str!("../apps/linkwarden/icon.svg"),
    ),
    (
        include_str!("../apps/nocodb/manifest.toml"),
        include_str!("../apps/nocodb/compose.yaml"),
        include_str!("../apps/nocodb/icon.svg"),
    ),
    (
        include_str!("../apps/planka/manifest.toml"),
        include_str!("../apps/planka/compose.yaml"),
        include_str!("../apps/planka/icon.svg"),
    ),
    (
        include_str!("../apps/beszel/manifest.toml"),
        include_str!("../apps/beszel/compose.yaml"),
        include_str!("../apps/beszel/icon.svg"),
    ),
    (
        include_str!("../apps/tandoor/manifest.toml"),
        include_str!("../apps/tandoor/compose.yaml"),
        include_str!("../apps/tandoor/icon.svg"),
    ),
    (
        include_str!("../apps/privatebin/manifest.toml"),
        include_str!("../apps/privatebin/compose.yaml"),
        include_str!("../apps/privatebin/icon.svg"),
    ),
    (
        include_str!("../apps/metabase/manifest.toml"),
        include_str!("../apps/metabase/compose.yaml"),
        include_str!("../apps/metabase/icon.svg"),
    ),
    (
        include_str!("../apps/etherpad/manifest.toml"),
        include_str!("../apps/etherpad/compose.yaml"),
        include_str!("../apps/etherpad/icon.svg"),
    ),
    (
        include_str!("../apps/umami/manifest.toml"),
        include_str!("../apps/umami/compose.yaml"),
        include_str!("../apps/umami/icon.svg"),
    ),
    (
        include_str!("../apps/docmost/manifest.toml"),
        include_str!("../apps/docmost/compose.yaml"),
        include_str!("../apps/docmost/icon.svg"),
    ),
    (
        include_str!("../apps/vikunja/manifest.toml"),
        include_str!("../apps/vikunja/compose.yaml"),
        include_str!("../apps/vikunja/icon.svg"),
    ),
    (
        include_str!("../apps/gotify/manifest.toml"),
        include_str!("../apps/gotify/compose.yaml"),
        include_str!("../apps/gotify/icon.svg"),
    ),
    (
        include_str!("../apps/kimai/manifest.toml"),
        include_str!("../apps/kimai/compose.yaml"),
        include_str!("../apps/kimai/icon.svg"),
    ),
    (
        include_str!("../apps/wallabag/manifest.toml"),
        include_str!("../apps/wallabag/compose.yaml"),
        include_str!("../apps/wallabag/icon.svg"),
    ),
    (
        include_str!("../apps/joplin/manifest.toml"),
        include_str!("../apps/joplin/compose.yaml"),
        include_str!("../apps/joplin/icon.svg"),
    ),
    (
        include_str!("../apps/radicale/manifest.toml"),
        include_str!("../apps/radicale/compose.yaml"),
        include_str!("../apps/radicale/icon.svg"),
    ),
    (
        include_str!("../apps/healthchecks/manifest.toml"),
        include_str!("../apps/healthchecks/compose.yaml"),
        include_str!("../apps/healthchecks/icon.svg"),
    ),
    (
        include_str!("../apps/seafile/manifest.toml"),
        include_str!("../apps/seafile/compose.yaml"),
        include_str!("../apps/seafile/icon.svg"),
    ),
    (
        include_str!("../apps/forgejo/manifest.toml"),
        include_str!("../apps/forgejo/compose.yaml"),
        include_str!("../apps/forgejo/icon.svg"),
    ),
    (
        include_str!("../apps/firefly-iii/manifest.toml"),
        include_str!("../apps/firefly-iii/compose.yaml"),
        include_str!("../apps/firefly-iii/icon.svg"),
    ),
    (
        include_str!("../apps/readeck/manifest.toml"),
        include_str!("../apps/readeck/compose.yaml"),
        include_str!("../apps/readeck/icon.svg"),
    ),
    (
        include_str!("../apps/karakeep/manifest.toml"),
        include_str!("../apps/karakeep/compose.yaml"),
        include_str!("../apps/karakeep/icon.svg"),
    ),
    (
        include_str!("../apps/homarr/manifest.toml"),
        include_str!("../apps/homarr/compose.yaml"),
        include_str!("../apps/homarr/icon.svg"),
    ),
    (
        include_str!("../apps/dashy/manifest.toml"),
        include_str!("../apps/dashy/compose.yaml"),
        include_str!("../apps/dashy/icon.svg"),
    ),
    (
        include_str!("../apps/wallos/manifest.toml"),
        include_str!("../apps/wallos/compose.yaml"),
        include_str!("../apps/wallos/icon.svg"),
    ),
    (
        include_str!("../apps/lubelogger/manifest.toml"),
        include_str!("../apps/lubelogger/compose.yaml"),
        include_str!("../apps/lubelogger/icon.svg"),
    ),
    (
        include_str!("../apps/changedetection/manifest.toml"),
        include_str!("../apps/changedetection/compose.yaml"),
        include_str!("../apps/changedetection/icon.svg"),
    ),
];

/// Bundled templates plus (optionally) a directory of extra or overriding ones.
pub fn catalog(extra_dir: Option<&Path>) -> Result<Vec<Template>, String> {
    let mut all = BUNDLED
        .iter()
        .map(|(m, c, i)| {
            parse(m, c).map(|mut t| {
                t.icon = Some((*i).to_string());
                t
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(dir) = extra_dir.filter(|d| d.is_dir()) {
        for t in load_all(dir)? {
            all.retain(|b| b.manifest.app.id != t.manifest.app.id);
            all.push(t);
        }
    }
    all.sort_by(|a, b| a.manifest.app.id.cmp(&b.manifest.app.id));
    Ok(all)
}

/// Does `compose` start a volume item with `${name...}`, i.e. is the setting a folder on the
/// server? Only for showing the password field; what is enforced is Docker's resolved model.
pub(crate) fn is_folder_var(compose: &str, name: &str) -> bool {
    compose.lines().any(|l| {
        let l = l.trim().trim_start_matches("- ").trim_matches(['"', '\'']);
        l.strip_prefix(&format!("${{{name}"))
            .is_some_and(|r| r.contains(':'))
    })
}

/// All `${NAME}` references in `text`.
pub(crate) fn var_refs(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        rest = &rest[i + 2..];
        if let Some(j) = rest.find('}') {
            out.push(&rest[..j]);
            rest = &rest[j + 1..];
        }
    }
    out
}

fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !k.starts_with(|c: char| c.is_ascii_digit())
}

pub fn validate(m: &Manifest, compose: &str) -> Result<(), String> {
    let id = &m.app.id;
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!("app.id {id:?} must match [a-z0-9-]+"));
    }

    if let Some(c) = &m.app.category
        && !CATEGORIES.iter().any(|(slug, _)| slug == c)
    {
        let known: Vec<&str> = CATEGORIES.iter().map(|(slug, _)| *slug).collect();
        return Err(format!(
            "app.category {c:?} must be one of: {}",
            known.join(", ")
        ));
    }

    if let Some(u) = &m.app.changelog
        && (!u.starts_with("https://")
            || u.len() > 200
            || u.chars()
                .any(|c| c.is_whitespace() || c.is_control() || "\"'<>`".contains(c)))
    {
        return Err(format!("app.changelog {u:?} must be a plain https:// URL"));
    }

    if let Some(k) = &m.app.public_url_field
        && !m
            .fields
            .iter()
            .any(|f| &f.key == k && matches!(f.kind, FieldType::Url | FieldType::String))
    {
        return Err(format!(
            "app.public_url_field {k} must name a url or string field"
        ));
    }

    // Names of every variable a template may reference, in definition order.
    let mut known: HashSet<&str> = RESERVED_VARS.iter().copied().collect();
    for f in &m.fields {
        if !valid_key(&f.key) {
            return Err(format!("field key {:?} must be UPPER_SNAKE_CASE", f.key));
        }
        if let Some(d) = &f.default {
            for r in var_refs(d) {
                if !known.contains(r) {
                    return Err(format!(
                        "field {}: default uses unknown or later variable ${{{r}}}",
                        f.key
                    ));
                }
            }
        }
        if f.editable
            && (f.kind == FieldType::Port
                || f.key == "INSTANCE_NAME"
                || m.app.public_url_field.as_deref() == Some(f.key.as_str()))
        {
            return Err(format!(
                "field {}: port, instance name and public URL fields cannot be editable",
                f.key
            ));
        }
        if f.kind == FieldType::Select && f.options.is_empty() {
            return Err(format!("field {}: select needs options", f.key));
        }
        if f.pattern.is_some() && !matches!(f.kind, FieldType::String | FieldType::Password) {
            return Err(format!(
                "field {}: pattern only applies to string/password",
                f.key
            ));
        }
        // A field may define a reserved variable (the form input for it).
        if !known.insert(&f.key) && !RESERVED_VARS.contains(&f.key.as_str()) {
            return Err(format!("duplicate variable {}", f.key));
        }
    }
    for d in &m.derived {
        let at = |msg: &str| format!("derived {}: {msg}", d.key);
        if !valid_key(&d.key) {
            return Err(at("key must be UPPER_SNAKE_CASE"));
        }
        let Some(from) = m
            .fields
            .iter()
            .find(|f| f.key == d.from && f.kind == FieldType::Select)
        else {
            return Err(at("from must name a select field"));
        };
        if d.values.len() != from.options.len()
            || !from.options.iter().all(|o| d.values.contains_key(o))
        {
            return Err(at("values need exactly one entry per option"));
        }
        if d.values
            .values()
            .any(|v| v.contains(['\n', '\r', '\'', '\\']))
        {
            return Err(at(
                "values must not contain quotes, backslashes or line breaks",
            ));
        }
        if !known.insert(&d.key) {
            return Err(format!("duplicate variable {}", d.key));
        }
    }
    for s in &m.secrets {
        if !valid_key(&s.key) {
            return Err(format!("secret key {:?} must be UPPER_SNAKE_CASE", s.key));
        }
        if s.rotate && !matches!(s.kind, SecretKind::Password) {
            return Err(format!("secret {}: rotate needs kind password", s.key));
        }
        if s.length < 16 {
            return Err(format!("secret {}: length must be at least 16", s.key));
        }
        if !known.insert(&s.key) {
            return Err(format!("duplicate variable {}", s.key));
        }
    }

    // Services: unique names, exactly one main, panel health needs a test.
    let mut names = HashSet::new();
    for s in &m.services {
        if !names.insert(s.name.as_str()) {
            return Err(format!("duplicate service {}", s.name));
        }
        if let Health::Panel { test, .. } = &s.health
            && test.is_empty()
        {
            return Err(format!("service {}: empty health test", s.name));
        }
    }
    if m.services.iter().filter(|s| s.main).count() != 1 {
        return Err("exactly one service must have main = true".into());
    }
    for h in &m.post_start {
        if !names.contains(h.service.as_str()) {
            return Err(format!(
                "post_start {}: unknown service {}",
                h.name, h.service
            ));
        }
        if h.run.is_empty() {
            return Err(format!("post_start {}: empty command", h.name));
        }
        if let Some(c) = &h.capture {
            let re = regex::Regex::new(&c.regex)
                .map_err(|e| format!("post_start {}: bad capture regex: {e}", h.name))?;
            if re.captures_len() != 2 {
                return Err(format!(
                    "post_start {}: capture regex needs exactly one group",
                    h.name
                ));
            }
        }
    }
    for g in &m.migrations {
        if !names.contains(g.service.as_str()) {
            return Err(format!(
                "migration {}: unknown service {}",
                g.name, g.service
            ));
        }
        if g.run.is_empty() {
            return Err(format!("migration {}: empty command", g.name));
        }
        if g.to_version < 2 || g.to_version > m.app.version {
            return Err(format!(
                "migration {}: to_version {} must be between 2 and the app version {}",
                g.name, g.to_version, m.app.version
            ));
        }
    }
    for d in &m.backup.dumps {
        if !names.contains(d.service.as_str()) {
            return Err(format!("backup dump: unknown service {}", d.service));
        }
        if d.run.is_empty() {
            return Err("backup dump: empty command".into());
        }
        if d.output.is_empty() || d.output.contains('/') || d.output.starts_with('.') {
            return Err(format!(
                "backup dump output {:?} must be a plain file name",
                d.output
            ));
        }
    }
    for p in &m.backup.paths {
        if p.is_empty()
            || p.starts_with('/')
            || p.split('/').any(|c| c.is_empty() || c == ".." || c == ".")
        {
            return Err(format!(
                "backup path {p:?} must be relative and inside the instance"
            ));
        }
        // The path becomes part of a `docker run -v` argument.
        if p.chars().any(|c| c == ':' || c.is_control()) {
            return Err(format!("backup path {p:?} has a character it cannot use"));
        }
    }

    // Variable references in post_start commands and health tests.
    let mut texts: Vec<&str> = Vec::new();
    for h in &m.post_start {
        texts.extend(h.run.iter().map(String::as_str));
    }
    for g in &m.migrations {
        texts.extend(g.run.iter().map(String::as_str));
    }
    for s in &m.services {
        if let Health::Panel { test, .. } = &s.health {
            texts.extend(test.iter().map(String::as_str));
        }
    }
    for t in texts {
        for r in var_refs(t) {
            if !known.contains(r) {
                return Err(format!("unknown variable ${{{r}}} in manifest command"));
            }
        }
    }

    if let Some(t) = &m.mail_test {
        if !m.services.iter().any(|s| s.name == t.service) {
            return Err(format!("mail_test: unknown service {:?}", t.service));
        }
        if !m.fields.iter().any(|f| f.key == t.requires) {
            return Err(format!("mail_test: unknown field {:?}", t.requires));
        }
        if !t.run.iter().any(|a| a.contains("${TEST_EMAIL}")) {
            return Err("mail_test: run must use ${TEST_EMAIL}".into());
        }
        for r in t.run.iter().flat_map(|a| var_refs(a)) {
            if r != "TEST_EMAIL" && !known.contains(r) {
                return Err(format!("unknown variable ${{{r}}} in manifest command"));
            }
        }
    }

    let mut seen = HashSet::new();
    for l in &m.lan_ports {
        if l.port == 0 || !matches!(l.protocol.as_str(), "tcp" | "udp") || l.label.trim().is_empty()
        {
            return Err(format!(
                "lan_ports {}/{}: needs a port, protocol tcp or udp, and a label",
                l.port, l.protocol
            ));
        }
        if !seen.insert((l.port, l.protocol.as_str())) {
            return Err(format!("lan_ports {}/{} listed twice", l.port, l.protocol));
        }
    }
    lint_compose(compose, &known, &names, &seen)
}

/// `53:53/udp` style item whose host port and protocol the manifest declares in `[[lan_ports]]`.
/// No host IP, no ranges, no variables: the exposed port is exactly what the form showed.
fn declared_lan_port(item: &str, lan: &HashSet<(u16, &str)>) -> bool {
    let (ports, proto) = item.split_once('/').unwrap_or((item, "tcp"));
    let mut parts = ports.split(':');
    let (Some(host), Some(target), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    digits(host) && digits(target) && host.parse::<u16>().is_ok_and(|h| lan.contains(&(h, proto)))
}

/// Line-based checks on the compose file. Not a YAML parser: the full structure
/// is validated later by `docker compose config`; this rejects the dangerous
/// and sloppy patterns early.
fn lint_compose(
    compose: &str,
    known: &HashSet<&str>,
    services: &HashSet<&str>,
    lan: &HashSet<(u16, &str)>,
) -> Result<(), String> {
    for r in var_refs(compose) {
        let name = r.split([':', '-', '?', '+']).next().unwrap_or(r);
        if !known.contains(name) {
            return Err(format!("compose.yaml: unknown variable ${{{r}}}"));
        }
    }
    let mut in_ports = false;
    let mut in_volumes = false;
    let mut compose_services = HashSet::new();
    for (n, raw) in compose.lines().enumerate() {
        let line = raw.trim();
        let at = |msg: &str| format!("compose.yaml:{}: {msg}", n + 1);
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        // Two-space-indented keys under `services:` are service names.
        if raw.starts_with("  ") && !raw.starts_with("   ") && line.ends_with(':') {
            compose_services.insert(line.trim_end_matches(':').to_string());
        }
        for bad in [
            "privileged:",
            "network_mode:",
            "docker.sock",
            "pid: host",
            "cap_add:",
        ] {
            if line.contains(bad) {
                return Err(at(&format!("{bad:?} is not allowed in templates")));
            }
        }
        if let Some(img) = line.strip_prefix("image:") {
            let img = img.trim();
            let tag = img
                .rsplit('/')
                .next()
                .unwrap_or(img)
                .split_once(':')
                .map(|(_, t)| t);
            if matches!(tag, None | Some("latest")) {
                return Err(at(&format!(
                    "image {img:?} must have a pinned tag (not latest)"
                )));
            }
        }
        if line == "ports:" {
            in_ports = true;
            in_volumes = false;
            continue;
        }
        if line == "volumes:" {
            in_volumes = true;
            in_ports = false;
            continue;
        }
        if let Some(item) = line.strip_prefix("- ") {
            let item = item.trim().trim_matches('"').trim_matches('\'');
            if in_ports && !item.starts_with("127.0.0.1:") && !declared_lan_port(item, lan) {
                return Err(at(
                    "published ports must bind 127.0.0.1 (or be declared in [[lan_ports]] as HOST:CONTAINER[/udp])",
                ));
            }
            if in_volumes {
                let src = item.split(':').next().unwrap_or("");
                if src.starts_with('/') || src.starts_with('~') || src.contains("..") {
                    return Err(at("bind mounts must be relative to the instance dir"));
                }
            }
        } else {
            in_ports = false;
            in_volumes = false;
        }
        // Literal credentials: any `*PASSWORD*`/`*SECRET*`/`*TOKEN*` env value must be a ${VAR}.
        if let Some((k, v)) = line.split_once(':') {
            let ku = k.to_ascii_uppercase();
            let v = v.trim().trim_matches('"');
            if (ku.contains("PASSWORD")
                || ku.contains("PASSWD")
                || ku.contains("SECRET")
                || ku.contains("TOKEN"))
                && !v.is_empty()
                && !v.starts_with("${")
            {
                return Err(at("secret-looking values must come from ${VAR}"));
            }
        }
    }
    for s in services {
        if !compose_services.contains(*s) {
            return Err(format!(
                "manifest service {s} is not defined in compose.yaml"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("apps")
    }

    #[test]
    fn embedded_catalog_matches_apps_dir_and_dir_overrides() {
        let ids: Vec<_> = catalog(None)
            .unwrap()
            .iter()
            .map(|t| t.manifest.app.id.clone())
            .collect();
        assert_eq!(
            ids,
            [
                "actual-budget",
                "adguard-home",
                "audiobookshelf",
                "beszel",
                "bookstack",
                "changedetection",
                "custom",
                "dashy",
                "docmost",
                "etherpad",
                "firefly-iii",
                "forgejo",
                "freshrss",
                "ghost",
                "gitea",
                "gotify",
                "grafana",
                "healthchecks",
                "homarr",
                "homebox",
                "homepage",
                "immich",
                "jellyfin",
                "joplin",
                "karakeep",
                "kavita",
                "kimai",
                "linkding",
                "linkwarden",
                "listmonk",
                "lubelogger",
                "mealie",
                "memos",
                "metabase",
                "miniflux",
                "n8n",
                "navidrome",
                "nextcloud",
                "nocodb",
                "ntfy",
                "open-webui",
                "paperless-ai",
                "paperless-ngx",
                "pi-hole",
                "planka",
                "privatebin",
                "radicale",
                "readeck",
                "roundcube",
                "seafile",
                "silverbullet",
                "snappymail",
                "stirling-pdf",
                "syncthing",
                "tandoor",
                "trilium",
                "umami",
                "uptime-kuma",
                "vaultwarden",
                "vikunja",
                "wallabag",
                "wallos",
                "wikijs",
                "wordpress"
            ]
        );
        // An on-disk template with the same id replaces the bundled one.
        let c = catalog(Some(&apps())).unwrap();
        assert_eq!(c.len(), 64);
    }

    #[test]
    fn bundled_templates_link_their_release_notes() {
        for t in catalog(None).unwrap() {
            let id = &t.manifest.app.id;
            match &t.manifest.app.changelog {
                Some(u) => assert!(u.starts_with("https://"), "{id}: {u}"),
                None => assert_eq!(id, "custom", "{id} has no changelog"),
            }
        }
        let mut t = catalog(None).unwrap().remove(2);
        t.manifest.app.changelog = Some("http://example.org/x".into());
        assert!(validate(&t.manifest, &t.compose).is_err());
        t.manifest.app.changelog = Some("https://example.org/x\" onclick=\"y".into());
        assert!(validate(&t.manifest, &t.compose).is_err());
        t.manifest.app.changelog = Some("https://example.org/releases".into());
        assert!(validate(&t.manifest, &t.compose).is_ok());
    }

    #[test]
    fn every_bundled_template_has_a_known_category() {
        for t in catalog(None).unwrap() {
            let id = &t.manifest.app.id;
            if id == "custom" {
                continue;
            }
            let c = t.manifest.app.category.as_deref();
            assert!(
                CATEGORIES.iter().any(|(slug, _)| Some(*slug) == c),
                "{id} has category {c:?}"
            );
        }
        // Every chip must hold at least one bundled app, else it is a dead filter.
        let all = catalog(None).unwrap();
        for (slug, _) in CATEGORIES {
            assert!(
                all.iter()
                    .any(|t| t.manifest.app.category.as_deref() == Some(*slug)),
                "no app in category {slug}"
            );
        }
        let mut t = all.into_iter().nth(2).unwrap();
        t.manifest.app.category = Some("nonsense".into());
        assert!(
            validate(&t.manifest, &t.compose)
                .unwrap_err()
                .contains("app.category")
        );
        t.manifest.app.category = None;
        assert!(validate(&t.manifest, &t.compose).is_ok());
    }

    /// n8n ran as root with its data mounted under `/home/node`, so it wrote to `/root` inside
    /// the container and nothing was backed up. A service told to run as root must not have its
    /// data mounted under another user's home.
    #[test]
    fn a_root_service_mounts_nothing_under_a_home_folder() {
        for app in load_all(&apps()).expect("bundled templates are valid") {
            let id = &app.manifest.app.id;
            let mut root = false;
            for line in app.compose.lines() {
                let t = line.trim();
                if line.starts_with("  ") && !line.starts_with("   ") && t.ends_with(':') {
                    root = false; // next service
                }
                if let Some(u) = t.strip_prefix("user:") {
                    let u = u.trim().trim_matches('"');
                    root = u == "root" || u == "0" || u.starts_with("0:");
                }
                assert!(
                    !(root && t.starts_with("- ") && t.contains(":/home/")),
                    "{id}: a service running as root mounts {t}"
                );
            }
        }
    }

    #[test]
    fn every_bundled_template_has_an_svg_icon() {
        for t in catalog(None).unwrap() {
            let svg = t.icon.unwrap_or_default();
            assert!(svg.starts_with("<svg"), "{} has no icon", t.manifest.app.id);
            assert!(
                !svg.contains("<script"),
                "{} icon has a script",
                t.manifest.app.id
            );
        }
    }

    #[test]
    fn bundled_templates_load() {
        let all = load_all(&apps()).expect("bundled templates are valid");
        let ids: Vec<_> = all.iter().map(|t| t.manifest.app.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "actual-budget",
                "adguard-home",
                "audiobookshelf",
                "beszel",
                "bookstack",
                "changedetection",
                "custom",
                "dashy",
                "docmost",
                "etherpad",
                "firefly-iii",
                "forgejo",
                "freshrss",
                "ghost",
                "gitea",
                "gotify",
                "grafana",
                "healthchecks",
                "homarr",
                "homebox",
                "homepage",
                "immich",
                "jellyfin",
                "joplin",
                "karakeep",
                "kavita",
                "kimai",
                "linkding",
                "linkwarden",
                "listmonk",
                "lubelogger",
                "mealie",
                "memos",
                "metabase",
                "miniflux",
                "n8n",
                "navidrome",
                "nextcloud",
                "nocodb",
                "ntfy",
                "open-webui",
                "paperless-ai",
                "paperless-ngx",
                "pi-hole",
                "planka",
                "privatebin",
                "radicale",
                "readeck",
                "roundcube",
                "seafile",
                "silverbullet",
                "snappymail",
                "stirling-pdf",
                "syncthing",
                "tandoor",
                "trilium",
                "umami",
                "uptime-kuma",
                "vaultwarden",
                "vikunja",
                "wallabag",
                "wallos",
                "wikijs",
                "wordpress"
            ]
        );
    }

    fn manifest(extra: &str) -> Manifest {
        toml::from_str(&format!(
            "[app]\nid=\"x\"\nname=\"X\"\nversion=1\n[[services]]\nname=\"web\"\nmain=true\nhealth={{source=\"image\"}}\n{extra}"
        ))
        .unwrap()
    }

    const OK: &str =
        "services:\n  web:\n    image: nginx:1.27\n    ports:\n      - \"127.0.0.1:8080:80\"\n";

    #[test]
    fn minimal_template_is_valid() {
        assert_eq!(validate(&manifest(""), OK), Ok(()));
    }

    #[test]
    fn public_url_field_must_name_a_url_or_string_field() {
        let mut m = manifest("");
        m.app.public_url_field = Some("NOPE".into());
        assert!(validate(&m, OK).unwrap_err().contains("public_url_field"));
    }

    #[test]
    fn editable_rejects_ports_name_and_public_url() {
        for (key, kind) in [("P", "port"), ("INSTANCE_NAME", "string")] {
            let m = manifest(&format!(
                "[[fields]]\nkey=\"{key}\"\nlabel=\"x\"\ntype=\"{kind}\"\ndefault=\"abcdefgh\"\neditable=true\n"
            ));
            assert!(validate(&m, OK).unwrap_err().contains("editable"), "{key}");
        }
        let mut m = manifest(
            "[[fields]]\nkey=\"U\"\nlabel=\"x\"\ntype=\"url\"\ndefault=\"http://a/\"\neditable=true\n",
        );
        m.app.public_url_field = Some("U".into());
        assert!(validate(&m, OK).unwrap_err().contains("editable"));
    }

    #[test]
    fn a_password_setting_can_be_edited() {
        let m = manifest(
            "[[fields]]\nkey=\"W\"\nlabel=\"x\"\ntype=\"password\"\nrequired=false\neditable=true\n",
        );
        validate(&m, OK).unwrap();
    }

    #[test]
    fn a_derived_variable_needs_a_select_and_a_value_per_option() {
        let select = "[[fields]]\nkey=\"S\"\nlabel=\"x\"\ntype=\"select\"\noptions=[\"a\",\"b\"]\n";
        let derived = |from: &str, values: &str| {
            manifest(&format!(
                "{select}[[derived]]\nkey=\"D\"\nfrom=\"{from}\"\nvalues={{ {values} }}\n"
            ))
        };
        validate(&derived("S", "a=\"1\", b=\"2\""), OK).unwrap();
        for bad in [derived("S", "a=\"1\""), derived("Z", "a=\"1\", b=\"2\"")] {
            assert!(validate(&bad, OK).unwrap_err().contains("derived"));
        }
    }

    #[test]
    fn rejects_unpinned_images() {
        for img in ["nginx", "nginx:latest"] {
            let c = OK.replace("nginx:1.27", img);
            assert!(
                validate(&manifest(""), &c).unwrap_err().contains("pinned"),
                "{img}"
            );
        }
    }

    #[test]
    fn rejects_public_ports_and_dangerous_options() {
        let m = manifest("");
        let cases = [
            OK.replace("127.0.0.1:8080:80", "8080:80"),
            OK.replace("    ports:", "    privileged: true\n    ports:"),
            OK.replace("    ports:", "    network_mode: host\n    ports:"),
            format!("{OK}    volumes:\n      - /var/run/docker.sock:/s\n"),
            format!("{OK}    volumes:\n      - /home:/h\n"),
            format!("{OK}    environment:\n      DB_PASSWORD: hunter2\n"),
        ];
        for c in cases {
            assert!(validate(&m, &c).is_err(), "should reject:\n{c}");
        }
    }

    #[test]
    fn lan_ports_only_when_declared_and_exact() {
        let lan = "[[lan_ports]]\nport = 53\nprotocol = \"udp\"\nlabel = \"DNS\"\n";
        let with = |item: &str| OK.replace("127.0.0.1:8080:80", item);
        let m = manifest(lan);
        assert_eq!(validate(&m, &with("53:53/udp")), Ok(()));
        // Undeclared protocol, port, host IP, range, variable, extra parts: all refused.
        for bad in [
            "53:53",
            "53:53/tcp",
            "54:53/udp",
            "0.0.0.0:53:53/udp",
            "5300-5310:53/udp",
            "${P}:53/udp",
            "53:53:53/udp",
            "53/udp",
        ] {
            assert!(validate(&m, &with(bad)).is_err(), "should reject {bad}");
        }
        // Without the manifest declaration the same port is refused.
        assert!(validate(&manifest(""), &with("53:53/udp")).is_err());
        // Bad declarations.
        for bad in [
            "[[lan_ports]]\nport = 53\nprotocol = \"icmp\"\nlabel = \"x\"\n",
            "[[lan_ports]]\nport = 53\nprotocol = \"udp\"\nlabel = \" \"\n",
            "[[lan_ports]]\nport = 0\nprotocol = \"udp\"\nlabel = \"x\"\n",
        ] {
            assert!(validate(&manifest(bad), OK).is_err(), "{bad}");
        }
        let dup = format!("{lan}{lan}");
        assert!(validate(&manifest(&dup), OK).unwrap_err().contains("twice"));
    }

    #[test]
    fn rejects_unknown_variables_and_services() {
        let c = format!("{OK}    environment:\n      A: ${{NOPE}}\n");
        assert!(validate(&manifest(""), &c).unwrap_err().contains("NOPE"));
        let m = manifest("[[post_start]]\nname=\"p\"\nservice=\"ghost\"\nrun=[\"true\"]\n");
        assert!(validate(&m, OK).unwrap_err().contains("ghost"));
    }

    #[test]
    fn rejects_bad_migrations() {
        for bad in [
            "service=\"ghost\"\nrun=[\"true\"]\nto_version=2\n",
            "service=\"web\"\nrun=[]\nto_version=2\n",
            "service=\"web\"\nrun=[\"true\"]\nto_version=1\n",
            "service=\"web\"\nrun=[\"true\"]\nto_version=99\n",
            "service=\"web\"\nrun=[\"${NOPE}\"]\nto_version=2\n",
        ] {
            let mut m = manifest(&format!("[[migrations]]\nname=\"m\"\n{bad}"));
            m.app.version = 3;
            assert!(validate(&m, OK).is_err(), "{bad}");
        }
        let mut m =
            manifest("[[migrations]]\nname=\"m\"\nservice=\"web\"\nrun=[\"true\"]\nto_version=3\n");
        m.app.version = 3;
        assert_eq!(validate(&m, OK), Ok(()));
    }

    #[test]
    fn rejects_bad_capture_regex() {
        for re in ["(", "no group", "(a)(b)"] {
            let m = manifest(&format!(
                "[[post_start]]\nname=\"p\"\nservice=\"web\"\nrun=[\"true\"]\ncapture={{label=\"L\", regex={re:?}}}\n"
            ));
            assert!(validate(&m, OK).is_err(), "{re}");
        }
    }

    #[test]
    fn rotate_needs_a_password_secret() {
        let m = manifest("[[secrets]]\nkey=\"S\"\nkind=\"hex\"\nlength=32\nrotate=true\n");
        assert!(validate(&m, OK).unwrap_err().contains("rotate"));
    }

    #[test]
    fn rejects_bad_backup_paths_and_short_secrets() {
        for bad in ["../etc", "data:/x"] {
            let m = manifest(&format!("[backup]\npaths=[{bad:?}]\n"));
            assert!(validate(&m, OK).is_err(), "{bad}");
        }
        let m = manifest("[[secrets]]\nkey=\"S\"\nkind=\"password\"\nlength=8\n");
        assert!(validate(&m, OK).is_err());
    }
}

#[cfg(test)]
mod fuzz {
    use super::*;
    use proptest::prelude::*;

    /// Edit a valid text: delete a span, insert junk, or duplicate a span (on char boundaries).
    fn mutate(text: &str, a: usize, b: usize, junk: &str, op: u8) -> String {
        let cs: Vec<char> = text.chars().collect();
        let (i, j) = (a % (cs.len() + 1), b % (cs.len() + 1));
        let (i, j) = (i.min(j), i.max(j));
        let head: String = cs[..i].iter().collect();
        let mid: String = cs[i..j].iter().collect();
        let tail: String = cs[j..].iter().collect();
        match op % 3 {
            0 => format!("{head}{tail}"),
            1 => format!("{head}{junk}{mid}{tail}"),
            _ => format!("{head}{mid}{mid}{tail}"),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Arbitrary text as manifest and compose: an Ok or an Err, never a panic.
        #[test]
        fn parse_never_panics_on_arbitrary_text(m in "\\PC{0,300}", c in "\\PC{0,300}") {
            let _ = parse(&m, &c);
        }

        /// Edited copies of every real template (manifest and compose): same guarantee, and
        /// anything that still parses must also satisfy `validate` again.
        #[test]
        fn parse_survives_edited_real_templates(
            which in any::<usize>(), edit_manifest in any::<bool>(),
            a in any::<usize>(), b in any::<usize>(), junk in "\\PC{0,8}", op in any::<u8>(),
        ) {
            let (_, man, comp) = BUNDLED[which % BUNDLED.len()];
            let (m, c) = if edit_manifest {
                (mutate(man, a, b, &junk, op), comp.to_string())
            } else {
                (man.to_string(), mutate(comp, a, b, &junk, op))
            };
            if let Ok(t) = parse(&m, &c) {
                prop_assert!(validate(&t.manifest, &t.compose).is_ok());
            }
        }
    }
}
