//! `hyprseat-overlay --title <text> [--output <name>]... [--seconds <n>]`
//!
//! Shows `title` (a seat's name) in the middle of the outputs named, or of every output when none
//! of them is there, for `seconds` (5 by default, 1 to 30), and exits: which screen is which seat.
//! A layer-shell client of the session it runs in: `hyprseatd` runs it in a seat's session, as the
//! seat's user, for a seat's screens; the app runs it itself for the screens of its own desktop.
//! It takes no input (clicks go through it) and asks for nothing else.

use std::process::ExitCode;
use std::time::Duration;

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

struct Args {
    title: String,
    outputs: Vec<String>,
    seconds: u64,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut title, mut outputs, mut seconds) = (None, Vec::new(), 5);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a}: a value is missing"));
        match a.as_str() {
            "--title" => title = Some(value()?),
            "--output" => outputs.push(value()?),
            "--seconds" => {
                seconds = value()?
                    .parse()
                    .ok()
                    .filter(|s| (1..=30).contains(s))
                    .ok_or("--seconds: 1 to 30")?
            }
            _ => return Err(format!("unknown argument {a:?}")),
        }
    }
    let title = title
        .filter(|t| !t.trim().is_empty())
        .ok_or("--title is missing")?;
    Ok(Args {
        title,
        outputs,
        seconds,
    })
}

/// One output's panel.
struct Panel {
    layer: LayerSurface,
    /// The output's name, under the title.
    output: String,
    scale: i32,
    size: (u32, u32),
}

struct Overlay {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    title: String,
    panels: Vec<Panel>,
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
    match run(args) {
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
        title: args.title,
        panels: Vec::new(),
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
    for (w, name, (lw, lh), scale) in chosen {
        let surface = compositor.create_surface(&qh);
        let layer = layers.create_layer_surface(
            &qh,
            surface,
            Layer::Overlay,
            Some("hyprseat-overlay"),
            Some(&w),
        );
        let size = (
            (lw.max(0) as u32 / 2).max(200),
            (lh.max(0) as u32 * 3 / 10).max(120),
        );
        layer.set_anchor(Anchor::empty());
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(size.0, size.1);
        layer.set_input_region(Some(nothing.wl_region()));
        let _ = layer.set_buffer_scale(scale as u32);
        layer.commit();
        o.panels.push(Panel {
            layer,
            output: name,
            scale,
            size,
        });
    }

    let seconds = args.seconds;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        std::process::exit(0);
    });
    while !o.closed {
        queue.blocking_dispatch(&mut o).map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Overlay {
    fn draw(&mut self, i: usize) -> Result<(), String> {
        let p = &self.panels[i];
        let (w, h) = (p.size.0 as i32 * p.scale, p.size.1 as i32 * p.scale);
        let pixels = paint(&self.title, &p.output, w, h)?;
        let (buffer, canvas) = self
            .pool
            .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)
            .map_err(|e| e.to_string())?;
        canvas.copy_from_slice(&pixels);
        let surface = p.layer.wl_surface();
        surface.damage_buffer(0, 0, w, h);
        buffer.attach_to(surface).map_err(|e| e.to_string())?;
        p.layer.commit();
        Ok(())
    }
}

/// Draws `text` centred at `y` (a fraction of the height), with the layout's font.
fn centred(cr: &cairo::Context, layout: &pango::Layout, text: &str, w: f64, y: f64) {
    layout.set_text(text);
    let (_, ext) = layout.pixel_extents();
    cr.move_to(
        (w - ext.width() as f64) / 2.0 - ext.x() as f64,
        y - ext.height() as f64 / 2.0 - ext.y() as f64,
    );
    pangocairo::functions::show_layout(cr, layout);
}

/// The panel, `w`×`h` pixels, ARGB premultiplied in the host's order (as `wl_shm`'s argb8888).
fn paint(title: &str, output: &str, w: i32, h: i32) -> Result<Vec<u8>, String> {
    let err = |e: cairo::Error| e.to_string();
    let mut img = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).map_err(err)?;
    {
        let cr = cairo::Context::new(&img).map_err(err)?;
        let (wf, hf) = (w as f64, h as f64);
        let r = hf * 0.08;
        cr.new_sub_path();
        cr.arc(wf - r, r, r, -90f64.to_radians(), 0.0);
        cr.arc(wf - r, hf - r, r, 0.0, 90f64.to_radians());
        cr.arc(r, hf - r, r, 90f64.to_radians(), 180f64.to_radians());
        cr.arc(r, r, r, 180f64.to_radians(), 270f64.to_radians());
        cr.close_path();
        cr.set_source_rgba(0.09, 0.09, 0.11, 0.9);
        cr.fill().map_err(err)?;

        let layout = pangocairo::functions::create_layout(&cr);
        let mut font = pango::FontDescription::from_string("Sans Bold");
        // as large as it fits: 40% of the height, less for a long name
        let mut px = hf * 0.4;
        layout.set_text(title);
        loop {
            font.set_absolute_size(px * pango::SCALE as f64);
            layout.set_font_description(Some(&font));
            let (_, ext) = layout.pixel_extents();
            if (ext.width() as f64) <= wf * 0.86 || px < 8.0 {
                break;
            }
            px *= 0.9;
        }
        cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        centred(&cr, &layout, title, wf, hf * 0.42);

        let mut small = pango::FontDescription::from_string("Sans");
        small.set_absolute_size(hf * 0.1 * pango::SCALE as f64);
        layout.set_font_description(Some(&small));
        cr.set_source_rgba(0.7, 0.7, 0.7, 0.7);
        centred(&cr, &layout, output, wf, hf * 0.78);
    }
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
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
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
        _: &QueueHandle<Self>,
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
        if let Err(e) = self.draw(i) {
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
    }

    #[test]
    fn painted() {
        let px = paint("giulia's desk", "HDMI-A-1", 400, 160).unwrap();
        assert_eq!(px.len(), 400 * 160 * 4);
        // the corners are clear, the middle is the panel
        assert_eq!(&px[..4], &[0, 0, 0, 0]);
        let mid = (80 * 400 + 10) * 4;
        assert!(px[mid + 3] > 200, "alpha in the panel: {}", px[mid + 3]);
        // some of it is the title, white
        assert!(px.chunks(4).any(|p| p[0] > 240 && p[1] > 240 && p[2] > 240));
    }
}
