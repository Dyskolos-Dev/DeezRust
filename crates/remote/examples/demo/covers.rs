//! Covers for music that does not exist, drawn as SVG. The key of a cover says how to draw it:
//! `style-colour-colour-colour`.

pub fn draw(key: &str) -> Option<String> {
    let mut parts = key.split('-');
    let style = parts.next()?;
    let colours: Vec<String> = parts.map(|c| format!("#{c}")).collect();
    let hex = |c: &String| c.len() == 7 && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
    let [a, b, c] = &colours[..] else {
        return None;
    };
    if !colours.iter().all(hex) {
        return None;
    }
    let art = match style {
        "sun" => sun(a, b, c),
        "waves" => waves(a, b, c),
        "rings" => rings(a, b, c),
        "city" => city(a, b, c),
        "paper" => paper(a, b, c),
        "moon" => moon(a, b, c),
        "tiles" => tiles(a, b, c),
        "bloom" => bloom(a, b, c),
        "strings" => strings(a, b, c),
        "face" => face(a, b, c),
        _ => return None,
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="800" viewBox="0 0 400 400">{art}</svg>"#
    ))
}

fn gradient(id: &str, from: &str, to: &str) -> String {
    format!(
        r#"<defs><linearGradient id="{id}" x1="0" y1="0" x2="0" y2="1"><stop stop-color="{from}"/><stop offset="1" stop-color="{to}"/></linearGradient></defs>"#
    )
}

const ALL: &str = r#"<rect width="400" height="400""#;

/// A sun cut in slices, over the sea.
fn sun(sky: &str, night: &str, light: &str) -> String {
    let slices: String = (0..6)
        .map(|i| {
            let y = 205 + i * 17;
            format!(
                r#"<rect y="{y}" width="400" height="{}" fill="url(#g)"/>"#,
                3 + i * 2
            )
        })
        .collect();
    format!(
        r#"{}{}{ALL} fill="url(#g)"/><circle cx="200" cy="205" r="108" fill="url(#s)"/>{slices}<rect y="312" width="400" height="88" fill="{night}"/><path d="M0 312h400" stroke="{light}" stroke-opacity=".6" stroke-width="1.5"/>"#,
        gradient("g", night, sky),
        gradient("s", light, sky),
    )
}

fn waves(a: &str, b: &str, c: &str) -> String {
    let lines: String = (0..13)
        .map(|i| {
            let y = 70 + i * 24;
            let (up, down) = (y - 62 + i * 3, y + 58 - i * 4);
            format!(
                r#"<path d="M-20 {y}C70 {up} 130 {up} 200 {y}S330 {down} 420 {y}" fill="none" stroke="{c}" stroke-width="{}" stroke-opacity="{:.2}"/>"#,
                1 + i % 4 * 2,
                0.35 + f64::from(i) * 0.05,
            )
        })
        .collect();
    format!(r#"{}{ALL} fill="url(#g)"/>{lines}"#, gradient("g", a, b))
}

fn rings(ground: &str, a: &str, b: &str) -> String {
    let rings: String = (0..8)
        .map(|i| {
            let colour = if i % 2 == 0 { a } else { b };
            format!(
                r#"<circle cx="292" cy="292" r="{}" fill="{colour}"/>"#,
                288 - i * 36
            )
        })
        .collect();
    format!(r#"{ALL} fill="{ground}"/>{rings}"#)
}

fn city(sky: &str, glow: &str, walls: &str) -> String {
    let towers: String = (0..11)
        .map(|i: i32| {
            let (x, height) = (i * 38 - 8, 90 + (i * 67) % 150);
            let windows: String = (0..height / 26)
                .map(|w| {
                    let lit = (i * 5 + w * 3) % 4 != 0;
                    let opacity = if lit { ".85" } else { ".12" };
                    format!(
                        r#"<rect x="{}" y="{}" width="6" height="9" fill="{glow}" fill-opacity="{opacity}"/><rect x="{}" y="{}" width="6" height="9" fill="{glow}" fill-opacity=".3"/>"#,
                        x + 8, 412 - height + w * 24, x + 21, 412 - height + w * 24
                    )
                })
                .collect();
            format!(r#"<rect x="{x}" y="{}" width="35" height="{height}" fill="{walls}"/>{windows}"#, 400 - height)
        })
        .collect();
    format!(
        r#"{}{ALL} fill="url(#g)"/>{towers}"#,
        gradient("g", sky, glow)
    )
}

/// Folded paper, on a white ground.
fn paper(ground: &str, ink: &str, accent: &str) -> String {
    format!(
        r#"{ALL} fill="{ground}"/><path d="M120 92h160l-80 116z" fill="{ink}"/><path d="M120 92l80 116-80 116z" fill="{accent}"/><path d="M280 92v232l-80-116z" fill="{ink}" fill-opacity=".72"/><path d="M120 324h160l-80-116z" fill="{ink}" fill-opacity=".3"/>"#
    )
}

/// Almost nothing, on black.
fn moon(ground: &str, light: &str, shade: &str) -> String {
    let stars: String = (0..26)
        .map(|i| {
            let (x, y) = ((i * 137) % 397, (i * 89) % 391);
            format!(
                r#"<circle cx="{x}" cy="{y}" r="{}" fill="{light}" fill-opacity=".5"/>"#,
                0.7 + f64::from(i % 3) * 0.5
            )
        })
        .collect();
    format!(
        r#"{ALL} fill="{ground}"/>{stars}<circle cx="200" cy="196" r="84" fill="{light}"/><circle cx="232" cy="178" r="80" fill="{shade}"/>"#
    )
}

fn tiles(a: &str, b: &str, c: &str) -> String {
    let tiles: String = (0..16)
        .map(|i| {
            let (x, y) = (i % 4 * 100, i / 4 * 100);
            let shape = match (i * 7 + i / 4) % 4 {
                0 => "M0 0h100a100 100 0 0 1-100 100z",
                1 => "M100 0v100h-100a100 100 0 0 1 100-100z",
                2 => "M0 0a50 50 0 0 0 100 0v100h-100z",
                _ => "M50 0a50 50 0 1 1 0 100a50 50 0 1 1 0-100z",
            };
            let (under, over) = match i % 3 {
                0 => (a, b),
                1 => (b, c),
                _ => (c, a),
            };
            format!(
                r#"<g transform="translate({x} {y})"><rect width="101" height="101" fill="{under}"/><path d="{shape}" fill="{over}"/></g>"#
            )
        })
        .collect();
    tiles
}

fn bloom(ground: &str, petal: &str, heart: &str) -> String {
    let petals: String = (0..12)
        .map(|i| {
            format!(
                r#"<ellipse cx="200" cy="106" rx="40" ry="96" fill="{petal}" fill-opacity=".42" transform="rotate({} 200 200)"/>"#,
                i * 30
            )
        })
        .collect();
    format!(r#"{ALL} fill="{ground}"/>{petals}<circle cx="200" cy="200" r="32" fill="{heart}"/>"#)
}

fn strings(a: &str, b: &str, c: &str) -> String {
    let lines: String = (0..34)
        .map(|i| {
            format!(
                r#"<path d="M{} -10L{} 410" stroke="{c}" stroke-opacity=".6" stroke-width="1.4"/>"#,
                i * 12,
                400 - i * 12
            )
        })
        .collect();
    format!(r#"{}{ALL} fill="url(#g)"/>{lines}"#, gradient("g", a, b))
}

/// A portrait, for the artists.
fn face(ground: &str, skin: &str, hair: &str) -> String {
    format!(
        r#"{}{ALL} fill="url(#g)"/><path d="M52 420c0-92 62-134 148-134s148 42 148 134z" fill="{hair}"/><path d="M168 236h64v58h-64z" fill="{skin}"/><path d="M168 292a32 26 0 0 0 64 0z" fill="{skin}"/><ellipse cx="200" cy="176" rx="68" ry="84" fill="{skin}"/><path d="M124 190c-14-96 34-128 80-128s92 34 74 130c-10-50-34-70-62-74-36 2-78 22-92 72z" fill="{hair}"/>"#,
        gradient("g", ground, hair)
    )
}
