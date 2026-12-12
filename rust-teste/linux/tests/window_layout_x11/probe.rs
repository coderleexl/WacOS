//! Isolated native CLI for the production backend. Never auto-starts an X server.
#![forbid(unsafe_code)]

#[path = "../../src/window_layout.rs"]
#[allow(dead_code)] // This CLI exercises the native backend, not hover UI state.
mod window_layout;
#[path = "../../src/window_layout_x11.rs"]
mod window_layout_x11;

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use window_layout::{LayoutAction, RectI};
use window_layout_x11::{LayoutContext, LayoutOutcome, TargetHint, WindowIdentity};

fn rect(r: RectI) -> Value {
    json!([r.left, r.top, r.right, r.bottom])
}
fn identity(i: &WindowIdentity) -> Value {
    json!({"window":i.window,"root":i.root,"pid":i.pid,"title":i.title,
        "class":i.class,"client_leader":i.client_leader})
}
fn context(c: &LayoutContext) -> Value {
    json!({"target":identity(&c.target),"menu_workarea":rect(c.menu_workarea),
        "target_monitor":rect(c.target_monitor),"target_workarea":rect(c.target_workarea),
        "target_rect":rect(c.target_rect),"backend":format!("{:?}",c.backend)})
}
fn outcome(o: &LayoutOutcome) -> Value {
    json!({"success":o.succeeded(),"backend":format!("{:?}",o.backend),
        "activated":o.activated,"activation_error":o.activation_error,
        "placements":o.placements.iter().map(|p| json!({"target":identity(&p.target),
            "requested":rect(p.requested),"observed":p.observed.map(rect),
            "maximized":p.maximized,"error":p.error})).collect::<Vec<_>>()})
}
fn field_i32(v: &Value, key: &str) -> Result<i32, String> {
    v[key]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| format!("missing {key}"))
}
fn print(v: Value) {
    println!("{v}");
    io::stdout().flush().unwrap();
}
fn run() -> Result<(), String> {
    let display = std::env::var("DISPLAY").map_err(|_| "DISPLAY missing")?;
    if std::env::var("WACOS_LAYOUT_TEST_PRIVATE").as_deref() != Ok("1")
        || [":0", ":0.0", "unix:0", "unix:0.0"].contains(&display.as_str())
    {
        return Err(
            "This fixture requires an explicitly owned private display; :0 is forbidden".into(),
        );
    }
    let mut saved: Option<WindowIdentity> = None;
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        match v["command"].as_str() {
            Some("context") => {
                let hint = TargetHint {
                    pid: u32::try_from(field_i32(&v, "pid")?).map_err(|e| e.to_string())?,
                    title: v["title"].as_str().ok_or("missing title")?.into(),
                    client: RectI::new(
                        field_i32(&v, "left")?,
                        field_i32(&v, "top")?,
                        field_i32(&v, "right")?,
                        field_i32(&v, "bottom")?,
                    ),
                };
                match window_layout_x11::context(
                    &hint,
                    [field_i32(&v, "pointer_x")?, field_i32(&v, "pointer_y")?],
                ) {
                    Ok(c) => {
                        saved = Some(c.target.clone());
                        print(json!({"ok":true,"context":context(&c)}));
                    }
                    Err(e) => {
                        saved = None;
                        print(json!({"ok":false,"error":e}));
                    }
                }
            }
            Some("execute") => {
                let action = LayoutAction::from_id(field_i32(&v, "action")?)
                    .ok_or("invalid source action")?;
                let target = saved.as_ref().ok_or("context required before execute")?;
                match window_layout_x11::execute(target, action) {
                    Ok(o) => print(json!({"ok":true,"action":action.id(),"outcome":outcome(&o)})),
                    Err(e) => print(json!({"ok":false,"error":e})),
                }
            }
            Some("quit") => return Ok(()),
            _ => return Err("expected context/execute/quit".into()),
        }
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
