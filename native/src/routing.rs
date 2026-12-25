use super::*;
use crate::binding::Tag;
use input::Pt;

// Entries live only as long as a workspace. Don't store input text, screen
// pixels or titles. A receipt for PostMessage is not evidence of application state.
struct Entry {
    tag: Tag,
    root: H,
    bounds: Rect,
    at: Instant,
    route: Choice,
}
enum Choice {
    VerifiedField(V),
    AvoidContact,
    AvoidProvider,
}
#[derive(Default)]
pub struct Routes {
    history: HashMap<(H, &'static str), Entry>,
    verified: u32,
    reused: u32,
    avoided: u32,
}
impl Routes {
    pub fn reset(&mut self) {
        self.history.clear()
    }
    pub fn summary(&self) -> V {
        json!({"verified":self.verified,"reused":self.reused,"avoided":self.avoided})
    }
    fn remember(&mut self, child: H, key: &'static str, route: Choice) {
        if child == 0 {
            return;
        }
        let Ok(tag) = Tag::bind(child) else { return };
        self.history
            .retain(|_, e| e.at.elapsed().as_secs() < 180 && e.tag.live());
        if self.history.len() >= 48
            && let Some(k) = self
                .history
                .iter()
                .min_by_key(|(_, e)| e.at)
                .map(|(k, _)| *k)
        {
            self.history.remove(&k);
        }
        self.history.insert(
            (child, key),
            Entry {
                tag,
                root: root(child),
                bounds: client(child),
                at: Instant::now(),
                route,
            },
        );
    }
    fn known(&self, child: H, key: &'static str) -> Option<&Choice> {
        let entry = self.history.get(&(child, key))?;
        let ttl = match entry.route {
            Choice::VerifiedField(_) => 180,
            _ => 15,
        };
        (entry.tag.live()
            && entry.root == root(child)
            && entry.bounds == client(child)
            && entry.at.elapsed().as_secs() < ttl)
            .then_some(&entry.route)
    }
    pub fn remember_field(&mut self, field: &V, op: &str, result: &V, interfered: bool) {
        let child = num(field, "handle") as H;
        if child == 0 || result["effect"] != "verified" || interfered || !binding::enabled(child) {
            return;
        }
        let key = match op {
            "type" | "replace" => "edit",
            "toggle" => "toggle",
            _ => return,
        };
        // Keep only structural data. The provider resolves this field again
        // and checks its exact handle, role and bounds before delivery.
        let mut cache = field.clone();
        if let Some(m) = cache.as_object_mut() {
            m.remove("label");
            m.remove("state");
        }
        self.verified += 1;
        self.remember(child, key, Choice::VerifiedField(cache));
    }
    pub fn field(&mut self, child: H, key: &'static str) -> Option<V> {
        if let Some(Choice::VerifiedField(f)) = self.known(child, key) {
            let v = f.clone();
            self.reused += 1;
            return Some(v);
        }
        None
    }
    pub fn avoid_provider(&mut self, child: H) {
        self.remember(child, "provider", Choice::AvoidProvider)
    }
    pub fn avoid_touch(&mut self, child: H) {
        self.remember(child, "contact", Choice::AvoidContact)
    }
    pub fn prefer_messages(&mut self, child: H) -> bool {
        let avoid = matches!(self.known(child, "contact"), Some(Choice::AvoidContact));
        if avoid {
            self.avoided += 1
        }
        avoid
    }
    pub fn click(&mut self, h: H, child: H, at: Pt, fields: &V) -> Option<(V, &'static str)> {
        if matches!(self.known(child, "provider"), Some(Choice::AvoidProvider)) {
            self.avoided += 1;
            return None;
        }
        let b = client(h);
        let contains = |f: &V| {
            let r = bounds(f, b);
            r.valid() && r.inside(b) && r.contains(at.0, at.1)
        };
        if let Some(rows) = fields.as_array() {
            let mut hits = rows.iter().filter(|f| f["enabled"] == true && contains(f));
            if let Some(f) = hits.next() {
                if hits.next().is_some() {
                    return None;
                }
                let handle = num(f, "handle") as H;
                if handle != child
                    && !(handle == 0 && (child == h || input::pointer_surface(child)))
                {
                    return None;
                }
                let how = match text(f, "role") {
                    "button" => "invoke",
                    "toggle" => "toggle",
                    _ => return None,
                };
                return Some((f.clone(), how));
            }
        }
        if child == h {
            return None;
        }
        let cls = class(child).to_ascii_lowercase();
        if cls != "button" && !cls.starts_with("windowsforms10.button.") {
            return None;
        }
        if let Some(field) = self.field(child, "toggle").filter(contains) {
            return Some((field, "toggle"));
        }
        // No UIA walk for canvases. A read-only inspection of native buttons
        // can time out safely because no click has been requested yet.
        let Ok(inspect) = probe::query(h, "inspect", &V::Null, &V::Null, 1500) else {
            self.avoid_provider(child);
            return None;
        };
        let f = inspect["fields"]
            .as_array()?
            .iter()
            .find(|f| num(f, "handle") == child as i64 && f["enabled"] == true && contains(f))?;
        let op = match text(f, "role") {
            "button" => "invoke",
            "toggle" => "toggle",
            _ => return None,
        };
        Some((f.clone(), op))
    }
    /// The control at a point of a composition surface, which ignores posted input.
    pub fn surface(h: H, at: Pt) -> Option<(V, &'static str)> {
        let all = probe::query(h, "inspect", &V::Null, &V::Null, 4000).ok()?;
        let b = client(h);
        let f = all["fields"]
            .as_array()?
            .iter()
            .filter(|f| f["enabled"] == true && bounds(f, b).contains(at.0, at.1))
            .min_by_key(|f| {
                let r = bounds(f, b);
                r.w as i64 * r.h as i64
            })?;
        let has = |a: &str| f["actions"].as_array().is_some_and(|v| v.iter().any(|x| x == a));
        let how = ["toggle", "invoke", "choose"].into_iter().find(|a| has(a))?;
        Some((f.clone(), how))
    }
}
pub fn bounds(field: &V, client: Rect) -> Rect {
    let r = &field["bounds"];
    Rect {
        x: client.x + num(r, "x") as i32,
        y: client.y + num(r, "y") as i32,
        w: num(r, "width") as i32,
        h: num(r, "height") as i32,
    }
}
pub fn feedback(h: H, field: &V, work: bool) -> Option<Pt> {
    let b = client(h);
    let r = bounds(field, b);
    if !r.valid() || !r.inside(b) {
        return None;
    }
    let p = (r.x + r.w / 2, r.y + r.h / 2);
    hud::mark(p, true, work);
    Some(p)
}
pub fn unattempted(e: &V) -> bool {
    matches!(
        text(e, "code"),
        "paused"
            | "occupied_field"
            | "protected_field"
            | "invalid_value"
            | "unknown_field"
            | "stale_observation"
            | "target_changed"
            | "uia_unavailable"
            | "disabled_control"
    )
}
