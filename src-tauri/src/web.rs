//! Native browser windows that sit on top of a rectangle of the main window.

use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Pages cannot reach Tauri. They answer by navigating to `ter-page:`, which is caught and cancelled here.
const PAGE_SCRIPT: &str = include_str!("page.js");

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "do", content = "arg", rename_all = "lowercase")]
pub enum Act {
    Reload,
    Navigate(String),
    Pin(bool),
    Dom,
    Scrape(String),
    Click(u32),
    Type(u32, String),
}

#[derive(Default)]
pub struct Windows {
    places: Mutex<HashMap<String, Rect>>,
    /// One-time tokens for page content we asked for, so that pages cannot volunteer any.
    asked: Mutex<HashMap<String, String>>,
}

fn web_url(url: &str) -> Result<Url> {
    let url: Url = url.parse().with_context(|| format!("Invalid URL: {url}"))?;
    ensure!(matches!(url.scheme(), "http" | "https"), "Only http and https pages can be opened");
    Ok(url)
}

fn window(app: &AppHandle, label: &str) -> Result<WebviewWindow> {
    ensure!(label != "main", "not a page");
    app.get_webview_window(label).context("This page is not open in the native engine")
}

pub fn open(app: &AppHandle, label: &str, url: &str, rect: Rect) -> Result<()> {
    let url = web_url(url)?;
    let exists = app.get_webview_window(label).is_some();
    if exists {
        window(app, label)?.navigate(url)?;
    } else {
        ensure!(label != "main", "not a page");
        let main = app.get_webview_window("main").context("no main window")?;
        let (handle, id) = (app.clone(), label.to_string());
        let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
            .initialization_script(PAGE_SCRIPT)
            .on_navigation(move |url| {
                if url.scheme() == "ter-page" { answer(&handle, &id, url) }
                url.scheme() != "ter-page"
            })
            .visible(false);
        #[cfg(desktop)]
        let builder = builder.decorations(false).skip_taskbar(true).focused(false).parent(&main)?;
        builder.build()?;
    }
    place(app, label, Some(rect))
}

fn answer(app: &AppHandle, label: &str, url: &Url) {
    let query: HashMap<_, _> = url.query_pairs().collect();
    let get = |k: &str| query.get(k).map(|v| v.to_string()).unwrap_or_default();
    match url.path() {
        "menu" => {
            let place = app.state::<Windows>().places.lock().unwrap().get(label).copied();
            let Some(r) = place else { return };
            let at = |k: &str, origin: f64| origin + get(k).parse::<f64>().unwrap_or(0.0);
            let _ = app.emit("page-menu", json!({ "id": label, "x": at("x", r.x), "y": at("y", r.y) }));
        }
        "text" => {
            let asked = app.state::<Windows>().asked.lock().unwrap().remove(label);
            if asked.is_some_and(|token| token == get("token")) {
                // Escape sequences in a page must not reach a terminal.
                let text: String = get("text").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
                let _ = app.emit("page-text", json!({ "id": label, "text": text }));
            }
        }
        _ => {}
    }
}

/// Moves a page to `rect` (CSS pixels in the main window), or hides it.
pub fn place(app: &AppHandle, label: &str, rect: Option<Rect>) -> Result<()> {
    let places = &app.state::<Windows>().places;
    let page = window(app, label)?;
    let Some(r) = rect.filter(|r| r.width >= 1.0 && r.height >= 1.0) else {
        places.lock().unwrap().remove(label);
        return Ok(page.hide()?);
    };
    let shown = places.lock().unwrap().insert(label.into(), r).is_some();
    let main = app.get_webview_window("main").context("no main window")?;
    let (origin, scale) = (main.inner_position()?, main.scale_factor()?);
    let px = |v: f64| (v * scale).round() as i32;
    page.set_position(PhysicalPosition::new(origin.x + px(r.x), origin.y + px(r.y)))?;
    page.set_size(PhysicalSize::new(px(r.width) as u32, px(r.height) as u32))?;
    if !shown { page.show()? }
    Ok(())
}

/// Keeps pages in place after the main window moved.
pub fn follow(app: &AppHandle) {
    let places = app.state::<Windows>().places.lock().unwrap().clone();
    for (label, rect) in places {
        let _ = place(app, &label, Some(rect));
    }
}

pub fn close(app: &AppHandle, label: &str) -> Result<()> {
    app.state::<Windows>().places.lock().unwrap().remove(label);
    Ok(window(app, label)?.destroy()?)
}

pub fn act(app: &AppHandle, label: &str, act: Act) -> Result<()> {
    let page = window(app, label)?;
    let ask = |call: String| {
        let token = uuid::Uuid::new_v4().to_string();
        app.state::<Windows>().asked.lock().unwrap().insert(label.into(), token.clone());
        page.eval(format!("TerAgent.answer({}, {call})", json!(token)))
    };
    match act {
        Act::Reload => page.reload()?,
        Act::Navigate(url) => page.navigate(web_url(&url)?)?,
        Act::Pin(on) => page.set_always_on_top(on)?,
        Act::Dom => ask("TerAgent.dom()".into())?,
        Act::Scrape(selector) => ask(format!("TerAgent.scrape({})", json!(selector)))?,
        Act::Click(id) => page.eval(format!("TerAgent.click({id})"))?,
        Act::Type(id, text) => page.eval(format!("TerAgent.type({id}, {})", json!(text)))?,
    }
    Ok(())
}
