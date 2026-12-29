//! The Deezer login window: deezer.com's login page in an embedded WebView (WebView2).
//!
//! It runs in a process of its own (`deezrust --login-window`, see [`FLAG`]), because iced and
//! the WebView each want to own their thread's event loop, and so that a WebView problem cannot
//! take the app down. The two talk over pipes:
//!
//! - the window writes `arl <value>` on its standard output for each `arl` cookie it sees; the
//!   app tries it and keeps waiting when Deezer refuses it (visitors may get one before they
//!   log in);
//! - the app closes the window's standard input when it is done with it (or dies), and the
//!   window closes.
//!
//! The browsing session is private (InPrivate): nothing of it stays on disk, so logging out of
//! DeezRust really logs out.
//!
//! That is on Windows. On Linux the window is an executable of its own, `deezrust-login`
//! (crates/login), so that DeezRust does not need GTK nor WebKitGTK; it speaks the same way.

/// Command-line flag of the window's process; the window title follows.
#[cfg(windows)]
pub const FLAG: &str = "--login-window";
/// What precedes the cookie's value on each line the window writes.
pub const ARL_PREFIX: &str = "arl ";

/// Shows the window until the user or the app closes it.
#[cfg(windows)]
pub fn run(title: &str) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::WindowBuilder;
    use wry::{WebContext, WebViewBuilder};

    const COOKIE_URL: &str = "https://www.deezer.com";
    const CHECK_EVERY: Duration = Duration::from_millis(600);

    /// The app closed our standard input.
    struct Close;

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
        .with_window_icon(window_icon())
        .with_inner_size(LogicalSize::new(520.0, 800.0))
        .with_min_inner_size(LogicalSize::new(380.0, 480.0))
        .build(&event_loop)?;
    let mut context = WebContext::new(Some(data_dir()));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_incognito(true)
        .with_url(start_url)
        .build(&window)?;

    let mut last = String::new();
    let mut next_check = Instant::now() + CHECK_EVERY;
    event_loop.run(move |event, _, flow| {
        // The window and the WebView live as long as the loop.
        let _ = (&window, &context);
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
            // Set first: reading the cookies runs the event loop, and so this closure, again.
            next_check = Instant::now() + CHECK_EVERY;
            let arl = webview
                .cookies_for_url(&cookie_url)
                .unwrap_or_default()
                .into_iter()
                .find(|c| c.name() == "arl" && !c.value().is_empty());
            if let Some(arl) = arl.filter(|c| c.value() != last) {
                arl.value().clone_into(&mut last);
                let mut out = std::io::stdout().lock();
                let written = writeln!(out, "{ARL_PREFIX}{last}").and_then(|()| out.flush());
                if written.is_err() {
                    // Nobody listens any more.
                    *flow = ControlFlow::Exit;
                    return;
                }
            }
        }
        *flow = ControlFlow::WaitUntil(next_check);
    })
}

/// The logo, for the title bar and the taskbar.
#[cfg(windows)]
fn window_icon() -> Option<tao::window::Icon> {
    let png = include_bytes!("../../../assets/brand/generated/icon-256.png");
    let rgba = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    tao::window::Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

/// Where WebView2 keeps its files while the window is open.
#[cfg(windows)]
pub fn data_dir() -> std::path::PathBuf {
    dz_core::paths::cache_dir().join("login-webview")
}

/// Debug builds can open another page, to try the window against a local server.
#[cfg(windows)]
fn debug_url() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("DEEZRUST_LOGIN_URL").ok()
    } else {
        None
    }
}
