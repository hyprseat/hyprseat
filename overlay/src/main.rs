//! `hyprseat-overlay --title <seat> [--number <n>] [--colour <#rrggbb>] [--detail <text>]
//!                   [--output <name>]... [--seconds <n>]`
//!
//! Shows a seat's card (its number in its colour, its name, `detail` or the output's name under
//! it) in the middle of the outputs named, or of every output when none of them is there, for
//! `seconds` (5 by default, 1 to 30), and exits: which screen is which seat. It takes no input
//! (clicks go through it).
//!
//! `hyprseat-overlay --splash start|login|stop --title <seat> [--user <name>] [--number <n>]
//!                   [--colour <#rrggbb>] [--footer <text>] [--output <name>]... [--seconds <n>]`
//!
//! The seat's screen while its compositor comes and goes, in place of black: its number and
//! colour, its name, and what is happening ("Starting, giulia", "In a moment you can sign in",
//! "Bye, giulia"); the footer (the screen's name) with the time. `start` and `login` end by
//! themselves once the desktop or the login screen draws (a window or a layer of its own, in the
//! compositor's IPC), `stop` when the compositor ends; either at `seconds` at the latest (20 by
//! default).
//!
//! `hyprseat-overlay --drm-fd <fd> --title <name> [--detail <output>] [--seconds <n>]`
//!
//! The same card (its name; the output's, and that it is free) on a screen nobody drives, drawn straight on it through a DRM lease of it (the
//! descriptor `fd`, which `hyprseatd` hands it): a free screen shown so that it can be found. Off
//! again when it ends.
//!
//! A layer-shell client of the session it runs in: `hyprseatd` runs it in a seat's session, as the
//! seat's user; the app runs it itself for the screens of its own desktop. Its words come from the
//! app's catalogs, in the language its person chose in Hyprseat, else the system's.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

mod drm;
mod words;
use words::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Start,
    Login,
    Stop,
}

#[derive(Debug)]
struct Args {
    title: String,
    outputs: Vec<String>,
    seconds: u64,
    number: Option<u32>,
    colour: Option<Rgb>,
    detail: Option<String>,
    splash: Option<Phase>,
    user: Option<String>,
    footer: Option<String>,
    drm_fd: Option<i32>,
}

type Rgb = (f64, f64, f64);

fn colour(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .ok()
            .map(|b| b as f64 / 255.0)
    };
    Some((v(0)?, v(2)?, v(4)?))
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut a = Args {
        title: String::new(),
        outputs: Vec::new(),
        seconds: 0,
        number: None,
        colour: None,
        detail: None,
        splash: None,
        user: None,
        footer: None,
        drm_fd: None,
    };
    let mut seconds = None;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg}: a value is missing"));
        match arg.as_str() {
            "--title" => a.title = value()?,
            "--output" => a.outputs.push(value()?),
            "--seconds" => {
                seconds = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|s| (1..=30).contains(s))
                        .ok_or("--seconds: 1 to 30")?,
                )
            }
            "--number" => {
                a.number = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|n| (1..=99).contains(n))
                        .ok_or("--number: 1 to 99")?,
                )
            }
            "--colour" => a.colour = Some(colour(&value()?).ok_or("--colour: #rrggbb")?),
            "--detail" => a.detail = Some(value()?),
            "--user" => a.user = Some(value()?).filter(|u| !u.trim().is_empty()),
            "--footer" => a.footer = Some(value()?),
            "--drm-fd" => {
                a.drm_fd = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|f| *f > 2)
                        .ok_or("--drm-fd: a descriptor above 2")?,
                )
            }
            "--splash" => {
                a.splash = Some(match value()?.as_str() {
                    "start" => Phase::Start,
                    "login" => Phase::Login,
                    "stop" => Phase::Stop,
                    _ => return Err("--splash: start, login or stop".into()),
                })
            }
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    if a.title.trim().is_empty() {
        return Err("--title is missing".into());
    }
    if a.drm_fd.is_some() && a.splash.is_some() {
        return Err("--drm-fd shows the card, not a splash".into());
    }
    a.seconds = seconds.unwrap_or(if a.splash.is_some() { 20 } else { 5 });
    Ok(a)
}

/// What one screen shows.
#[derive(Clone, Debug)]
struct Look {
    title: String,
    line: String,
    number: Option<u32>,
    colour: Rgb,
    /// Under the card's name (the card), or at the bottom right before the time (the splash).
    detail: String,
    splash: bool,
    dots: bool,
}

/// Hyprseat's own primary: the main seat's colour, when no other is given.
const PRIMARY: Rgb = (0.733, 0.773, 0.933);
const BG: Rgb = (0.051, 0.055, 0.071);
const ON: Rgb = (0.905, 0.89, 0.945);
const ONV: Rgb = (0.72, 0.705, 0.765);
const LILAC: Rgb = (0.47, 0.36, 0.78);
/// The interface's surfaces (its own palette's c1 and c3): the card's, the ring's track.
const C1: Rgb = (0.078, 0.094, 0.129);
const C3: Rgb = (0.129, 0.153, 0.204);

fn look(a: &Args, output: &str) -> Look {
    let colour = a.colour.unwrap_or(PRIMARY);
    let user = a.user.as_deref();
    let (title, line) = match (a.splash, user) {
        (None, _) => (a.title.clone(), String::new()),
        (Some(Phase::Start), Some(u)) => {
            (a.title.clone(), tr("Starting, {user}").replace("{user}", u))
        }
        (Some(Phase::Start), None) => (a.title.clone(), tr("Starting")),
        (Some(Phase::Login), _) => (a.title.clone(), tr("In a moment you can sign in")),
        (Some(Phase::Stop), Some(u)) => (
            tr("Bye, {user}").replace("{user}", u),
            tr("{seat} is closing").replace("{seat}", &a.title),
        ),
        (Some(Phase::Stop), None) => (a.title.clone(), tr("Closing")),
    };
    let detail = match a.splash {
        None => a.detail.clone().unwrap_or_else(|| output.to_string()),
        Some(_) => a.footer.clone().unwrap_or_default(),
    };
    Look {
        title,
        line,
        number: a.number,
        colour,
        detail,
        splash: a.splash.is_some(),
        dots: matches!(a.splash, Some(Phase::Start | Phase::Login)),
    }
}

/// One output's surface.
struct Panel {
    layer: LayerSurface,
    look: Look,
    scale: i32,
    size: (u32, u32),
    /// The splash without its dots, to draw them over at each step.
    base: Option<cairo::ImageSurface>,
    dot: usize,
}

struct Overlay {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    panels: Vec<Panel>,
    started: Instant,
    /// How long it stays: the card's ring empties in it.
    seconds: f64,
    closed: bool,
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("hyprseat-overlay: {e}");
            return ExitCode::from(2);
        }
    };
    let r = match args.drm_fd {
        Some(fd) => run_drm(&args, fd),
        None => run(args),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprseat-overlay: {e}");
            ExitCode::FAILURE
        }
    }
}

type Found = (wl_output::WlOutput, String, (i32, i32), i32);

fn run(args: Args) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland session: {e}"))?;
    let (globals, mut queue) = registry_queue_init(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let layers =
        LayerShell::bind(&globals, &qh).map_err(|_| "the compositor has no layer shell")?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let pool = SlotPool::new(1 << 20, &shm).map_err(|e| e.to_string())?;
    let mut o = Overlay {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        shm,
        pool,
        panels: Vec::new(),
        started: Instant::now(),
        seconds: args.seconds as f64,
        closed: false,
    };
    // the outputs' names and sizes
    queue.roundtrip(&mut o).map_err(|e| e.to_string())?;
    queue.roundtrip(&mut o).map_err(|e| e.to_string())?;

    let all: Vec<Found> = o
        .outputs
        .outputs()
        .filter_map(|w| {
            let i = o.outputs.info(&w)?;
            let scale = i.scale_factor.max(1);
            let size = i.logical_size.or_else(|| {
                i.modes
                    .iter()
                    .find(|m| m.current)
                    .map(|m| (m.dimensions.0 / scale, m.dimensions.1 / scale))
            })?;
            Some((w, i.name.unwrap_or_default(), size, scale))
        })
        .collect();
    let named: Vec<Found> = all
        .iter()
        .filter(|(_, n, _, _)| args.outputs.contains(n))
        .cloned()
        .collect();
    let chosen = if named.is_empty() { all } else { named };
    if chosen.is_empty() {
        return Err("no output to show it on".into());
    }
    let nothing = Region::new(&compositor).map_err(|e| e.to_string())?;
    let splash = args.splash.is_some();
    for (w, name, (lw, lh), scale) in chosen {
        let surface = compositor.create_surface(&qh);
        let namespace = if splash {
            "hyprseat-splash"
        } else {
            "hyprseat-overlay"
        };
        let layer =
            layers.create_layer_surface(&qh, surface, Layer::Overlay, Some(namespace), Some(&w));
        let (lw, lh) = (lw.max(1) as u32, lh.max(1) as u32);
        let size = if splash {
            // the whole output, over the bars
            layer.set_anchor(Anchor::all());
            layer.set_exclusive_zone(-1);
            layer.set_size(0, 0);
            (lw, lh)
        } else {
            let s = card_size(lw, lh);
            layer.set_anchor(Anchor::empty());
            layer.set_size(s.0, s.1);
            s
        };
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_input_region(Some(nothing.wl_region()));
        let _ = layer.set_buffer_scale(scale as u32);
        layer.commit();
        o.panels.push(Panel {
            layer,
            look: look(&args, &name),
            scale,
            size,
            base: None,
            dot: 0,
        });
    }

    // at `seconds` at the latest; a starting splash as soon as what it stands for draws
    let seconds = args.seconds;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        std::process::exit(0);
    });
    if matches!(args.splash, Some(Phase::Start | Phase::Login)) {
        if let Some(sock) = hyprland_socket() {
            std::thread::spawn(move || {
                let first = Instant::now();
                loop {
                    std::thread::sleep(Duration::from_millis(250));
                    if drawn(&sock) {
                        // what draws needs a moment for its first frame; and never a flash
                        let left = Duration::from_millis(1200).saturating_sub(first.elapsed());
                        std::thread::sleep(left.max(Duration::from_millis(700)));
                        std::process::exit(0);
                    }
                }
            });
        }
    }
    while !o.closed {
        queue.blocking_dispatch(&mut o).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The card on a free screen, through a DRM lease of it, for `seconds`.
fn run_drm(args: &Args, fd: i32) -> Result<(), String> {
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: the descriptor hyprseatd handed us; ours from here on.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let screen =
        drm::screen(std::os::fd::AsFd::as_fd(&fd)).map_err(|e| format!("the lease: {e}"))?;
    let l = free_look(args);
    let seconds = args.seconds;
    drm::show(
        std::os::fd::AsFd::as_fd(&fd),
        &screen,
        |pixels, w, h, stride| {
            let img = paint_screen(&l, w, h)?;
            let (src, row) = (pixels_rgb(img, w, h)?, w as usize * 4);
            for (y, line) in src.chunks(row).enumerate() {
                let at = y * stride as usize;
                pixels[at..at + row].copy_from_slice(line);
            }
            Ok(())
        },
        || std::thread::sleep(Duration::from_secs(seconds)),
    )
}

/// A free screen's card: its name, and what it is (its output, free).
fn free_look(args: &Args) -> Look {
    let mut l = look(args, "");
    l.detail = match &args.detail {
        Some(d) => format!("{d} • {}", tr("free")),
        None => tr("A free screen"),
    };
    l
}

/// A whole screen of `w`×`h` pixels: the background, the card in its middle.
fn paint_screen(l: &Look, w: i32, h: i32) -> Result<cairo::ImageSurface, String> {
    let img = cairo::ImageSurface::create(cairo::Format::Rgb24, w, h).map_err(err)?;
    let cr = cairo::Context::new(&img).map_err(err)?;
    rgb(&cr, BG, 1.0);
    cr.paint().map_err(err)?;
    // as big as on a desktop at the scale such a screen usually has
    let scale = if w >= 3200 { 2 } else { 1 };
    let (cw, ch) = card_size((w / scale) as u32, (h / scale) as u32);
    let (cw, ch) = (cw as i32 * scale, ch as i32 * scale);
    let card = paint_card(l, cw, ch, 0.0)?;
    cr.set_source_surface(&card, ((w - cw) / 2) as f64, ((h - ch) / 2) as f64)
        .map_err(err)?;
    cr.paint().map_err(err)?;
    drop(cr);
    Ok(img)
}

/// The image's pixels as XRGB8888 rows of `w` (a dumb buffer's format).
fn pixels_rgb(img: cairo::ImageSurface, w: i32, h: i32) -> Result<Vec<u8>, String> {
    pixels(img, w, h)
}

/// The card's size on an output of `w`×`h` logical pixels.
fn card_size(w: u32, h: u32) -> (u32, u32) {
    let cw = (w as f64 * 0.26).min(h as f64 * 0.45).clamp(200.0, 640.0);
    (cw as u32, (cw * 0.92) as u32)
}

/// The compositor's IPC socket, when it is a Hyprland.
fn hyprland_socket() -> Option<std::path::PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let run = std::env::var_os("XDG_RUNTIME_DIR")?;
    let p = std::path::Path::new(&run)
        .join("hypr")
        .join(sig)
        .join(".socket.sock");
    p.exists().then_some(p)
}

fn ask(sock: &std::path::Path, what: &str) -> Option<String> {
    let mut s = UnixStream::connect(sock).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.write_all(what.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

/// Something other than us draws: a window, or a layer of the desktop's (a bar, a wallpaper).
fn drawn(sock: &std::path::Path) -> bool {
    let clients = ask(sock, "j/clients").unwrap_or_default();
    let layers = ask(sock, "j/layers").unwrap_or_default();
    something_drawn(&clients, &layers)
}

fn something_drawn(clients: &str, layers: &str) -> bool {
    if clients.contains("\"address\"") {
        return true;
    }
    layers.match_indices("\"namespace\"").any(|(i, k)| {
        let rest = layers[i + k.len()..].trim_start_matches([':', ' ', '"']);
        !rest.starts_with("hyprseat")
    })
}

impl Overlay {
    fn draw(&mut self, i: usize, qh: &QueueHandle<Self>) -> Result<(), String> {
        let p = &mut self.panels[i];
        let (w, h) = (p.size.0 as i32 * p.scale, p.size.1 as i32 * p.scale);
        let img = if p.look.splash {
            if p.base
                .as_ref()
                .is_none_or(|b| b.width() != w || b.height() != h)
            {
                p.base = Some(paint_splash(&p.look, w, h)?);
            }
            with_dots(p.base.as_ref().unwrap(), &p.look, p.dot)?
        } else {
            let rest = 1.0 - self.started.elapsed().as_secs_f64() / self.seconds;
            paint_card(&p.look, w, h, rest.clamp(0.0, 1.0))?
        };
        let pixels = pixels(img, w, h)?;
        let (buffer, canvas) = self
            .pool
            .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)
            .map_err(|e| e.to_string())?;
        put(&pixels, canvas);
        let p = &self.panels[i];
        let surface = p.layer.wl_surface();
        surface.damage_buffer(0, 0, w, h);
        // the dots step on, the card's ring empties
        if p.look.dots || !p.look.splash {
            surface.frame(qh, surface.clone());
        }
        buffer.attach_to(surface).map_err(|e| e.to_string())?;
        p.layer.commit();
        Ok(())
    }
}

/// `pixels` into the memory of a buffer, which comes in pieces of 64 bytes: for most sizes there is
/// some left over.
fn put(pixels: &[u8], canvas: &mut [u8]) {
    canvas[..pixels.len()].copy_from_slice(pixels);
}

fn err(e: cairo::Error) -> String {
    e.to_string()
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -90f64.to_radians(), 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, 90f64.to_radians());
    cr.arc(x + r, y + h - r, r, 90f64.to_radians(), 180f64.to_radians());
    cr.arc(x + r, y + r, r, 180f64.to_radians(), 270f64.to_radians());
    cr.close_path();
}

fn rgb(cr: &cairo::Context, c: Rgb, a: f64) {
    cr.set_source_rgba(c.0, c.1, c.2, a);
}

fn mix(a: Rgb, b: Rgb, w: f64) -> Rgb {
    (
        a.0 * w + b.0 * (1.0 - w),
        a.1 * w + b.1 * (1.0 - w),
        a.2 * w + b.2 * (1.0 - w),
    )
}

/// A soft round light of `c` at (x, y).
fn glow(cr: &cairo::Context, x: f64, y: f64, r: f64, c: Rgb, a: f64) -> Result<(), String> {
    let g = cairo::RadialGradient::new(x, y, 0.0, x, y, r);
    g.add_color_stop_rgba(0.0, c.0, c.1, c.2, a);
    g.add_color_stop_rgba(0.5, c.0, c.1, c.2, a * 0.35);
    g.add_color_stop_rgba(1.0, c.0, c.1, c.2, 0.0);
    cr.set_source(&g).map_err(err)?;
    cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
    cr.fill().map_err(err)
}

/// A rounded square of `c`, `side` wide, centred at (x, y) and blurred as CSS blurs (`blur` the
/// spread): layers whose sizes follow the bell curve, so its light fades softly; `a` inside.
#[allow(clippy::too_many_arguments)]
fn halo(
    cr: &cairo::Context,
    x: f64,
    y: f64,
    side: f64,
    r: f64,
    blur: f64,
    c: Rgb,
    a: f64,
) -> Result<(), String> {
    const LAYERS: i32 = 32;
    let each = 1.0 - (1.0 - a).powf(1.0 / LAYERS as f64);
    for k in 0..LAYERS {
        // the layer's edge at the quantile of the bell curve (its logistic likeness)
        let p = (LAYERS - k) as f64 / (LAYERS + 1) as f64;
        let half = side / 2.0 + blur * (p / (1.0 - p)).ln() / 1.702;
        if half <= 0.0 {
            continue;
        }
        rounded(
            cr,
            x - half,
            y - half,
            half * 2.0,
            half * 2.0,
            (r + half - side / 2.0).clamp(2.0, half),
        );
        rgb(cr, c, each);
        cr.fill().map_err(err)?;
    }
    Ok(())
}

const FONT: &str = "Rubik, Inter, Noto Sans, Sans";

fn font(weight: &str, px: f64) -> pango::FontDescription {
    let mut f = pango::FontDescription::from_string(&format!("{FONT} {weight}"));
    f.set_absolute_size(px * pango::SCALE as f64);
    f
}

/// `text` centred at (x, y) (`align` 0: its left at x; 1: its right), in `weight` at `px`, smaller
/// until it fits in `max` wide.
#[allow(clippy::too_many_arguments)]
fn text(
    cr: &cairo::Context,
    s: &str,
    weight: &str,
    mut px: f64,
    max: f64,
    x: f64,
    y: f64,
    align: f64,
) {
    let layout = pangocairo::functions::create_layout(cr);
    layout.set_text(s);
    loop {
        layout.set_font_description(Some(&font(weight, px)));
        let (_, ext) = layout.pixel_extents();
        if (ext.width() as f64) <= max || px < 8.0 {
            break;
        }
        px *= 0.92;
    }
    let (_, ext) = layout.pixel_extents();
    cr.move_to(
        x - ext.width() as f64 * align - ext.x() as f64,
        y - ext.height() as f64 / 2.0 - ext.y() as f64,
    );
    pangocairo::functions::show_layout(cr, &layout);
}

/// Hyprseat's mark (as the interface's `Logo`): two screens, the one in front in `front`; `side`
/// pixels, its top left at (x, y).
fn logo(
    cr: &cairo::Context,
    x: f64,
    y: f64,
    side: f64,
    back: Rgb,
    front: Rgb,
) -> Result<(), String> {
    let k = side / 22.0;
    cr.save().map_err(err)?;
    cr.translate(x, y);
    cr.scale(k, k);
    cr.set_line_width(1.6);
    // the one behind, hidden where the one in front is
    cr.save().map_err(err)?;
    cr.rectangle(0.0, 0.0, 22.0, 22.0);
    cr.rectangle(8.5, 8.5, 12.0, 9.0);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.clip();
    rounded(cr, 1.5, 4.5, 12.0, 9.0, 2.0);
    rgb(cr, back, 0.75);
    cr.stroke().map_err(err)?;
    cr.restore().map_err(err)?;
    rounded(cr, 8.5, 8.5, 12.0, 9.0, 2.0);
    rgb(cr, front, 0.75);
    cr.stroke().map_err(err)?;
    cr.restore().map_err(err)
}

/// "20:40", in the system's time zone.
fn clock() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as libc::time_t;
    // SAFETY: tm is plain data; both pointers are valid for the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
        return String::new();
    }
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// The splash's geometry on `w`×`h` pixels: the unit (a pixel of the mockup's 1280×720), the top
/// of the number's tile, the middle of the name.
fn layout(l: &Look, w: f64, h: f64) -> (f64, f64, f64) {
    let u = (h / 720.0).min(w / 1280.0);
    let top = h / 2.0 - 170.0 * u;
    let name_y = if l.number.is_some() {
        top + 220.0 * u
    } else {
        h / 2.0 - 30.0 * u
    };
    (u, top, name_y)
}

/// The splash, `w`×`h` pixels, without its dots.
fn paint_splash(l: &Look, w: i32, h: i32) -> Result<cairo::ImageSurface, String> {
    let img = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).map_err(err)?;
    let cr = cairo::Context::new(&img).map_err(err)?;
    let (wf, hf) = (w as f64, h as f64);
    let (u, top, name_y) = layout(l, wf, hf);
    let cx = wf / 2.0;
    rgb(&cr, BG, 1.0);
    cr.paint().map_err(err)?;
    glow(&cr, cx, hf * 0.36, wf * 0.55, l.colour, 0.13)?;
    glow(&cr, wf * 0.06, hf * 1.02, wf * 0.42, LILAC, 0.3)?;

    // the number, in a tile of the seat's colour
    if let Some(n) = l.number {
        let side = 130.0 * u;
        halo(
            &cr,
            cx,
            top + side / 2.0,
            168.0 * u,
            56.0 * u,
            30.0 * u,
            l.colour,
            0.65,
        )?;
        rounded(&cr, cx - side / 2.0, top, side, side, 36.0 * u);
        rgb(&cr, mix(l.colour, BG, 0.2), 1.0);
        cr.fill_preserve().map_err(err)?;
        cr.set_line_width(3.0 * u);
        rgb(&cr, l.colour, 0.75);
        cr.stroke().map_err(err)?;
        rgb(&cr, l.colour, 1.0);
        text(
            &cr,
            &n.to_string(),
            "Bold",
            64.0 * u,
            side * 0.8,
            cx,
            top + side / 2.0,
            0.5,
        );
    }
    rgb(&cr, ON, 1.0);
    text(&cr, &l.title, "Bold", 84.0 * u, wf * 0.86, cx, name_y, 0.5);
    rgb(&cr, ONV, 1.0);
    text(
        &cr,
        &l.line,
        "",
        24.0 * u,
        wf * 0.86,
        cx,
        name_y + 74.0 * u,
        0.5,
    );

    // Hyprseat, and the screen with the time
    let fy = hf - 43.0 * u;
    logo(&cr, 40.0 * u, fy - 11.0 * u, 22.0 * u, ON, PRIMARY)?;
    rgb(&cr, ON, 0.7);
    text(&cr, "Hyprseat", "", 15.0 * u, wf * 0.3, 72.0 * u, fy, 0.0);
    let right = [l.detail.clone(), clock()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" • ");
    text(&cr, &right, "", 15.0 * u, wf * 0.5, wf - 40.0 * u, fy, 1.0);
    drop(cr);
    Ok(img)
}

/// The splash with its three dots, `dot` the bright one.
fn with_dots(
    base: &cairo::ImageSurface,
    l: &Look,
    dot: usize,
) -> Result<cairo::ImageSurface, String> {
    let (w, h) = (base.width(), base.height());
    let img = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).map_err(err)?;
    let cr = cairo::Context::new(&img).map_err(err)?;
    cr.set_source_surface(base, 0.0, 0.0).map_err(err)?;
    cr.paint().map_err(err)?;
    if l.dots {
        let (wf, hf) = (w as f64, h as f64);
        let (u, _, name_y) = layout(l, wf, hf);
        for i in 0..3 {
            let on = i == dot % 3;
            rgb(&cr, l.colour, if on { 1.0 } else { 0.55 });
            let r = if on { 4.5 } else { 3.0 } * u;
            cr.arc(
                wf / 2.0 + (i as f64 - 1.0) * 20.0 * u,
                name_y + 133.0 * u,
                r,
                0.0,
                std::f64::consts::TAU,
            );
            cr.fill().map_err(err)?;
        }
    }
    drop(cr);
    Ok(img)
}

/// The card, `w`×`h` pixels.
fn paint_card(l: &Look, w: i32, h: i32, rest: f64) -> Result<cairo::ImageSurface, String> {
    let img = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).map_err(err)?;
    let cr = cairo::Context::new(&img).map_err(err)?;
    let (wf, hf) = (w as f64, h as f64);
    // the card's unit: its height is 344 of them (48 in, the ring 112, the name 64, the screen's
    // line 28, gaps of 22)
    let s = hf / 344.0;
    let b = 2.0 * s;
    rounded(&cr, b / 2.0, b / 2.0, wf - b, hf - b, 40.0 * s);
    rgb(&cr, C1, 0.88);
    cr.fill_preserve().map_err(err)?;
    cr.set_line_width(b);
    rgb(&cr, l.colour, if l.number.is_some() { 1.0 } else { 0.3 });
    cr.stroke().map_err(err)?;
    let cx = wf / 2.0;
    let Some(n) = l.number else {
        rgb(&cr, ON, 1.0);
        text(
            &cr,
            &l.title,
            "SemiBold",
            64.0 * s,
            wf * 0.86,
            cx,
            hf * 0.45,
            0.5,
        );
        rgb(&cr, ONV, 1.0);
        text(&cr, &l.detail, "", 20.0 * s, wf * 0.86, cx, hf * 0.68, 0.5);
        drop(cr);
        return Ok(img);
    };
    // the number in a ring that empties in the time the card stays
    let (ry, r) = (104.0 * s, 48.0 * s);
    cr.set_line_width(5.0 * s);
    cr.new_sub_path();
    cr.arc(cx, ry, r, 0.0, std::f64::consts::TAU);
    rgb(&cr, C3, 1.0);
    cr.stroke().map_err(err)?;
    if rest > 0.0 {
        let top = -std::f64::consts::FRAC_PI_2;
        cr.set_line_cap(cairo::LineCap::Round);
        cr.new_sub_path();
        cr.arc(cx, ry, r, top, top + std::f64::consts::TAU * rest);
        rgb(&cr, l.colour, 1.0);
        cr.stroke().map_err(err)?;
    }
    rgb(&cr, l.colour, 1.0);
    text(
        &cr,
        &n.to_string(),
        "SemiBold",
        52.0 * s,
        r * 1.6,
        cx,
        ry,
        0.5,
    );
    rgb(&cr, ON, 1.0);
    text(
        &cr,
        &l.title,
        "SemiBold",
        64.0 * s,
        wf * 0.86,
        cx,
        214.0 * s,
        0.5,
    );
    rgb(&cr, ONV, 1.0);
    text(&cr, &l.detail, "", 20.0 * s, wf * 0.86, cx, 282.0 * s, 0.5);
    drop(cr);
    Ok(img)
}

/// The image's pixels, ARGB premultiplied in the host's order (as `wl_shm`'s argb8888).
fn pixels(mut img: cairo::ImageSurface, w: i32, h: i32) -> Result<Vec<u8>, String> {
    img.flush();
    let stride = img.stride() as usize;
    let data = img.data().map_err(|e| e.to_string())?;
    let row = w as usize * 4;
    Ok(data
        .chunks(stride)
        .take(h as usize)
        .flat_map(|r| &r[..row])
        .copied()
        .collect())
}

impl CompositorHandler for Overlay {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    // the dots move on every 400 ms; the card's ring every 40
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        let Some(i) = self.panels.iter().position(|p| p.layer.wl_surface() == s) else {
            return;
        };
        let every = if self.panels[i].look.splash { 400 } else { 40 };
        let step = (self.started.elapsed().as_millis() / every) as usize;
        if self.panels[i].dot == step {
            s.frame(qh, s.clone());
            s.commit();
            return;
        }
        self.panels[i].dot = step;
        if let Err(e) = self.draw(i, qh) {
            eprintln!("hyprseat-overlay: {e}");
            self.closed = true;
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Overlay {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Overlay {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.panels.retain(|p| &p.layer != layer);
        self.closed = self.panels.is_empty();
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(i) = self.panels.iter().position(|p| &p.layer == layer) else {
            return;
        };
        let (cw, ch) = configure.new_size;
        if cw > 0 && ch > 0 {
            self.panels[i].size = (cw, ch);
        }
        if let Err(e) = self.draw(i, qh) {
            eprintln!("hyprseat-overlay: {e}");
            self.closed = true;
        }
    }
}

impl ShmHandler for Overlay {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_compositor!(Overlay);
delegate_output!(Overlay);
delegate_shm!(Overlay);
delegate_layer!(Overlay);
delegate_registry!(Overlay);

impl ProvidesRegistryState for Overlay {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Result<Args, String> {
        parse(a.iter().map(|s| s.to_string()))
    }

    /// The card on the screens there are, as big as it is on each.
    #[test]
    fn a_card_of_any_size_goes_into_its_buffer() {
        for (w, h) in [
            (1024, 768),
            (1366, 768),
            (1440, 900),
            (1920, 1080),
            (2560, 1440),
        ] {
            let (w, h) = card_size(w, h);
            let card = vec![7u8; (w * h * 4) as usize];
            let mut buffer = vec![0u8; card.len().next_multiple_of(64)];
            put(&card, &mut buffer);
            assert!(buffer.starts_with(&card));
        }
    }

    #[test]
    fn arguments() {
        let a = args(&["--title", "tv", "--output", "HDMI-A-1", "--seconds", "3"]).unwrap();
        assert_eq!(
            (a.title.as_str(), a.outputs, a.seconds),
            ("tv", vec!["HDMI-A-1".to_string()], 3)
        );
        assert_eq!(args(&["--title", "tv"]).unwrap().seconds, 5);
        assert!(args(&[]).is_err());
        assert!(args(&["--title", " "]).is_err());
        assert!(args(&["--title", "tv", "--seconds", "0"]).is_err());
        assert!(args(&["--title", "tv", "--seconds", "31"]).is_err());
        assert!(args(&["--title"]).is_err());
        assert!(args(&["--title", "tv", "--colour", "red"]).is_err());
        let s = args(&[
            "--splash", "start", "--title", "tv", "--user", "giulia", "--number", "2", "--colour",
            "#f4a77c",
        ])
        .unwrap();
        assert_eq!(
            (s.splash, s.seconds, s.number),
            (Some(Phase::Start), 20, Some(2))
        );
        assert!(s.colour.is_some_and(|c| (c.0 - 0.957).abs() < 0.01));
        assert!(args(&["--splash", "later", "--title", "tv"]).is_err());
        assert!(args(&["--title", "tv", "--number", "0"]).is_err());
    }

    #[test]
    fn words_of_each_phase() {
        let mut a = args(&["--splash", "stop", "--title", "tv", "--user", "giulia"]).unwrap();
        let l = look(&a, "HDMI-A-1");
        assert!(l.title.contains("giulia") && l.line.contains("tv") && !l.dots);
        a.splash = Some(Phase::Login);
        let l = look(&a, "HDMI-A-1");
        assert_eq!(l.title, "tv");
        assert!(l.dots);
        let card = look(&args(&["--title", "tv"]).unwrap(), "HDMI-A-1");
        assert_eq!(card.detail, "HDMI-A-1");
    }

    #[test]
    fn drawn_by_someone_else() {
        let ours = r#"{"DP-1": {"levels": {"3": [{"namespace": "hyprseat-splash"}]}}}"#;
        let bar = r#"{"DP-1": {"levels": {"2": [{"namespace": "caelestia-bar"}], "3": [{"namespace":"hyprseat-splash"}]}}}"#;
        assert!(!something_drawn("[]", ours));
        assert!(something_drawn("[]", bar));
        assert!(something_drawn(r#"[{"address": "0x1"}]"#, "{}"));
        assert!(!something_drawn("", ""));
    }

    #[test]
    fn painted() {
        let l = look(&args(&["--title", "giulia's desk"]).unwrap(), "HDMI-A-1");
        let px = pixels(paint_card(&l, 400, 412, 0.5).unwrap(), 400, 412).unwrap();
        assert_eq!(px.len(), 400 * 412 * 4);
        // the corners are clear, the middle is the card
        assert_eq!(&px[..4], &[0, 0, 0, 0]);
        let mid = (206 * 400 + 10) * 4;
        assert!(px[mid + 3] > 200, "alpha in the card: {}", px[mid + 3]);
        // some of it is the title, light
        assert!(px.chunks(4).any(|p| p[0] > 220 && p[1] > 220 && p[2] > 220));

        let a = args(&[
            "--splash", "start", "--title", "tv", "--user", "giulia", "--number", "2", "--colour",
            "#f4a77c",
        ])
        .unwrap();
        let l = look(&a, "HDMI-A-1");
        let base = paint_splash(&l, 640, 360).unwrap();
        let px = pixels(with_dots(&base, &l, 1).unwrap(), 640, 360).unwrap();
        // opaque all over
        assert!(px.chunks(4).all(|p| p[3] == 255));

        // a free screen: the background, the card in the middle
        let l = free_look(&args(&["--title", "Samsung TV", "--detail", "HDMI-A-1"]).unwrap());
        assert!(l.detail.starts_with("HDMI-A-1 • "), "{}", l.detail);
        let img = paint_screen(&l, 1920, 1080).unwrap();
        let px = pixels_rgb(img, 1920, 1080).unwrap();
        // to look at it: a PPM
        if let Ok(to) = std::env::var("HYPRSEAT_OVERLAY_PPM") {
            let mut ppm = b"P6 1920 1080 255\n".to_vec();
            ppm.extend(px.chunks(4).flat_map(|p| [p[2], p[1], p[0]]));
            std::fs::write(to, ppm).unwrap();
        }
        assert_eq!(px.len(), 1920 * 1080 * 4);
        let at = |x: usize, y: usize| &px[(y * 1920 + x) * 4..][..3];
        assert_eq!(at(5, 5), at(1900, 1060), "the background");
        assert_ne!(at(740, 420), at(5, 5), "no card in the middle");
    }
}
