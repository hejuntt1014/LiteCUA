use super::*;
use jsonc_parser::common::Ranged;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
pub fn licenses() -> R {
    let dir = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| err("invalid_home"))?
        .join("LiteCUA/notices")
        .join(env!("CARGO_PKG_VERSION"));
    fs::create_dir_all(&dir).map_err(sys)?;
    for (name, body) in [
        ("LICENSE.txt", include_str!("../../LICENSE")),
        #[cfg(litedisplay)]
        ("LiteDisplay-LICENSE.txt", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/LiteDisplay-LICENSE.txt"))),
        (
            "THIRD_PARTY_NOTICES.md",
            include_str!("../../THIRD_PARTY_NOTICES.md"),
        ),
        (
            "VirtualDrivers-LICENSE.txt",
            include_str!("../../work-screen/VirtualDrivers-LICENSE.txt"),
        ),
        (
            "Codicon-LICENSE.txt",
            include_str!("../../assets/codicon/LICENSE"),
        ),
        (
            "Tabler-LICENSE.txt",
            include_str!("../../assets/tabler/LICENSE"),
        ),
    ] {
        let file = dir.join(name);
        if !file.exists() {
            fs::File::create_new(file)
                .map_err(sys)?
                .write_all(body.as_bytes())
                .map_err(sys)?
        }
    }
    Ok(json!({"ok":true,"directory":dir}))
}
const SKILL: &str = include_str!("../../skills/litecua/SKILL.md");
fn section(s: &str, cmd: &str, yaml: bool, remove: bool) -> R<String> {
    let nl = if s.contains("\r\n") { "\r\n" } else { "\n" };
    let content = if yaml {
        format!(
            "- insert:\n    - id: mcp-litecua\n      name: '@deepseek-ai/dsh-mcp-client'\n      config:\n        serverName: litecua\n        transport: stdio\n        command: {cmd}\n        args: [\"mcp\"]"
        )
    } else {
        format!(
            "[mcp_servers.litecua]\ncommand = {cmd}\nargs = [\"mcp\"]\nstartup_timeout_sec = 30\ntool_timeout_sec = 90"
        )
    };
    let block = format!("# >>> LiteCUA\n{content}\n# <<< LiteCUA").replace('\n', nl);
    let clean = |v: &str| {
        v.lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()
    };
    if s.contains("# >>> LiteCUA") {
        if s.matches("# >>> LiteCUA").count() != 1 || !s.contains(&block) {
            return Err(err("configuration_modified"));
        }
        if !remove {
            return Ok(s.into());
        }
        let marker = block.clone() + nl;
        let mut left = s.replacen(if s.contains(&marker) { &marker } else { &block }, "", 1);
        if yaml && clean(&left).is_empty() {
            left += &format!("[]{nl}")
        }
        return Ok(left);
    }
    if remove {
        return Ok(s.into());
    }
    let mut start = s.to_owned();
    if yaml {
        let rest = clean(s);
        if rest == "[]" {
            start = s
                .lines()
                .filter(|l| l.trim() != "[]")
                .collect::<Vec<_>>()
                .join(nl)
        } else if !rest.is_empty()
            && (!rest.starts_with("- ")
                || rest.ends_with("...")
                || rest.to_lowercase().contains("litecua"))
        {
            return Err(err("config_conflict"));
        }
    } else {
        let doc = s.parse::<toml_edit::DocumentMut>().map_err(sys)?;
        if doc
            .get("mcp_servers")
            .is_some_and(|v| v.get("litecua").is_some() || !v.is_table())
        {
            return Err(err("config_conflict"));
        }
    }
    if !start.is_empty() && !start.ends_with('\n') {
        start += nl
    }
    start += &block;
    start += nl;
    if !yaml {
        start.parse::<toml_edit::DocumentMut>().map_err(sys)?;
    }
    Ok(start)
}
fn merge_json(s: &str, exe: &str, open: bool, remove: bool) -> R<String> {
    let input = if s.trim().is_empty() { "{}" } else { s };
    let ast =
        jsonc_parser::parse_to_ast(input, &Default::default(), &Default::default()).map_err(sys)?;
    let root = ast
        .value
        .as_ref()
        .and_then(|v| v.as_object())
        .ok_or_else(|| err("invalid_config"))?;
    let mut path = if open {
        vec!["mcp"]
    } else {
        vec!["mcpServers"]
    };
    let mut value = if open {
        json!({"type":"local","command":[exe,"mcp"]})
    } else {
        json!({"type":"stdio","command":exe,"args":["mcp"]})
    };
    if open {
        let group = root.get("mcp").and_then(|p| p.value.as_object());
        if group.is_none_or(|g| g.get("servers").is_some() || g.properties.is_empty()) {
            if group.is_some_and(|g| g.get("litecua").is_some()) {
                return Err(err("config_conflict"));
            }
            path.push("servers")
        } else {
            value["enabled"] = json!(true);
            value["timeout"] = json!(90000)
        }
    }
    path.push("litecua");
    let mut obj = root;
    let mut out = input.to_owned();
    for (i, k) in path.iter().enumerate() {
        if obj
            .properties
            .iter()
            .filter(|v| v.name.as_str() == *k)
            .count()
            > 1
        {
            return Err(err("config_conflict"));
        }
        if let Some(prop) = obj.get(k) {
            if i + 1 < path.len() {
                obj = prop
                    .value
                    .as_object()
                    .ok_or_else(|| err("invalid_config"))?;
                continue;
            }
            let old: V =
                jsonc_parser::parse_to_serde_value(prop.value.text(input), &Default::default())
                    .map_err(sys)?;
            if old != value {
                return Err(err("config_conflict"));
            }
            if !remove {
                return Ok(s.into());
            }
            let mut range = prop.range.start..prop.range.end;
            let rest = &input[range.end..];
            let left = &input[..range.start];
            if rest.trim_start().starts_with(',') {
                range.end += rest.find(',').unwrap() + 1
            } else if left.trim_end().ends_with(',') {
                range.start = left.rfind(',').unwrap()
            }
            out.replace_range(range, "");
        } else {
            if remove {
                return Ok(s.into());
            }
            for child in path[i + 1..].iter().rev() {
                value = json!({(*child):value})
            }
            let comma = if obj.properties.is_empty() { "" } else { "," };
            out.insert_str(obj.range.start + 1, &format!("\"{k}\": {value}{comma}"));
        }
        break;
    }
    let _: V = jsonc_parser::parse_to_serde_value(&out, &Default::default()).map_err(sys)?;
    Ok(out)
}
fn existing(p: &Path) -> R<Option<Vec<u8>>> {
    match fs::read(p) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(sys(e)),
    }
}
fn digest(b: &[u8]) -> String {
    format!("{:X}", Sha256::digest(b))
}
fn change(p: &Path, old: Option<&[u8]>, new: Option<&[u8]>) -> R<()> {
    if old == new {
        return Ok(());
    }
    if existing(p)?.as_deref() != old {
        return Err(err("modified"));
    }
    let Some(data) = new else {
        return fs::remove_file(p).map_err(sys);
    };
    let parent = p.parent().ok_or_else(|| err("invalid_path"))?;
    fs::create_dir_all(parent).map_err(sys)?;
    let tmp = parent.join(format!(".{}.tmp", id()));
    let mut file = fs::File::create_new(&tmp).map_err(sys)?;
    let result = file.write_all(data);
    drop(file);
    if let Err(e) = result.and_then(|_| fs::rename(&tmp, p)) {
        let _ = fs::remove_file(&tmp);
        return Err(sys(e));
    }
    Ok(())
}
struct App {
    home: PathBuf,
    isolated: bool,
    manifest: PathBuf,
    exe: PathBuf,
    state: V,
}
impl App {
    fn new(custom: Option<&String>) -> R<Self> {
        let home = custom
            .map(PathBuf::from)
            .or_else(|| env::var_os("USERPROFILE").map(PathBuf::from))
            .ok_or_else(|| err("invalid_home"))?;
        if !home.is_absolute() {
            return Err(err("invalid_home"));
        }
        let isolated = custom.is_some();
        let base = if isolated {
            home.join("AppData/Local")
        } else {
            env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .ok_or_else(|| err("invalid_home"))?
        }
        .join("LiteCUA");
        let manifest = base.join("integrations.json");
        let state = if let Some(data) = existing(&manifest)? {
            serde_json::from_slice(&data).map_err(sys)?
        } else {
            json!({"clients":{}})
        };
        if !state["clients"].is_object() {
            return Err(err("invalid_manifest"));
        }
        Ok(Self {
            home,
            isolated,
            manifest,
            exe: base.join("bin/LiteCUA.exe"),
            state,
        })
    }
    fn clients(&self) -> Vec<V> {
        let root = |k: &str, default: PathBuf| {
            env::var_os(k)
                .map(PathBuf::from)
                .filter(|p| !self.isolated && p.is_absolute())
                .unwrap_or(default)
        };
        let codex = root("CODEX_HOME", self.home.join(".codex"));
        let claude = root("CLAUDE_CONFIG_DIR", self.home.join(".claude"));
        let open = root(
            "OPENCODE_CONFIG_DIR",
            root("XDG_CONFIG_HOME", self.home.join(".config")).join("opencode"),
        );
        let dsh = root("DSH_HOME", self.home.join(".dsh"));
        let agents = self.home.join(".agents");
        let cl_config = if !self.isolated && env::var_os("CLAUDE_CONFIG_DIR").is_some() {
            claude.join(".claude.json")
        } else {
            self.home.join(".claude.json")
        };
        let op_config = root(
            "OPENCODE_CONFIG",
            open.join(if open.join("opencode.jsonc").exists() {
                "opencode.jsonc"
            } else {
                "opencode.json"
            }),
        );
        [("codex","Codex",&codex,codex.join("config.toml"),agents.clone()),("claude","Claude Code",&claude,cl_config,claude.clone()),("opencode","OpenCode",&open,op_config,agents.clone()),("dsh","DeepSeek Harness",&dsh,dsh.join("cordis.patch.yml"),root("DSH_AGENTS_HOME",agents))].into_iter().map(|(name,title,folder,config,skill)|{
 let detected=folder.exists()||config.exists()||!self.isolated&&env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|dir|["exe","cmd","ps1"].iter().any(|ext|dir.join(format!("{name}.{ext}")).is_file()));
 json!({"name":name,"title":title,"config":config,"skill":skill.join(r"skills\litecua\SKILL.md"),"installed":self.state["clients"].get(name).is_some(),"detected":detected})
 }).collect()
    }
    fn apply(&mut self, client: &V, op: &str, dry: bool) -> R<&'static str> {
        let name = text(client, "name");
        let remove = op == "uninstall";
        let known = client["installed"] == true;
        if !known && op != "install" {
            return Ok("not_installed");
        }
        let old = &self.state["clients"][name];
        if known && (old["skill"] != client["skill"] || old["config"] != client["config"]) {
            return Err(err("configuration_moved"));
        }
        let config = Path::new(text(client, "config"));
        let skill = Path::new(text(client, "skill"));
        let before = existing(config)?;
        let s = std::str::from_utf8(before.as_deref().unwrap_or_default()).map_err(sys)?;
        let (prefix, s) = if let Some(s) = s.strip_prefix('\u{feff}') {
            ("\u{feff}", s)
        } else {
            ("", s)
        };
        let cmd = self.exe.to_string_lossy().replace('\\', "/");
        let updated = match name {
            "codex" | "dsh" => section(s, &json!(cmd).to_string(), name == "dsh", remove)?,
            _ => merge_json(s, &cmd, name == "opencode", remove)?,
        };
        if !known && updated == s {
            return Err(err("config_conflict"));
        }
        let next_config =
            (before.is_some() || !remove).then(|| format!("{prefix}{updated}").into_bytes());
        let current = existing(skill)?;
        let rows = self.state["clients"].as_object().unwrap();
        let shared = rows
            .iter()
            .any(|(k, c)| k != name && c["skill"] == client["skill"]);
        let owned = current.as_ref().is_none_or(|v| {
            rows.values()
                .any(|c| c["skill"] == client["skill"] && c["digest"] == digest(v))
        });
        if !remove && !owned {
            return Err(err("custom_skill"));
        }
        let tick = char::from(96);
        let body = SKILL.replace(
            &format!("{tick}LiteCUA.exe help{tick}"),
            &format!("{tick}{} help{tick}", self.exe.display()),
        );
        let next_skill = if remove {
            if !owned || shared {
                current.as_deref()
            } else {
                None
            }
        } else {
            Some(body.as_bytes())
        };
        let manifest = existing(&self.manifest)?;
        let mut state = self.state.clone();
        if !remove {
            let build = fs::read(env::current_exe().map_err(sys)?).map_err(sys)?;
            let hash = digest(&build);
            let old = existing(&self.exe)?;
            if old
                .as_ref()
                .is_some_and(|b| digest(b) != hash && state["binary"] != digest(b))
            {
                return Err(err("binary_conflict"));
            }
            if !dry && old.as_deref() != Some(&build) {
                let saved = self.exe.with_extension(format!("{}.previous", id()));
                if old.is_some() {
                    fs::rename(&self.exe, &saved).map_err(sys)?
                }
                if let Err(e) = change(&self.exe, None, Some(&build)) {
                    if old.is_some() {
                        let _ = fs::rename(&saved, &self.exe);
                    }
                    return Err(e);
                }
                if old.is_some() {
                    let _ = fs::remove_file(saved);
                }
            }
            state["binary"] = json!(hash);
            state["clients"][name] = json!({"config":config,"skill":skill});
            for c in state["clients"].as_object_mut().unwrap().values_mut() {
                if c["skill"] == client["skill"] {
                    c["digest"] = json!(digest(body.as_bytes()))
                }
            }
        } else {
            state["clients"].as_object_mut().unwrap().remove(name);
        }
        if dry {
            return Ok(if remove {
                "would_remove"
            } else {
                "would_connect"
            });
        }
        change(config, before.as_deref(), next_config.as_deref())?;
        let result = change(skill, current.as_deref(), next_skill).and_then(|_| {
            let r = change(
                &self.manifest,
                manifest.as_deref(),
                Some(state.to_string().as_bytes()),
            );
            if r.is_err() {
                let _ = change(skill, next_skill, current.as_deref());
            }
            r
        });
        if let Err(e) = result {
            let _ = change(config, next_config.as_deref(), before.as_deref());
            return Err(e);
        }
        self.state = state;
        Ok(match (remove, owned, known) {
            (true, false, _) => "custom_skill_kept",
            (true, _, _) => "removed",
            (_, _, true) => "updated",
            _ => "connected",
        })
    }
}

pub fn run(a: &[String]) -> R {
    let custom = a
        .iter()
        .position(|v| v == "--home")
        .map(|i| a.get(i + 1).ok_or_else(|| err("invalid_home")))
        .transpose()?;
    let _mutex = unsafe {
        let m = ipc::Handle(CreateMutexW(
            null(),
            0,
            wide(r"Local\LiteCUA-Setup").as_ptr(),
        ));
        if m.0.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return Err(err("setup_busy"));
        }
        m
    };
    let mut app = App::new(custom)?;
    let clients = app.clients();
    let op = a[0].as_str();
    let dry = a.iter().any(|s| s == "--dry-run");
    if op == "clients" {
        return Ok(json!({"ok":true,"clients":clients}));
    }
    if op == "doctor" {
        return Ok(
            json!({"ok":true,"version":env!("CARGO_PKG_VERSION"),"engine":"2.0.23","windows":driver::build(),"clients":clients,"driver":display::diagnose(),"installed_executable":app.exe,"executable":env::current_exe().ok(),"busy":ipc::busy()}),
        );
    }
    let select = a.get(1).ok_or_else(|| err("no_clients"))?;
    let mut rows = vec![];
    let mut ok = true;
    for c in clients {
        if select != "all"
            && c["name"] != *select
            && !(select == "detected" && (flag(&c, "detected") || flag(&c, "installed")))
        {
            continue;
        }
        rows.push(match app.apply(&c,op,dry){
 Ok(status)=>json!({"ok":true,"client":c["name"],"status":status,"config":c["config"],"skill":c["skill"]}),
 Err(e)=>{ok=false;json!({"ok":false,"client":c["name"],"error":e["error"]})}
 })
    }
    if rows.is_empty() {
        return Err(err("no_clients"));
    }
    Ok(json!({"ok":ok,"dry_run":dry,"results":rows,"executable":app.exe}))
}
