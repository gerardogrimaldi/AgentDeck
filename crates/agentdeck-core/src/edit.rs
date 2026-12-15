//! Generic edits by dotted path, used by `agentdeck set` and the MCP server.
//! `startup.restart=always`, `color=#ff0000`, `agent.flags=["--bare"]`, `tags+=web`.

use crate::model::*;
use anyhow::{bail, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};

/// What to change.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Set(String, String),
    Unset(String),
    Push(String, String),
}

/// Parse "a.b=v", "a.b+=v" or "a.b=" / "-a.b" (unset).
pub fn parse_op(s: &str) -> Result<Op> {
    if let Some(p) = s.strip_prefix('-') {
        return Ok(Op::Unset(p.trim().to_string()));
    }
    if let Some((k, v)) = s.split_once("+=") {
        return Ok(Op::Push(k.trim().to_string(), v.to_string()));
    }
    let (k, v) = s
        .split_once('=')
        .with_context(|| format!("'{s}' is not key=value"))?;
    if v.is_empty() {
        return Ok(Op::Unset(k.trim().to_string()));
    }
    Ok(Op::Set(k.trim().to_string(), v.to_string()))
}

/// The value as JSON if it parses (numbers, true/false, arrays, objects, "quoted"), else a string.
pub fn parse_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

pub fn apply<T: Serialize + DeserializeOwned>(item: &T, ops: &[Op]) -> Result<T> {
    let mut v = serde_json::to_value(item)?;
    for op in ops {
        match op {
            Op::Set(k, raw) => *slot(&mut v, k)? = parse_value(raw),
            Op::Unset(k) => unset(&mut v, k)?,
            Op::Push(k, raw) => {
                let s = slot(&mut v, k)?;
                if s.is_null() {
                    *s = Value::Array(Vec::new());
                }
                match s {
                    Value::Array(a) => a.push(parse_value(raw)),
                    _ => bail!("'{k}' is not a list"),
                }
            }
        }
    }
    serde_json::from_value(v).map_err(|e| anyhow::anyhow!("{e}"))
}

fn slot<'a>(v: &'a mut Value, path: &str) -> Result<&'a mut Value> {
    let mut cur = v;
    for part in path.split('.') {
        if part.is_empty() {
            bail!("bad path '{path}'");
        }
        if cur.is_null() {
            *cur = Value::Object(Map::new());
        }
        let obj = cur
            .as_object_mut()
            .with_context(|| format!("'{path}': '{part}' is inside a non-table value"))?;
        cur = obj.entry(part.to_string()).or_insert(Value::Null);
    }
    Ok(cur)
}

fn unset(v: &mut Value, path: &str) -> Result<()> {
    let (parent, last) = match path.rsplit_once('.') {
        Some((p, l)) => (Some(p), l),
        None => (None, path),
    };
    let target = match parent {
        Some(p) => slot(v, p)?,
        None => v,
    };
    if let Some(o) = target.as_object_mut() {
        o.remove(last);
    }
    Ok(())
}

/// Apply ops to a space (target without pane), a pane, or settings ("settings").
pub fn apply_to_target(cfg: &mut Config, target: &str, ops: &[Op]) -> Result<()> {
    if target == "settings" {
        cfg.settings = apply(&cfg.settings, ops)?;
        return Ok(());
    }
    let t: Target = target.parse().map_err(anyhow::Error::msg)?;
    let space = cfg
        .space_mut(&t.space)
        .with_context(|| format!("no space '{}'", t.space))?;
    match &t.pane {
        None => *space = apply(space, ops)?,
        Some(pid) => {
            let pane = space
                .panes
                .iter_mut()
                .find(|p| &p.id == pid)
                .with_context(|| format!("no pane '{pid}' in '{}'", t.space))?;
            *pane = apply(pane, ops)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_unset_push() {
        let mut cfg: Config =
            toml::from_str("[[spaces]]\nid='s'\n[[spaces.panes]]\nid='p'\ncommand=['x']").unwrap();
        let ops = [
            "startup.restart=always",
            "startup.max_restarts=9",
            "color=#ff0000",
            "startup.depends_on+=q",
            "name=API",
        ]
        .iter()
        .map(|s| parse_op(s).unwrap())
        .collect::<Vec<_>>();
        apply_to_target(&mut cfg, "s/p", &ops).unwrap();
        let p = cfg.space("s").unwrap().pane("p").unwrap();
        assert_eq!(p.startup.restart, Restart::Always);
        assert_eq!(p.startup.max_restarts, 9);
        assert_eq!(p.color.as_deref(), Some("#ff0000"));
        assert_eq!(p.startup.depends_on, vec!["q"]);
        assert_eq!(p.name.as_deref(), Some("API"));

        apply_to_target(&mut cfg, "s/p", &[parse_op("-color").unwrap()]).unwrap();
        assert!(cfg.space("s").unwrap().pane("p").unwrap().color.is_none());

        apply_to_target(
            &mut cfg,
            "s",
            &[parse_op("startup.autostart=true").unwrap()],
        )
        .unwrap();
        assert!(cfg.space("s").unwrap().startup.autostart);

        apply_to_target(
            &mut cfg,
            "settings",
            &[parse_op("startup.on_app_start=restore").unwrap()],
        )
        .unwrap();
        assert_eq!(cfg.settings.startup.on_app_start, OnAppStart::Restore);

        assert!(apply_to_target(
            &mut cfg,
            "s/p",
            &[parse_op("startup.restart=sometimes").unwrap()]
        )
        .is_err());
        assert!(apply_to_target(&mut cfg, "s/p", &[parse_op("nonsense=1").unwrap()]).is_err());
    }
}
