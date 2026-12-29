//! The window itself.
use gtk::prelude::*;
use std::error::Error;
use std::io::{Read, Write};
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::unix::WindowExtUnix;
use tao::window::{Icon, WindowBuilder};
use wry::{
    NewWindowFeatures, NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtUnix,
    WebViewExtUnix,
};

/// What precedes the cookie's value on each line; `login_window.rs` in the app has the same.
const ARL_PREFIX: &str = "arl ";
const COOKIE_URL: &str = "https://www.deezer.com";
const CHECK_EVERY: Duration = Duration::from_millis(600);
/// The desktop groups the window with DeezRust's (see packaging: `deezrust.desktop`).
const APPLICATION_ID: &str = "deezrust";

/// The app closed our standard input.
struct Close;

/// Shows the window until the user or the app closes it.
pub fn run(title: &str) -> Result<(), Box<dyn Error>> {
    // With some drivers (NVIDIA's above all) WebKitGTK shows an empty window otherwise. Nothing
    // else runs yet, so the environment is ours to change.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    gtk::glib::set_prgname(Some(APPLICATION_ID));
    if gtk::init().is_err() {
        return Err("there is no display to open a window on".into());
    }
    let (start_url, cookie_url) = match debug_url() {
        Some(url) => (url.clone(), url),
        None => (format!("{COOKIE_URL}/login"), COOKIE_URL.to_owned()),
    };
    let event_loop = EventLoopBuilder::<Close>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = proxy.send_event(Close);
    });
    let window = WindowBuilder::new()
        .with_title(title)
        .with_window_icon(icon())
        .with_inner_size(LogicalSize::new(520.0, 800.0))
        .with_min_inner_size(LogicalSize::new(380.0, 480.0))
        .build(&event_loop)?;
    let parent = window.gtk_window().clone();
    let content = window.default_vbox().ok_or("the window has no content")?;
    let webview = WebViewBuilder::new()
        .with_incognito(true)
        .with_url(start_url)
        .with_new_window_req_handler(move |_url, features| {
            popup(&parent, &features).unwrap_or(NewWindowResponse::Deny)
        })
        .build_gtk(content)?;

    let mut last = String::new();
    let mut next_check = Instant::now() + CHECK_EVERY;
    event_loop.run(move |event, _, flow| {
        // The window lives as long as the loop.
        let _ = &window;
        match event {
            Event::UserEvent(Close)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *flow = ControlFlow::Exit;
                return;
            }
            _ => {}
        }
        if Instant::now() >= next_check {
            if let Some(arl) = arl(&webview, &cookie_url).filter(|arl| *arl != last) {
                last = arl;
                let mut out = std::io::stdout().lock();
                let written = writeln!(out, "{ARL_PREFIX}{last}").and_then(|()| out.flush());
                if written.is_err() {
                    // Nobody listens any more.
                    *flow = ControlFlow::Exit;
                    return;
                }
            }
            next_check = Instant::now() + CHECK_EVERY;
        }
        *flow = ControlFlow::WaitUntil(next_check);
    })
}

/// The `arl` cookie the page has now.
fn arl(webview: &WebView, url: &str) -> Option<String> {
    let cookies = webview.cookies_for_url(url).unwrap_or_default();
    let arl = cookies.into_iter().find(|c| c.name() == "arl")?;
    (!arl.value().is_empty()).then(|| arl.value().to_owned())
}

/// The window a page opens to log in with another account (Google, Facebook…). It belongs to
/// the same private session, and answers to the page that opened it.
fn popup(
    parent: &gtk::ApplicationWindow,
    features: &NewWindowFeatures,
) -> Option<NewWindowResponse> {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(&parent.title().unwrap_or_default());
    window.set_default_size(500, 640);
    window.set_transient_for(Some(parent));
    window.set_position(gtk::WindowPosition::CenterOnParent);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    window.add(&content);
    let view = WebViewBuilder::new()
        .with_related_view(features.opener.webview.clone())
        .build_gtk(&content)
        .ok()?;
    let webview = view.webview();
    // wry destroys the view when its page closes itself.
    let closing = window.clone();
    webview.connect_destroy(move |_| closing.close());
    // The view lives as long as its window.
    window.connect_destroy(move |_| {
        let _ = &view;
    });
    window.show_all();
    Some(NewWindowResponse::Create { webview })
}

/// The logo, for the title bar and the taskbar.
fn icon() -> Option<Icon> {
    let png = include_bytes!("../../../assets/brand/generated/icon-256.png");
    let rgba = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

/// Debug builds can open another page, to try the window against a local server.
fn debug_url() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("DEEZRUST_LOGIN_URL").ok()
    } else {
        None
    }
}
