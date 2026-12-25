#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, pos2, vec2, Color32, Context, FontId, Key, Pos2, Rect, Stroke};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use image::RgbaImage;
use std::borrow::Cow;
use std::sync::mpsc::{channel, Receiver};

/// Claude 등 비전 모델은 긴 변이 ~1568px 를 넘으면 어차피 줄여서 처리한다.
/// 미리 줄여서 용량/클립보드 부담을 없앤다.
const MAX_EDGE: u32 = 1568;
const TEXT_SIZE: f32 = 22.0;
const NUM_RADIUS: f32 = 14.0;
const STROKE: f32 = 3.0;
const FONT_PATH: &str = r"C:\Windows\Fonts\malgun.ttf";

struct Shot {
    img: RgbaImage,
    x: i32,
    y: i32,
    scale: f32,
}

fn capture_at_cursor() -> Result<Shot, String> {
    let (cx, cy) = cursor_pos();
    let m = xcap::Monitor::from_point(cx, cy).map_err(|e| e.to_string())?;
    let raw = m.capture_image().map_err(|e| e.to_string())?;
    let (w, h) = (raw.width(), raw.height());
    let img = RgbaImage::from_raw(w, h, raw.into_raw()).ok_or("bad buffer")?;
    Ok(Shot {
        img,
        x: m.x().map_err(|e| e.to_string())?,
        y: m.y().map_err(|e| e.to_string())?,
        scale: m.scale_factor().map_err(|e| e.to_string())?,
    })
}

#[cfg(windows)]
fn cursor_pos() -> (i32, i32) {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}
#[cfg(not(windows))]
fn cursor_pos() -> (i32, i32) {
    (0, 0)
}

#[derive(Clone)]
enum Item {
    Rect(Rect, Color32),
    Text(Pos2, String, Color32),
    Num(Pos2, u32, Color32),
}

#[derive(PartialEq, Clone, Copy)]
enum Tool {
    Rect,
    Text,
    Number,
}

enum Action {
    None,
    Cancel,
    Done,
}

struct Overlay {
    shot: Shot,
    tex: egui::TextureHandle,
    sel: Option<Rect>,
    editing: bool,
    drag_start: Option<Pos2>,
    items: Vec<Item>,
    tool: Tool,
    color: Color32,
    pending: Option<(Pos2, String)>,
}

fn to_c32(c: Color32) -> image::Rgba<u8> {
    image::Rgba([c.r(), c.g(), c.b(), 255])
}

impl Overlay {
    fn draw_item(p: &egui::Painter, it: &Item) {
        match it {
            Item::Rect(r, c) => {
                p.rect_stroke(*r, 0.0, Stroke::new(STROKE, *c));
            }
            Item::Text(pos, s, c) => {
                p.text(*pos, egui::Align2::LEFT_TOP, s, FontId::proportional(TEXT_SIZE), *c);
            }
            Item::Num(pos, n, c) => {
                p.circle_filled(*pos, NUM_RADIUS, *c);
                p.text(
                    *pos,
                    egui::Align2::CENTER_CENTER,
                    n.to_string(),
                    FontId::proportional(NUM_RADIUS * 1.3),
                    Color32::WHITE,
                );
            }
        }
    }

    fn next_number(&self) -> u32 {
        self.items.iter().filter(|i| matches!(i, Item::Num(..))).count() as u32 + 1
    }

    fn show(&mut self, ctx: &Context) -> Action {
        let mut action = Action::None;
        let screen = ctx.screen_rect();
        let text_active = self.pending.is_some();

        // 키 입력 (텍스트 입력 중이 아닐 때만 전역 단축키 처리)
        let (esc, enter, undo) = ctx.input(|i| {
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter),
                i.modifiers.command && i.key_pressed(Key::Z),
            )
        });
        if esc {
            if text_active {
                self.pending = None;
            } else {
                return Action::Cancel;
            }
        }
        if !text_active {
            if undo {
                self.items.pop();
            }
            if enter && self.editing && self.sel.is_some() {
                action = Action::Done;
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let painter = ui.painter().clone();
                painter.image(
                    self.tex.id(),
                    screen,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                let resp = ui.allocate_rect(screen, egui::Sense::click_and_drag());
                let ptr = ui.input(|i| i.pointer.latest_pos());

                if resp.drag_started() {
                    self.drag_start = resp.interact_pointer_pos();
                }
                let live = match (self.drag_start, ptr) {
                    (Some(a), Some(b)) => Some(Rect::from_two_pos(a, b)),
                    _ => None,
                };

                if !self.editing {
                    // 영역 선택 단계
                    let r = live.or(self.sel);
                    dim_outside(&painter, screen, r);
                    if let Some(r) = r {
                        painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::WHITE));
                    }
                    if resp.drag_stopped() {
                        if let Some(r) = live {
                            if r.width() > 6.0 && r.height() > 6.0 {
                                self.sel = Some(r);
                                self.editing = true;
                            }
                        }
                        self.drag_start = None;
                    }
                    painter.text(
                        pos2(screen.center().x, 24.0),
                        egui::Align2::CENTER_TOP,
                        "드래그로 영역 선택 · Esc 취소",
                        FontId::proportional(18.0),
                        Color32::WHITE,
                    );
                } else if let Some(sel) = self.sel {
                    // 편집 단계
                    dim_outside(&painter, screen, Some(sel));
                    painter.rect_stroke(sel, 0.0, Stroke::new(1.0, Color32::WHITE));
                    for it in &self.items {
                        Self::draw_item(&painter, it);
                    }
                    if self.tool == Tool::Rect {
                        if let Some(r) = live {
                            painter.rect_stroke(r, 0.0, Stroke::new(STROKE, self.color));
                        }
                        if resp.drag_stopped() {
                            if let Some(r) = live {
                                if r.width() > 3.0 && r.height() > 3.0 {
                                    self.items.push(Item::Rect(r, self.color));
                                }
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        self.drag_start = None;
                    }
                    if resp.clicked() && !text_active {
                        if let Some(p) = resp.interact_pointer_pos() {
                            match self.tool {
                                Tool::Text => self.pending = Some((p, String::new())),
                                Tool::Number => {
                                    let n = self.next_number();
                                    self.items.push(Item::Num(p, n, self.color));
                                }
                                Tool::Rect => {}
                            }
                        }
                    }
                }
            });

        // 텍스트 입력 박스 (IME 지원)
        if let Some((pos, mut s)) = self.pending.take() {
            let mut commit = false;
            egui::Area::new("text_input".into())
                .fixed_pos(pos)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut s)
                            .font(FontId::proportional(TEXT_SIZE))
                            .text_color(self.color)
                            .desired_width(240.0),
                    );
                    r.request_focus();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        commit = true;
                    }
                });
            if commit {
                if !s.trim().is_empty() {
                    self.items.push(Item::Text(pos, s, self.color));
                }
            } else {
                self.pending = Some((pos, s));
            }
        }

        // 툴바
        if self.editing {
            if let Some(sel) = self.sel {
                let below = sel.max.y + 8.0 + 40.0 < screen.max.y;
                let y = if below { sel.max.y + 8.0 } else { (sel.min.y - 48.0).max(4.0) };
                let x = sel.min.x.clamp(4.0, (screen.max.x - 420.0).max(4.0));
                egui::Area::new("toolbar".into())
                    .fixed_pos(pos2(x, y))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut self.tool, Tool::Rect, "□ 박스");
                                ui.selectable_value(&mut self.tool, Tool::Text, "T 글씨");
                                ui.selectable_value(&mut self.tool, Tool::Number, "① 번호");
                                ui.separator();
                                for c in [
                                    Color32::from_rgb(230, 40, 40),
                                    Color32::from_rgb(250, 190, 0),
                                    Color32::from_rgb(40, 110, 240),
                                    Color32::from_rgb(30, 170, 80),
                                    Color32::BLACK,
                                ] {
                                    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::click());
                                    ui.painter().rect_filled(r, 3.0, c);
                                    if self.color == c {
                                        ui.painter().rect_stroke(r.expand(2.0), 3.0, Stroke::new(2.0, Color32::WHITE));
                                    }
                                    if resp.clicked() {
                                        self.color = c;
                                    }
                                }
                                ui.separator();
                                if ui.button("↶").clicked() {
                                    self.items.pop();
                                }
                                if ui.button("복사 ⏎").clicked() {
                                    action = Action::Done;
                                }
                                if ui.button("✕").clicked() {
                                    action = Action::Cancel;
                                }
                            });
                        });
                    });
            }
        }
        action
    }

    /// 선택 영역을 잘라 주석을 그리고, 긴 변 MAX_EDGE 로 줄여 PNG 저장 + 클립보드 복사.
    fn export(&self, screen_w: f32) -> Result<String, String> {
        let sel = self.sel.ok_or("no selection")?;
        let ratio = self.shot.img.width() as f32 / screen_w;
        let (iw, ih) = (self.shot.img.width(), self.shot.img.height());
        let x0 = ((sel.min.x * ratio).round().max(0.0) as u32).min(iw.saturating_sub(1));
        let y0 = ((sel.min.y * ratio).round().max(0.0) as u32).min(ih.saturating_sub(1));
        let w = ((sel.width() * ratio).round() as u32).clamp(1, iw - x0);
        let h = ((sel.height() * ratio).round() as u32).clamp(1, ih - y0);
        let mut img = image::imageops::crop_imm(&self.shot.img, x0, y0, w, h).to_image();

        let font = std::fs::read(FONT_PATH)
            .ok()
            .and_then(|b| ab_glyph::FontVec::try_from_vec(b).ok());
        let org = |p: Pos2| ((p.x - sel.min.x) * ratio, (p.y - sel.min.y) * ratio);

        for it in &self.items {
            match it {
                Item::Rect(r, c) => {
                    let (x, y) = org(r.min);
                    let (rw, rh) = ((r.width() * ratio) as u32, (r.height() * ratio) as u32);
                    let t = (STROKE * ratio).round().max(1.0) as i32;
                    for k in 0..t {
                        let (ww, hh) = (rw as i32 - 2 * k, rh as i32 - 2 * k);
                        if ww > 0 && hh > 0 {
                            imageproc::drawing::draw_hollow_rect_mut(
                                &mut img,
                                imageproc::rect::Rect::at(x as i32 + k, y as i32 + k).of_size(ww as u32, hh as u32),
                                to_c32(*c),
                            );
                        }
                    }
                }
                Item::Text(p, s, c) => {
                    if let Some(f) = &font {
                        let (x, y) = org(*p);
                        imageproc::drawing::draw_text_mut(
                            &mut img,
                            to_c32(*c),
                            x as i32,
                            y as i32,
                            ab_glyph::PxScale::from(TEXT_SIZE * ratio),
                            f,
                            s,
                        );
                    }
                }
                Item::Num(p, n, c) => {
                    let (x, y) = org(*p);
                    imageproc::drawing::draw_filled_circle_mut(
                        &mut img,
                        (x as i32, y as i32),
                        (NUM_RADIUS * ratio) as i32,
                        to_c32(*c),
                    );
                    if let Some(f) = &font {
                        let s = n.to_string();
                        let scale = ab_glyph::PxScale::from(NUM_RADIUS * 1.5 * ratio);
                        let (tw, th) = imageproc::drawing::text_size(scale, f, &s);
                        imageproc::drawing::draw_text_mut(
                            &mut img,
                            image::Rgba([255, 255, 255, 255]),
                            x as i32 - tw as i32 / 2,
                            y as i32 - th as i32 / 2 - (scale.y * 0.12) as i32,
                            scale,
                            f,
                            &s,
                        );
                    }
                }
            }
        }

        let long = img.width().max(img.height());
        if long > MAX_EDGE {
            let k = MAX_EDGE as f32 / long as f32;
            img = image::imageops::resize(
                &img,
                ((img.width() as f32 * k).round() as u32).max(1),
                ((img.height() as f32 * k).round() as u32).max(1),
                image::imageops::FilterType::Lanczos3,
            );
        }

        // 저장
        let dir = std::env::var_os("USERPROFILE")
            .map(|p| std::path::PathBuf::from(p).join("Pictures").join("rshot"))
            .unwrap_or_else(|| std::env::temp_dir().join("rshot"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("shot-{secs}.png"));
        img.save(&path).map_err(|e| e.to_string())?;

        // 클립보드 (Claude Code 에서 Alt+V / Ctrl+V 로 붙여넣기)
        arboard::Clipboard::new()
            .and_then(|mut cb| {
                cb.set_image(arboard::ImageData {
                    width: img.width() as usize,
                    height: img.height() as usize,
                    bytes: Cow::Borrowed(img.as_raw()),
                })
            })
            .map_err(|e| e.to_string())?;
        Ok(path.display().to_string())
    }
}

fn dim_outside(p: &egui::Painter, screen: Rect, hole: Option<Rect>) {
    let dim = Color32::from_black_alpha(130);
    match hole {
        None => {
            p.rect_filled(screen, 0.0, dim);
        }
        Some(h) => {
            p.rect_filled(Rect::from_min_max(screen.min, pos2(screen.max.x, h.min.y)), 0.0, dim);
            p.rect_filled(Rect::from_min_max(pos2(screen.min.x, h.max.y), screen.max), 0.0, dim);
            p.rect_filled(Rect::from_min_max(pos2(screen.min.x, h.min.y), pos2(h.min.x, h.max.y)), 0.0, dim);
            p.rect_filled(Rect::from_min_max(pos2(h.max.x, h.min.y), pos2(screen.max.x, h.max.y)), 0.0, dim);
        }
    }
}

struct App {
    rx: Receiver<Shot>,
    ov: Option<Overlay>,
    hotkey_err: Option<String>,
    _hk: GlobalHotKeyManager,
    _tray: tray_icon::TrayIcon,
}

impl App {
    fn begin(&mut self, ctx: &Context, shot: Shot) {
        let (w, h) = (shot.img.width() as usize, shot.img.height() as usize);
        let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], shot.img.as_raw());
        let tex = ctx.load_texture("shot", ci, egui::TextureOptions::LINEAR);
        let s = shot.scale.max(0.1);
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos2(shot.x as f32 / s, shot.y as f32 / s)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w as f32 / s, h as f32 / s)));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        self.ov = Some(Overlay {
            shot,
            tex,
            sel: None,
            editing: false,
            drag_start: None,
            items: vec![],
            tool: Tool::Rect,
            color: Color32::from_rgb(230, 40, 40),
            pending: None,
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }

    fn update(&mut self, ctx: &Context, _f: &mut eframe::Frame) {
        while let Ok(shot) = self.rx.try_recv() {
            self.begin(ctx, shot);
        }

        if let Some(err) = &self.hotkey_err {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.colored_label(Color32::RED, format!("단축키 등록 실패: {err}"));
                ui.label("다른 프로그램이 같은 단축키를 쓰는 중일 수 있습니다. 인자로 바꿔 실행: rshot.exe ctrl+alt+KeyA");
            });
            return;
        }

        let Some(ov) = self.ov.as_mut() else { return };
        match ov.show(ctx) {
            Action::None => {}
            Action::Cancel => self.finish(ctx),
            Action::Done => {
                let w = ctx.screen_rect().width();
                if let Err(e) = ov.export(w) {
                    eprintln!("export failed: {e}");
                }
                self.finish(ctx);
            }
        }
    }
}

impl App {
    fn finish(&mut self, ctx: &Context) {
        self.ov = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_visible(false)
            .with_decorations(false)
            .with_taskbar(false)
            .with_inner_size([400.0, 200.0]),
        ..Default::default()
    };

    eframe::run_native(
        "rshot",
        opts,
        Box::new(|cc| {
            // 한글 폰트
            if let Ok(bytes) = std::fs::read(FONT_PATH) {
                let mut fonts = egui::FontDefinitions::default();
                fonts.font_data.insert("kr".into(), egui::FontData::from_owned(bytes));
                for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    fonts.families.entry(fam).or_default().push("kr".into());
                }
                cc.egui_ctx.set_fonts(fonts);
            }

            // 단축키 (기본 Ctrl+Shift+A, 첫 인자로 변경 가능: "ctrl+alt+KeyS")
            let hk: HotKey = std::env::args()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(|| HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyA));
            let mgr = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
            let hotkey_err = mgr.register(hk).err().map(|e| e.to_string());
            if hotkey_err.is_some() {
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }

            // 트레이
            let menu = tray_icon::menu::Menu::new();
            let quit = tray_icon::menu::MenuItem::new("종료", true, None);
            menu.append(&quit).map_err(|e| e.to_string())?;
            let mut px = Vec::new();
            for _ in 0..32 * 32 {
                px.extend_from_slice(&[230, 40, 40, 255]);
            }
            let tray = tray_icon::TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("rshot (Ctrl+Shift+A)")
                .with_icon(tray_icon::Icon::from_rgba(px, 32, 32).map_err(|e| e.to_string())?)
                .build()
                .map_err(|e| e.to_string())?;

            // 이벤트 스레드: 단축키 -> 캡처 -> UI 깨우기 / 트레이 종료
            let (tx, rx) = channel();
            let ctx = cc.egui_ctx.clone();
            let quit_id = quit.id().clone();
            std::thread::spawn(move || {
                let hk_rx = GlobalHotKeyEvent::receiver();
                let menu_rx = tray_icon::menu::MenuEvent::receiver();
                loop {
                    while let Ok(e) = menu_rx.try_recv() {
                        if e.id == quit_id {
                            std::process::exit(0);
                        }
                    }
                    if let Ok(e) = hk_rx.recv_timeout(std::time::Duration::from_millis(100)) {
                        if e.state == HotKeyState::Pressed {
                            match capture_at_cursor() {
                                Ok(shot) => {
                                    let _ = tx.send(shot);
                                    // 숨겨진 창은 update 가 안 돌 수 있어 먼저 보이게 한다
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                                    ctx.request_repaint();
                                }
                                Err(e) => eprintln!("capture failed: {e}"),
                            }
                        }
                    }
                }
            });

            Ok(Box::new(App { rx, ov: None, hotkey_err, _hk: mgr, _tray: tray }))
        }),
    )
}
