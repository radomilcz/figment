use gtk4::cairo;
use gtk4::graphene;
use gtk4::{glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Instant;

/// Creates an animated GNOME-native splash overlay where the Bauhaus Toucan
/// assembles piece-by-piece from its geometric primitives, blinks once, and
/// smoothly fades out once the minimum animation duration has elapsed (and the
/// initial Figma tab has started rendering).
pub struct SplashOverlay {
    pub widget: gtk4::Box,
    page_ready: Rc<Cell<bool>>,
    dismissed: Rc<Cell<bool>>,
}

impl SplashOverlay {
    pub fn new() -> Self {
        let container = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::Fill)
            .valign(gtk4::Align::Fill)
            .hexpand(true)
            .vexpand(true)
            .build();
        container.add_css_class("figment-splash");

        let center = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .vexpand(true)
            .spacing(14)
            .build();

        let canvas = gtk4::DrawingArea::builder()
            .content_width(164)
            .content_height(164)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .build();

        // Bold oversized wordmark matching the Toucan's Bauhaus weight & optical center
        let title = gtk4::Label::builder()
            .label("Figment")
            .halign(gtk4::Align::Center)
            .css_classes(["figment-splash-title"])
            .opacity(0.0)
            .build();

        center.append(&canvas);
        center.append(&title);
        container.append(&center);

        let start = Instant::now();
        let elapsed = Rc::new(Cell::new(0.0_f64));
        let page_ready = Rc::new(Cell::new(false));
        let dismissed = Rc::new(Cell::new(false));
        let fade_start: Rc<RefCell<Option<f64>>> = Rc::new(RefCell::new(None));

        // Draw the animated Toucan using Cairo at native HiDPI resolution
        {
            let elapsed_draw = elapsed.clone();
            canvas.set_draw_func(move |_area, cr, width, height| {
                let t = elapsed_draw.get();
                let size = (width.min(height) as f64).max(1.0);
                let scale = size / 128.0;
                cr.save().ok();
                cr.translate((width as f64 - size) * 0.5, (height as f64 - size) * 0.5);
                cr.scale(scale, scale);
                draw_animated_toucan(cr, t);
                cr.restore().ok();
            });
        }

        // Click anywhere on splash to skip immediately
        {
            let fade_click = fade_start.clone();
            let elapsed_click = elapsed.clone();
            let gesture = gtk4::GestureClick::new();
            gesture.connect_released(move |_, _, _, _| {
                let mut fs = fade_click.borrow_mut();
                if fs.is_none() {
                    *fs = Some(elapsed_click.get());
                }
            });
            container.add_controller(gesture);
        }

        // VSync-driven animation loop via GTK4 FrameClock tick callback
        {
            let container_tick = container.clone();
            let canvas_tick = canvas.clone();
            let title_tick = title.clone();
            let elapsed_tick = elapsed.clone();
            let page_ready_tick = page_ready.clone();
            let dismissed_tick = dismissed.clone();
            let fade_tick = fade_start.clone();

            container.add_tick_callback(move |_, _| {
                if dismissed_tick.get() {
                    return glib::ControlFlow::Break;
                }

                let t = start.elapsed().as_secs_f64();
                elapsed_tick.set(t);

                // Smoothly fade in the "Figment" title between 0.35s and 0.72s
                let title_p = ease_out_cubic(progress(t, 0.35, 0.37));
                title_tick.set_opacity(title_p);

                // Trigger fade-out once the assembly + blink animation finishes (~1.18s)
                // and either Figma started rendering OR max wait (2.2s) elapsed
                let mut fs = fade_tick.borrow_mut();
                if fs.is_none() && t >= 1.18 && (page_ready_tick.get() || t >= 2.2) {
                    *fs = Some(t);
                }

                if let Some(f0) = *fs {
                    let fade_p = ease_out_cubic(progress(t, f0, 0.30));
                    container_tick.set_opacity((1.0 - fade_p).max(0.0));
                    if fade_p >= 1.0 {
                        dismissed_tick.set(true);
                        container_tick.set_visible(false);
                        return glib::ControlFlow::Break;
                    }
                }

                canvas_tick.queue_draw();
                glib::ControlFlow::Continue
            });
        }

        Self {
            widget: container,
            page_ready,
            dismissed,
        }
    }

    pub fn mark_page_ready(&self) {
        self.page_ready.set(true);
    }

    #[allow(dead_code)]
    pub fn is_dismissed(&self) -> bool {
        self.dismissed.get()
    }
}

fn progress(t: f64, start: f64, dur: f64) -> f64 {
    ((t - start) / dur).clamp(0.0, 1.0)
}

fn ease_out_cubic(x: f64) -> f64 {
    1.0 - (1.0 - x).powi(3)
}

fn ease_out_back(x: f64) -> f64 {
    let c1 = 1.45;
    let c3 = c1 + 1.0;
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

/// White sclera radius in 128x128 icon coordinates.
const SCLERA_RADIUS: f64 = 20.5;
/// Blue iris radius (73.9/302.25 of the 56 px head, as in the logo).
const IRIS_RADIUS: f64 = 13.7;
/// Black pupil radius (37.9/302.25 of the 56 px head, as in the logo).
const PUPIL_RADIUS: f64 = 7.0;
/// Corner radius of the head's top-left corner (150/302.25 of the 56 px head).
const HEAD_CORNER_RADIUS: f64 = 27.79;

/// The 56x56 head at (8, 8) with only its top-left corner rounded.
fn head_path(cr: &cairo::Context) {
    let r = HEAD_CORNER_RADIUS;
    cr.new_sub_path();
    cr.move_to(64.0, 8.0);
    cr.line_to(64.0, 64.0);
    cr.line_to(8.0, 64.0);
    cr.line_to(8.0, 8.0 + r);
    cr.arc(8.0 + r, 8.0 + r, r, PI, 1.5 * PI);
    cr.close_path();
}

fn set_coral(cr: &cairo::Context, alpha: f64) {
    cr.set_source_rgba(0.969, 0.431, 0.365, alpha); // #F76E5D
}

/// Blue iris with a black pupil centred at (x, y), scaled for the pop-in animation.
fn draw_iris(cr: &cairo::Context, x: f64, y: f64, scale: f64, alpha: f64) {
    cr.set_source_rgba(0.098, 0.714, 0.961, alpha); // #19B6F5
    cr.arc(x, y, (IRIS_RADIUS * scale).max(0.1), 0.0, 2.0 * PI);
    cr.fill().ok();
    cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
    cr.arc(x, y, (PUPIL_RADIUS * scale).max(0.1), 0.0, 2.0 * PI);
    cr.fill().ok();
}

fn draw_animated_toucan(cr: &cairo::Context, t: f64) {
    // 1. Emerald U-body (drops smoothly from behind the head)
    let p_body = progress(t, 0.14, 0.36);
    if p_body > 0.0 {
        let e = ease_out_back(p_body);
        let alpha = ease_out_cubic(p_body);
        cr.save().ok();
        cr.translate(0.0, (1.0 - e) * -28.0);
        cr.set_source_rgba(0.039, 0.812, 0.514, alpha); // #0ACF83
        cr.move_to(8.0, 64.0);
        cr.line_to(64.0, 64.0);
        cr.line_to(64.0, 92.0);
        cr.arc(36.0, 92.0, 28.0, 0.0, PI);
        cr.close_path();
        cr.fill().ok();
        cr.restore().ok();
    }

    // 2. Sunny yellow lower beak (pops out under the upper beak)
    let p_lower = progress(t, 0.30, 0.34);
    if p_lower > 0.0 {
        let e = ease_out_back(p_lower);
        let alpha = ease_out_cubic(p_lower);
        cr.save().ok();
        cr.translate(64.0, 64.0);
        cr.scale(e.max(0.01), e.max(0.01));
        cr.translate(-64.0, -64.0);
        cr.set_source_rgba(1.0, 0.816, 0.0, alpha); // #FFD000
        cr.move_to(64.0, 64.0);
        cr.line_to(92.0, 64.0);
        cr.arc(64.0, 64.0, 28.0, 0.0, PI * 0.5);
        cr.close_path();
        cr.fill().ok();
        cr.restore().ok();
    }

    // 3. Giant 56x56 upper beak (sweeps out from the head with playful rotation settle)
    let p_beak = progress(t, 0.20, 0.38);
    if p_beak > 0.0 {
        let e = ease_out_back(p_beak);
        let alpha = ease_out_cubic(p_beak);
        cr.save().ok();
        cr.translate(64.0, 64.0);
        let angle = (1.0 - e) * -0.22;
        cr.rotate(angle);
        cr.scale(e.max(0.01), e.max(0.01));
        cr.translate(-64.0, -64.0);

        // Clip to exact 56x56 quarter-circle
        cr.move_to(64.0, 8.0);
        cr.arc(64.0, 64.0, 56.0, -PI * 0.5, 0.0);
        cr.line_to(64.0, 64.0);
        cr.close_path();
        cr.clip();

        // Coral main beak
        set_coral(cr, alpha);
        cr.rectangle(64.0, 8.0, 56.0, 56.0);
        cr.fill().ok();

        // Smooth yellow dorsal arch (#FFD000)
        cr.set_source_rgba(1.0, 0.816, 0.0, alpha);
        cr.move_to(64.0, 8.0);
        cr.line_to(120.0, 8.0);
        cr.line_to(120.0, 64.0);
        cr.curve_to(103.5, 32.5, 84.0, 28.0, 64.0, 30.0);
        cr.close_path();
        cr.fill().ok();

        // Purple S-curve tip (#A259FF) aligned tangentially at x=92 (r=28)
        let p_tip = ease_out_back(progress(t, 0.32, 0.32));
        if p_tip > 0.0 {
            cr.set_source_rgba(0.635, 0.349, 1.0, alpha);
            cr.arc(120.0, 64.0, (28.0 * p_tip).max(0.1), 0.0, 2.0 * PI);
            cr.fill().ok();
        }
        cr.restore().ok();
    }

    // 4. Black head with a rounded top-left corner (slides & pops in first)
    let p_head = progress(t, 0.02, 0.34);
    if p_head > 0.0 {
        let e = ease_out_back(p_head);
        let alpha = ease_out_cubic(p_head);
        cr.save().ok();
        cr.translate(36.0, 36.0);
        cr.scale(e.max(0.01), e.max(0.01));
        cr.translate(-36.0, -36.0);
        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
        head_path(cr);
        cr.fill().ok();
        cr.restore().ok();
    }

    // 5. Centered Bauhaus eye (pops in, then performs one crisp playful blink at 0.78s–0.96s!)
    let p_eye = progress(t, 0.40, 0.30);
    if p_eye > 0.0 {
        let e_eye = ease_out_back(p_eye);
        let blink_scale_y = if t > 0.78 && t < 0.96 {
            let bp = (t - 0.78) / 0.18;
            // Smooth dip 1.0 -> 0.08 -> 1.0
            let wave = (bp * PI).sin();
            1.0 - 0.92 * wave
        } else {
            1.0
        };

        cr.save().ok();
        cr.translate(36.0, 36.0);
        cr.scale(e_eye.max(0.01), (e_eye * blink_scale_y).max(0.01));

        // White iris
        cr.set_source_rgba(1.0, 1.0, 1.0, ease_out_cubic(p_eye));
        cr.arc(0.0, 0.0, SCLERA_RADIUS, 0.0, 2.0 * PI);
        cr.fill().ok();

        // Blue iris with black pupil (slightly delayed pop)
        let p_iris = progress(t, 0.48, 0.26);
        if p_iris > 0.0 {
            draw_iris(cr, 0.0, 0.0, ease_out_back(p_iris), ease_out_cubic(p_iris));
        }
        cr.restore().ok();
    }
}

/// Builds an interactive 128×128 Bauhaus Toucan canvas for the About dialog whose pupil
/// subtly and smoothly follows the mouse cursor without ever crowding the edge of the
/// sclera, and blinks gently when clicked.
pub fn create_about_toucan(size: i32, dialog: &impl IsA<gtk4::Widget>) -> gtk4::DrawingArea {
    // Max iris travel in 128×128 icon coordinates (sclera r=20.5, iris r=13.7 -> max physical=6.8).
    // Capping at 3.0 (~45% of available room) keeps a white rim and the gaze tasteful.
    const MAX_PUPIL_OFFSET: f64 = 3.0;
    const SOFT_RADIUS_PX: f64 = 95.0;

    let canvas = gtk4::DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();

    let target = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let current = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let blink_start: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
    let blink_scale = Rc::new(Cell::new(1.0_f64));
    let last_tick = Rc::new(Cell::new(Instant::now()));

    // Render static Toucan with dynamic pupil offset & blink
    {
        let current_draw = current.clone();
        let blink_draw = blink_scale.clone();
        canvas.set_draw_func(move |_area, cr, width, height| {
            let (px, py) = current_draw.get();
            let bs = blink_draw.get();
            let s = (width.min(height) as f64).max(1.0);
            let scale = s / 128.0;
            cr.save().ok();
            cr.translate((width as f64 - s) * 0.5, (height as f64 - s) * 0.5);
            cr.scale(scale, scale);
            draw_toucan_with_gaze(cr, px, py, bs);
            cr.restore().ok();
        });
    }

    let update_gaze_from = |src: &gtk4::Widget,
                            canvas_ref: &gtk4::DrawingArea,
                            target_ref: &Rc<Cell<(f64, f64)>>,
                            x: f64,
                            y: f64| {
        let Some(pt) = src.compute_point(canvas_ref, &graphene::Point::new(x as f32, y as f32))
        else {
            return;
        };
        let cw = canvas_ref.width() as f64;
        let ch = canvas_ref.height() as f64;
        if cw < 1.0 || ch < 1.0 {
            return;
        }
        let s = cw.min(ch);
        let eye_x = (cw - s) * 0.5 + s * (36.0 / 128.0);
        let eye_y = (ch - s) * 0.5 + s * (36.0 / 128.0);
        let dx = pt.x() as f64 - eye_x;
        let dy = pt.y() as f64 - eye_y;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > 0.5 {
            let mag = MAX_PUPIL_OFFSET * (dist / (dist + SOFT_RADIUS_PX));
            target_ref.set((dx / dist * mag, dy / dist * mag));
        } else {
            target_ref.set((0.0, 0.0));
        }
    };

    // Attach capture-phase motion tracking directly on the dialog itself (works inside modal AdwDialog)
    let attach_motion = {
        let canvas_base = canvas.clone();
        let target_base = target.clone();
        move |widget: &gtk4::Widget, reset_on_leave: bool| -> gtk4::EventControllerMotion {
            let motion = gtk4::EventControllerMotion::new();
            motion.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let src_w = widget.clone();
            let canvas_m = canvas_base.clone();
            let target_m = target_base.clone();
            motion.connect_motion(move |_, x, y| {
                update_gaze_from(&src_w, &canvas_m, &target_m, x, y);
            });
            if reset_on_leave {
                let target_l = target_base.clone();
                motion.connect_leave(move |_| {
                    target_l.set((0.0, 0.0));
                });
            }
            widget.add_controller(motion.clone());
            motion
        }
    };

    let dialog_widget = dialog.as_ref().clone();
    attach_motion(&dialog_widget, false);

    // Once mapped inside AdwDialogHost (which covers the dimmed backdrop around the dialog),
    // also track cursor movement across the surrounding host area and reset to center on leave.
    {
        let attach_host = attach_motion;
        let host_ctrl: Rc<RefCell<Option<(gtk4::Widget, gtk4::EventControllerMotion)>>> =
            Rc::new(RefCell::new(None));
        let host_ctrl_map = host_ctrl.clone();
        dialog_widget.connect_map(move |dlg| {
            let mut ancestor = dlg.parent();
            while let Some(p) = ancestor.clone() {
                if p.type_().name() == "AdwDialogHost" || p.type_().name() == "AdwFloatingSheet" {
                    let ctrl = attach_host(&p, true);
                    *host_ctrl_map.borrow_mut() = Some((p, ctrl));
                    break;
                }
                ancestor = p.parent();
            }
        });
        dialog_widget.connect_unmap(move |_| {
            if let Some((host, ctrl)) = host_ctrl.borrow_mut().take() {
                host.remove_controller(&ctrl);
            }
        });
    }

    // Gentle playful blink when clicking the Toucan
    {
        let blink_click = blink_start.clone();
        let click = gtk4::GestureClick::new();
        click.connect_released(move |_, _, _, _| {
            blink_click.set(Some(Instant::now()));
        });
        canvas.add_controller(click);
    }

    // VSync-smoothed interpolation (only queues redraws when moving or blinking -> 0% idle CPU)
    {
        let target_t = target.clone();
        let current_t = current.clone();
        let blink_start_t = blink_start.clone();
        let blink_scale_t = blink_scale.clone();
        let last_t = last_tick.clone();
        canvas.add_tick_callback(move |area, _clock| {
            let now = Instant::now();
            let dt = now
                .duration_since(last_t.get())
                .as_secs_f64()
                .clamp(0.001, 0.05);
            last_t.set(now);

            let mut dirty = false;

            let (tx, ty) = target_t.get();
            let (cx, cy) = current_t.get();
            let dx = tx - cx;
            let dy = ty - cy;
            if dx.abs() > 0.015 || dy.abs() > 0.015 {
                let factor = 1.0 - (-13.0 * dt).exp();
                current_t.set((cx + dx * factor, cy + dy * factor));
                dirty = true;
            } else if cx != tx || cy != ty {
                current_t.set((tx, ty));
                dirty = true;
            }

            if let Some(bs_time) = blink_start_t.get() {
                let elapsed = now.duration_since(bs_time).as_secs_f64();
                let dur = 0.18;
                if elapsed < dur {
                    let wave = (elapsed / dur * PI).sin();
                    blink_scale_t.set(1.0 - 0.92 * wave);
                    dirty = true;
                } else {
                    blink_start_t.set(None);
                    blink_scale_t.set(1.0);
                    dirty = true;
                }
            }

            if dirty {
                area.queue_draw();
            }
            glib::ControlFlow::Continue
        });
    }

    canvas
}

fn draw_toucan_with_gaze(cr: &cairo::Context, pupil_dx: f64, pupil_dy: f64, blink_scale_y: f64) {
    // 1. Emerald U-body (#0ACF83)
    cr.set_source_rgb(0.039, 0.812, 0.514);
    cr.move_to(8.0, 64.0);
    cr.line_to(64.0, 64.0);
    cr.line_to(64.0, 92.0);
    cr.arc(36.0, 92.0, 28.0, 0.0, PI);
    cr.close_path();
    cr.fill().ok();

    // 2. Sunny yellow lower beak (#FFD000)
    cr.set_source_rgb(1.0, 0.816, 0.0);
    cr.move_to(64.0, 64.0);
    cr.line_to(92.0, 64.0);
    cr.arc(64.0, 64.0, 28.0, 0.0, PI * 0.5);
    cr.close_path();
    cr.fill().ok();

    // 3. Giant 56×56 upper beak
    cr.save().ok();
    cr.move_to(64.0, 8.0);
    cr.arc(64.0, 64.0, 56.0, -PI * 0.5, 0.0);
    cr.line_to(64.0, 64.0);
    cr.close_path();
    cr.clip();

    // Coral main beak
    set_coral(cr, 1.0);
    cr.rectangle(64.0, 8.0, 56.0, 56.0);
    cr.fill().ok();

    // Smooth yellow dorsal arch (#FFD000)
    cr.set_source_rgb(1.0, 0.816, 0.0);
    cr.move_to(64.0, 8.0);
    cr.line_to(120.0, 8.0);
    cr.line_to(120.0, 64.0);
    cr.curve_to(103.5, 32.5, 84.0, 28.0, 64.0, 30.0);
    cr.close_path();
    cr.fill().ok();

    // Purple S-curve tip (#A259FF)
    cr.set_source_rgb(0.635, 0.349, 1.0);
    cr.arc(120.0, 64.0, 28.0, 0.0, 2.0 * PI);
    cr.fill().ok();
    cr.restore().ok();

    // 4. Black head with a rounded top-left corner
    cr.set_source_rgb(0.0, 0.0, 0.0);
    head_path(cr);
    cr.fill().ok();

    // 5. Centered Bauhaus eye with subtle mouse-tracking pupil & blink
    cr.save().ok();
    cr.translate(36.0, 36.0);
    cr.scale(1.0, blink_scale_y.max(0.01));

    // White sclera
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.arc(0.0, 0.0, SCLERA_RADIUS, 0.0, 2.0 * PI);
    cr.fill().ok();

    // Blue iris with black pupil, following the cursor
    draw_iris(cr, pupil_dx, pupil_dy, 1.0, 1.0);
    cr.restore().ok();
}
