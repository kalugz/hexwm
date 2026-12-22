mod config;

use config::Config;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::randr;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

const NUM_WORKSPACES: usize = 9;

const XK_RETURN: Keysym = 0xff0d;
const XK_SPACE: Keysym = 0x0020;
const XK_COMMA: Keysym = 0x002c;
const XK_MINUS: Keysym = 0x002d;
const XK_PERIOD: Keysym = 0x002e;
const XK_D: Keysym = 0x0064;
const XK_E: Keysym = 0x0065;
const XK_F: Keysym = 0x0066;
const XK_H: Keysym = 0x0068;
const XK_J: Keysym = 0x006a;
const XK_K: Keysym = 0x006b;
const XK_L: Keysym = 0x006c;
const XK_M: Keysym = 0x006d;
const XK_Q: Keysym = 0x0071;
const XK_R: Keysym = 0x0072;
const XK_T: Keysym = 0x0074;
const XK_1: Keysym = 0x0031;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Tiling,
    Monocle,
    Floating,
}

impl Layout {
    fn as_str(self) -> &'static str {
        match self {
            Layout::Tiling => "tiling",
            Layout::Monocle => "monocle",
            Layout::Floating => "floating",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Strut {
    left: u32,
    right: u32,
    top: u32,
    bottom: u32,
    left_start_y: u32,
    left_end_y: u32,
    right_start_y: u32,
    right_end_y: u32,
    top_start_x: u32,
    top_end_x: u32,
    bottom_start_x: u32,
    bottom_end_x: u32,
}

#[derive(Clone, Debug)]
struct Monitor {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    pad_left: u32,
    pad_right: u32,
    pad_top: u32,
    pad_bottom: u32,
    current_ws: usize,
}

impl Monitor {
    fn work_area(&self) -> (i32, i32, u32, u32) {
        let wx = self.x + self.pad_left as i32;
        let wy = self.y + self.pad_top as i32;
        let ww = self.w.saturating_sub(self.pad_left + self.pad_right).max(1);
        let wh = self.h.saturating_sub(self.pad_top + self.pad_bottom).max(1);
        (wx, wy, ww, wh)
    }
}

struct Keys {
    enter: Keycode,
    space: Keycode,
    comma: Keycode,
    minus: Keycode,
    period: Keycode,
    d: Keycode,
    e: Keycode,
    f: Keycode,
    h: Keycode,
    j: Keycode,
    k: Keycode,
    l: Keycode,
    m: Keycode,
    q: Keycode,
    r: Keycode,
    t: Keycode,
    ws: [Keycode; NUM_WORKSPACES],
}

struct CustomBind {
    mods: ModMask,
    keycode: Keycode,
    exec: String,
}

#[derive(Default)]
struct MatchedRule {
    floating: Option<bool>,
    workspace: Option<usize>,
    fullscreen: Option<bool>,
}

struct ScratchpadBind {
    mods: ModMask,
    keycode: Keycode,
    name: String,
}

struct NamedScratchpadState {
    win: Option<Window>,
    visible: bool,
    spawning_since: Option<std::time::Instant>,
}

struct Atoms {
    wm_protocols: Atom,
    wm_delete_window: Atom,
    utf8_string: Atom,
    net_supported: Atom,
    net_supporting_wm_check: Atom,
    net_wm_name: Atom,
    net_active_window: Atom,
    net_client_list: Atom,
    net_wm_state: Atom,
    net_wm_state_fullscreen: Atom,
    net_wm_state_demands_attention: Atom,
    net_wm_window_type: Atom,
    net_wm_window_type_dialog: Atom,
    net_wm_window_type_dock: Atom,
    net_wm_strut: Atom,
    net_wm_strut_partial: Atom,
    net_workarea: Atom,
    net_number_of_desktops: Atom,
    net_current_desktop: Atom,
    net_desktop_names: Atom,
    net_wm_desktop: Atom,
    hexwm_ipc_wake: Atom,
    hexwm_restart_state: Atom,
}

impl Atoms {
    fn new(conn: &RustConnection) -> Result<Self, Box<dyn Error>> {
        let intern = |name: &[u8]| -> Result<Atom, Box<dyn Error>> {
            Ok(conn.intern_atom(false, name)?.reply()?.atom)
        };

        Ok(Self {
            wm_protocols: intern(b"WM_PROTOCOLS")?,
            wm_delete_window: intern(b"WM_DELETE_WINDOW")?,
            utf8_string: intern(b"UTF8_STRING")?,
            net_supported: intern(b"_NET_SUPPORTED")?,
            net_supporting_wm_check: intern(b"_NET_SUPPORTING_WM_CHECK")?,
            net_wm_name: intern(b"_NET_WM_NAME")?,
            net_active_window: intern(b"_NET_ACTIVE_WINDOW")?,
            net_client_list: intern(b"_NET_CLIENT_LIST")?,
            net_wm_state: intern(b"_NET_WM_STATE")?,
            net_wm_state_fullscreen: intern(b"_NET_WM_STATE_FULLSCREEN")?,
            net_wm_state_demands_attention: intern(b"_NET_WM_STATE_DEMANDS_ATTENTION")?,
            net_wm_window_type: intern(b"_NET_WM_WINDOW_TYPE")?,
            net_wm_window_type_dialog: intern(b"_NET_WM_WINDOW_TYPE_DIALOG")?,
            net_wm_window_type_dock: intern(b"_NET_WM_WINDOW_TYPE_DOCK")?,
            net_wm_strut: intern(b"_NET_WM_STRUT")?,
            net_wm_strut_partial: intern(b"_NET_WM_STRUT_PARTIAL")?,
            net_workarea: intern(b"_NET_WORKAREA")?,
            net_number_of_desktops: intern(b"_NET_NUMBER_OF_DESKTOPS")?,
            net_current_desktop: intern(b"_NET_CURRENT_DESKTOP")?,
            net_desktop_names: intern(b"_NET_DESKTOP_NAMES")?,
            net_wm_desktop: intern(b"_NET_WM_DESKTOP")?,
            hexwm_ipc_wake: intern(b"_HEXWM_IPC_WAKE")?,
            hexwm_restart_state: intern(b"_HEXWM_RESTART_STATE")?,
        })
    }
}

struct Workspace {
    clients: Vec<Window>,
    focused: Option<Window>,
    fullscreen: Option<Window>,
    master_ratio: f32,
    layout: Layout,
    home_mon: Option<usize>,
}

impl Workspace {
    fn new(master_ratio: f32) -> Self {
        Self {
            clients: Vec::new(),
            focused: None,
            fullscreen: None,
            master_ratio,
            layout: Layout::Tiling,
            home_mon: None,
        }
    }
}

enum DragMode {
    Move,
    Resize,
    TileMove,
}

struct DragState {
    win: Window,
    mode: DragMode,
    start_root_x: i32,
    start_root_y: i32,
    start_win_x: i32,
    start_win_y: i32,
    start_win_w: i32,
    start_win_h: i32,
}

struct Wm {
    conn: RustConnection,
    root: Window,
    wm_check_win: Window,
    screen_w: u32,
    screen_h: u32,
    config: Config,
    monitors: Vec<Monitor>,
    focused_mon: usize,
    workspaces: Vec<Workspace>,
    docks: HashMap<Window, Strut>,
    floating: HashSet<Window>,
    urgent: HashSet<Window>,
    scratchpad: Vec<Window>,
    scratchpad_visible: bool,
    scratchpad_focused: Option<Window>,
    named_scratchpads: HashMap<String, NamedScratchpadState>,
    drag: Option<DragState>,
    ignore_unmap: HashMap<Window, usize>,
    keys: Keys,
    custom_binds: Vec<CustomBind>,
    scratchpad_binds: Vec<ScratchpadBind>,
    atoms: Atoms,
    ipc_rx: Option<Receiver<(String, mpsc::Sender<String>)>>,
    ipc_subscribers: std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>,
    ipc_path: PathBuf,
    last_bar_tag: String,
    last_ipc_state: String,
    running: bool,
    restart_requested: bool,
}

impl Wm {
    fn new(is_restart: bool) -> Result<Self, Box<dyn Error>> {
        let config = Config::load();

        let (conn, screen_num) = RustConnection::connect(None)?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let screen_w = u32::from(screen.width_in_pixels);
        let screen_h = u32::from(screen.height_in_pixels);

        let root_attrs = ChangeWindowAttributesAux::new()
            .event_mask(EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY);
        conn.change_window_attributes(root, &root_attrs)?
            .check()
            .map_err(|_| "Another window manager is already running on this display")?;

        let _ = randr::select_input(
            &conn,
            root,
            randr::NotifyMask::SCREEN_CHANGE
                | randr::NotifyMask::OUTPUT_CHANGE
                | randr::NotifyMask::CRTC_CHANGE,
        );

        let atoms = Atoms::new(&conn)?;

        let wm_check_win = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            wm_check_win,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )?;

        let mut ws_keys = [0u8; NUM_WORKSPACES];
        for (i, slot) in ws_keys.iter_mut().enumerate() {
            *slot = keysym_to_keycode(&conn, XK_1 + i as Keysym)
                .ok_or("Missing digit keys 1-9 in keyboard mapping")?;
        }

        let keys = Keys {
            enter: keysym_to_keycode(&conn, XK_RETURN).ok_or("Missing Return key")?,
            space: keysym_to_keycode(&conn, XK_SPACE).ok_or("Missing Space key")?,
            comma: keysym_to_keycode(&conn, XK_COMMA).ok_or("Missing Comma key")?,
            minus: keysym_to_keycode(&conn, XK_MINUS).ok_or("Missing Minus key")?,
            period: keysym_to_keycode(&conn, XK_PERIOD).ok_or("Missing Period key")?,
            d: keysym_to_keycode(&conn, XK_D).ok_or("Missing D key")?,
            e: keysym_to_keycode(&conn, XK_E).ok_or("Missing E key")?,
            f: keysym_to_keycode(&conn, XK_F).ok_or("Missing F key")?,
            h: keysym_to_keycode(&conn, XK_H).ok_or("Missing H key")?,
            j: keysym_to_keycode(&conn, XK_J).ok_or("Missing J key")?,
            k: keysym_to_keycode(&conn, XK_K).ok_or("Missing K key")?,
            l: keysym_to_keycode(&conn, XK_L).ok_or("Missing L key")?,
            m: keysym_to_keycode(&conn, XK_M).ok_or("Missing M key")?,
            q: keysym_to_keycode(&conn, XK_Q).ok_or("Missing Q key")?,
            r: keysym_to_keycode(&conn, XK_R).ok_or("Missing R key")?,
            t: keysym_to_keycode(&conn, XK_T).ok_or("Missing T key")?,
            ws: ws_keys,
        };

        let custom_binds = resolve_custom_binds(&conn, &config);
        let scratchpad_binds = resolve_scratchpad_binds(&conn, &config);

        let rects = detect_monitors(&conn, root, screen_w, screen_h);
        let monitors: Vec<Monitor> = rects
            .into_iter()
            .enumerate()
            .map(|(i, (x, y, w, h))| Monitor {
                x,
                y,
                w,
                h,
                pad_left: 0,
                pad_right: 0,
                pad_top: 0,
                pad_bottom: 0,
                current_ws: i.min(NUM_WORKSPACES - 1),
            })
            .collect();

        let ratio = config.master_ratio.clamp(0.2, 0.8);
        let mut workspaces: Vec<Workspace> = (0..NUM_WORKSPACES)
            .map(|_| Workspace::new(ratio))
            .collect();
        for (i, mon) in monitors.iter().enumerate() {
            workspaces[mon.current_ws].home_mon = Some(i);
        }

        let ipc_path = ipc_socket_path();

        let mut wm = Self {
            conn,
            root,
            wm_check_win,
            screen_w,
            screen_h,
            config,
            monitors,
            focused_mon: 0,
            workspaces,
            docks: HashMap::new(),
            floating: HashSet::new(),
            urgent: HashSet::new(),
            scratchpad: Vec::new(),
            scratchpad_visible: false,
            scratchpad_focused: None,
            named_scratchpads: HashMap::new(),
            drag: None,
            ignore_unmap: HashMap::new(),
            keys,
            custom_binds,
            scratchpad_binds,
            atoms,
            ipc_rx: None,
            ipc_subscribers: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            ipc_path,
            last_bar_tag: String::new(),
            last_ipc_state: String::new(),
            running: true,
            restart_requested: false,
        };

        wm.setup_ewmh()?;
        wm.recompute_struts()?;
        wm.grab_inputs()?;
        wm.restore_or_adopt_windows()?;
        wm.conn.flush()?;

        match start_ipc_server(
            wm.ipc_path.clone(),
            wm.wm_check_win,
            wm.atoms.hexwm_ipc_wake,
            wm.ipc_subscribers.clone(),
        ) {
            Ok(rx) => {
                wm.ipc_rx = Some(rx);
                eprintln!("[hexwm] IPC socket listening at {}", wm.ipc_path.display());
            }
            Err(err) => {
                eprintln!("[hexwm] Failed to start IPC server: {}", err);
            }
        }

        if !is_restart {
            for cmd in &wm.config.autostart {
                spawn_shell(cmd);
            }
        }

        eprintln!(
            "[hexwm] Started | monitors: {} | mod: {} | terminal: {} | binds: {} | rules: {}",
            wm.monitors.len(),
            wm.config.mod_key,
            wm.config.terminal,
            wm.custom_binds.len(),
            wm.config.rules.len()
        );
        for (i, mon) in wm.monitors.iter().enumerate() {
            eprintln!(
                "  [{}] {}x{}+{}+{} (workspace {})",
                i,
                mon.w,
                mon.h,
                mon.x,
                mon.y,
                mon.current_ws + 1
            );
        }
        Ok(wm)
    }

    fn current_ws(&self) -> usize {
        self.monitors[self.focused_mon].current_ws
    }

    fn find_monitor_for_ws(&self, ws_idx: usize) -> Option<usize> {
        self.monitors.iter().position(|m| m.current_ws == ws_idx)
    }

    fn is_floating_on(&self, ws_idx: usize, win: Window) -> bool {
        self.workspaces[ws_idx].layout == Layout::Floating || self.floating.contains(&win)
    }

    fn layout_tag(&self) -> String {
        let ws = &self.workspaces[self.current_ws()];
        match ws.layout {
            Layout::Tiling => "[T]".into(),
            Layout::Floating => "[F]".into(),
            Layout::Monocle => {
                let tiled: Vec<Window> = ws
                    .clients
                    .iter()
                    .copied()
                    .filter(|w| !self.floating.contains(w))
                    .collect();
                if tiled.len() <= 1 {
                    "[M]".into()
                } else {
                    let idx = ws
                        .focused
                        .and_then(|f| tiled.iter().position(|&w| w == f))
                        .map(|i| i + 1)
                        .unwrap_or(1);
                    format!("[M {}/{}]", idx, tiled.len())
                }
            }
        }
    }

    fn build_state_json(&self) -> String {
        let ws_idx = self.current_ws();
        let ws = &self.workspaces[ws_idx];
        let focused_win = self.scratchpad_focused.or(ws.focused);
        let (focused_id, focused_class, focused_title) = match focused_win {
            Some(win) => {
                let (inst, cls) = self.get_window_class(win);
                let cname = if !cls.is_empty() { cls } else { inst };
                let title = self.get_window_title(win);
                (
                    format!("\"0x{:x}\"", win),
                    json_escape(&cname),
                    json_escape(&title),
                )
            }
            None => ("null".into(), String::new(), String::new()),
        };

        let occupied: Vec<String> = self
            .workspaces
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.clients.is_empty())
            .map(|(i, _)| (i + 1).to_string())
            .collect();

        let urgent_ws: Vec<String> = self
            .workspaces
            .iter()
            .enumerate()
            .filter(|(_, w)| w.clients.iter().any(|c| self.urgent.contains(c)))
            .map(|(i, _)| (i + 1).to_string())
            .collect();

        let sp_count = self.scratchpad.len()
            + self
                .named_scratchpads
                .values()
                .filter(|s| s.win.is_some())
                .count();

        format!(
            "{{\"event\":\"state\",\"monitor\":{},\"workspace\":{},\"layout\":\"{}\",\"layout_tag\":\"{}\",\"focused_id\":{},\"focused_class\":\"{}\",\"focused_title\":\"{}\",\"clients\":{},\"scratchpad\":{},\"occupied\":[{}],\"urgent\":[{}]}}",
            self.focused_mon,
            ws_idx + 1,
            ws.layout.as_str(),
            json_escape(&self.layout_tag()),
            focused_id,
            focused_class,
            focused_title,
            ws.clients.len(),
            sp_count,
            occupied.join(","),
            urgent_ws.join(","),
        )
    }

    fn format_clients(&self, as_json: bool) -> String {
        struct Entry {
            win: Window,
            instance: String,
            class: String,
            title: String,
            workspace: Option<usize>,
            monitor: Option<usize>,
            scratchpad: Option<String>,
            focused: bool,
            floating: bool,
            fullscreen: bool,
            urgent: bool,
            visible: bool,
        }

        let mut entries = Vec::new();

        for (ws_idx, ws) in self.workspaces.iter().enumerate() {
            let mon_idx = self.find_monitor_for_ws(ws_idx);
            let visible = mon_idx.is_some();
            for &win in &ws.clients {
                let (instance, class) = self.get_window_class(win);
                let title = self.get_window_title(win);
                entries.push(Entry {
                    win,
                    instance,
                    class,
                    title,
                    workspace: Some(ws_idx + 1),
                    monitor: mon_idx,
                    scratchpad: None,
                    focused: self.is_focused_win(win),
                    floating: ws.layout == Layout::Floating || self.floating.contains(&win),
                    fullscreen: ws.fullscreen == Some(win),
                    urgent: self.urgent.contains(&win),
                    visible,
                });
            }
        }

        for &win in &self.scratchpad {
            let (instance, class) = self.get_window_class(win);
            let title = self.get_window_title(win);
            entries.push(Entry {
                win,
                instance,
                class,
                title,
                workspace: None,
                monitor: if self.scratchpad_visible {
                    Some(self.focused_mon)
                } else {
                    None
                },
                scratchpad: Some("default".into()),
                focused: self.is_focused_win(win),
                floating: true,
                fullscreen: false,
                urgent: self.urgent.contains(&win),
                visible: self.scratchpad_visible,
            });
        }

        let mut named: Vec<(&String, &NamedScratchpadState)> =
            self.named_scratchpads.iter().collect();
        named.sort_by(|(a, _), (b, _)| a.cmp(b));
        for (name, st) in named {
            let Some(win) = st.win else {
                continue;
            };
            let (instance, class) = self.get_window_class(win);
            let title = self.get_window_title(win);
            entries.push(Entry {
                win,
                instance,
                class,
                title,
                workspace: None,
                monitor: if st.visible {
                    Some(self.focused_mon)
                } else {
                    None
                },
                scratchpad: Some(name.clone()),
                focused: self.is_focused_win(win),
                floating: true,
                fullscreen: false,
                urgent: self.urgent.contains(&win),
                visible: st.visible,
            });
        }

        if as_json {
            let items: Vec<String> = entries
                .iter()
                .map(|e| {
                    let ws_val = e
                        .workspace
                        .map(|w| w.to_string())
                        .unwrap_or_else(|| "null".into());
                    let mon_val = e
                        .monitor
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "null".into());
                    let sp_val = e
                        .scratchpad
                        .as_ref()
                        .map(|s| format!("\"{}\"", json_escape(s)))
                        .unwrap_or_else(|| "null".into());
                    format!(
                        "{{\"id\":\"0x{:x}\",\"instance\":\"{}\",\"class\":\"{}\",\"title\":\"{}\",\"workspace\":{},\"monitor\":{},\"scratchpad\":{},\"focused\":{},\"floating\":{},\"fullscreen\":{},\"urgent\":{},\"visible\":{}}}",
                        e.win,
                        json_escape(&e.instance),
                        json_escape(&e.class),
                        json_escape(&e.title),
                        ws_val,
                        mon_val,
                        sp_val,
                        e.focused,
                        e.floating,
                        e.fullscreen,
                        e.urgent,
                        e.visible,
                    )
                })
                .collect();
            return format!("[{}]", items.join(","));
        }

        entries
            .iter()
            .map(|e| {
                let loc = if let Some(ws) = e.workspace {
                    format!("ws={}", ws)
                } else if let Some(ref sp) = e.scratchpad {
                    format!("sp={}", sp)
                } else {
                    "-".into()
                };
                let mut flags = String::new();
                if e.focused {
                    flags.push('*');
                }
                if e.floating {
                    flags.push('f');
                }
                if e.fullscreen {
                    flags.push('F');
                }
                if e.urgent {
                    flags.push('!');
                }
                if flags.is_empty() {
                    flags.push('-');
                }
                let cls = if !e.class.is_empty() {
                    &e.class
                } else if !e.instance.is_empty() {
                    &e.instance
                } else {
                    "-"
                };
                format!("0x{:08x}\t{}\t[{}]\t{}\t{}", e.win, loc, flags, cls, e.title)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn focus_window_by_id(&mut self, win: Window) -> Result<(), Box<dyn Error>> {
        if let Some(ws_idx) = self.find_client_ws(win) {
            if self.find_monitor_for_ws(ws_idx) != Some(self.focused_mon) {
                self.switch_workspace(ws_idx)?;
            }
            self.focus(Some(win))?;
            return Ok(());
        }
        if self.scratchpad.contains(&win) {
            if !self.scratchpad_visible {
                self.toggle_scratchpad()?;
            }
            self.focus(Some(win))?;
            return Ok(());
        }
        if let Some(name) = self.find_named_scratchpad_by_win(win) {
            if !self.is_named_scratchpad_visible(win) {
                self.toggle_named_scratchpad(&name)?;
            }
            self.focus(Some(win))?;
            return Ok(());
        }
        Err(format!("window 0x{:x} not found", win).into())
    }

    fn broadcast_subscribers(&mut self) {
        if self.drag.is_some() {
            return;
        }
        let has_subs = self
            .ipc_subscribers
            .lock()
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if !has_subs {
            return;
        }
        let state = self.build_state_json();
        if state == self.last_ipc_state {
            return;
        }
        self.last_ipc_state = state.clone();
        if let Ok(mut subs) = self.ipc_subscribers.lock() {
            subs.retain_mut(|stream| writeln!(stream, "{}", state).is_ok());
        }
    }

    fn notify_bar(&mut self) {
        let tag = self.layout_tag();
        if tag != self.last_bar_tag {
            self.last_bar_tag = tag;
            spawn_shell("polybar-msg action \"#hexwm.hook.0\" >/dev/null 2>&1");
        }
        self.broadcast_subscribers();
    }

    fn process_ipc(&mut self) -> Result<(), Box<dyn Error>> {
        let mut pending = Vec::new();
        if let Some(ref rx) = self.ipc_rx {
            while let Ok(item) = rx.try_recv() {
                pending.push(item);
            }
        }
        for (cmd, resp_tx) in pending {
            let reply = self.handle_ipc(&cmd);
            let _ = resp_tx.send(reply);
        }
        Ok(())
    }

    fn handle_ipc(&mut self, cmd: &str) -> String {
        let parts: Vec<&str> = cmd.split_whitespace().collect();
        match parts.as_slice() {
            ["reload"] => match self.reload_config() {
                Ok(()) => "ok".into(),
                Err(e) => format!("err: {}", e),
            },
            ["layout"] => self.workspaces[self.current_ws()].layout.as_str().into(),
            ["layout", arg] => {
                let res = match arg.to_lowercase().as_str() {
                    "tiling" | "tile" => self.set_layout(Layout::Tiling),
                    "monocle" => self.set_layout(Layout::Monocle),
                    "floating" | "float" => self.set_layout(Layout::Floating),
                    "next" | "toggle" => self.toggle_layout(),
                    _ => return format!("err: unknown layout '{}'", arg),
                };
                match res {
                    Ok(()) => self.workspaces[self.current_ws()].layout.as_str().into(),
                    Err(e) => format!("err: {}", e),
                }
            }
            ["layout-tag"] => self.layout_tag(),
            ["status", "--json"] | ["status", "-j"] => self.build_state_json(),
            ["clients"] => self.format_clients(false),
            ["clients", "--json"] | ["clients", "-j"] | ["clients", "json"] => {
                self.format_clients(true)
            }
            ["__subscribe_snapshot"] => {
                let state = self.build_state_json();
                self.last_ipc_state = state.clone();
                state
            }
            ["status"] => {
                let ws_idx = self.current_ws();
                let ws = &self.workspaces[ws_idx];
                format!(
                    "monitor={} workspace={} layout={} clients={} scratchpad={}",
                    self.focused_mon,
                    ws_idx + 1,
                    ws.layout.as_str(),
                    ws.clients.len(),
                    self.scratchpad.len()
                        + self
                            .named_scratchpads
                            .values()
                            .filter(|s| s.win.is_some())
                            .count()
                )
            }
            ["workspace", n] => match n.parse::<usize>() {
                Ok(idx) if (1..=NUM_WORKSPACES).contains(&idx) => {
                    match self.switch_workspace(idx - 1) {
                        Ok(()) => "ok".into(),
                        Err(e) => format!("err: {}", e),
                    }
                }
                _ => format!("err: invalid workspace '{}'", n),
            },
            ["focus", arg] => {
                if let Some(win) = parse_window_id(arg) {
                    match self.focus_window_by_id(win) {
                        Ok(()) => "ok".into(),
                        Err(e) => format!("err: {}", e),
                    }
                } else {
                    let step = match arg.to_lowercase().as_str() {
                        "next" | "down" => 1,
                        "prev" | "up" => -1,
                        _ => return format!("err: unknown focus target '{}'", arg),
                    };
                    match self.cycle_focus(step) {
                        Ok(()) => "ok".into(),
                        Err(e) => format!("err: {}", e),
                    }
                }
            }
            ["scratchpad"] => match self.toggle_scratchpad() {
                Ok(()) => "ok".into(),
                Err(e) => format!("err: {}", e),
            },
            ["scratchpad", name] => match self.toggle_named_scratchpad(name) {
                Ok(()) => "ok".into(),
                Err(e) => format!("err: {}", e),
            },
            ["close"] => match self.close_focused() {
                Ok(()) => "ok".into(),
                Err(e) => format!("err: {}", e),
            },
            ["restart"] => {
                self.restart_requested = true;
                self.running = false;
                "ok".into()
            }
            ["quit"] => {
                self.running = false;
                "ok".into()
            }
            ["help"] => "commands: reload | restart | layout [tiling|monocle|floating|next] | layout-tag | status [--json] | clients [--json] | subscribe | workspace <1-9> | focus <next|prev|win_id> | scratchpad [name] | close | quit".into(),
            _ => format!("err: unknown command '{}'", cmd),
        }
    }

    fn setup_ewmh(&self) -> Result<(), Box<dyn Error>> {
        let win_atom = Atom::from(AtomEnum::WINDOW);
        let atom_atom = Atom::from(AtomEnum::ATOM);
        let card_atom = Atom::from(AtomEnum::CARDINAL);

        let supported = [
            self.atoms.net_supported,
            self.atoms.net_supporting_wm_check,
            self.atoms.net_wm_name,
            self.atoms.net_active_window,
            self.atoms.net_client_list,
            self.atoms.net_wm_state,
            self.atoms.net_wm_state_fullscreen,
            self.atoms.net_wm_state_demands_attention,
            self.atoms.net_wm_window_type,
            self.atoms.net_wm_window_type_dialog,
            self.atoms.net_wm_window_type_dock,
            self.atoms.net_wm_strut,
            self.atoms.net_wm_strut_partial,
            self.atoms.net_workarea,
            self.atoms.net_number_of_desktops,
            self.atoms.net_current_desktop,
            self.atoms.net_desktop_names,
            self.atoms.net_wm_desktop,
        ];

        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_supported,
            atom_atom,
            &supported,
        )?;

        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_supporting_wm_check,
            win_atom,
            &[self.wm_check_win],
        )?;
        self.conn.change_property32(
            PropMode::REPLACE,
            self.wm_check_win,
            self.atoms.net_supporting_wm_check,
            win_atom,
            &[self.wm_check_win],
        )?;
        self.conn.change_property8(
            PropMode::REPLACE,
            self.wm_check_win,
            self.atoms.net_wm_name,
            self.atoms.utf8_string,
            b"hexwm",
        )?;

        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_number_of_desktops,
            card_atom,
            &[NUM_WORKSPACES as u32],
        )?;
        self.conn.change_property8(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_desktop_names,
            self.atoms.utf8_string,
            b"1\02\03\04\05\06\07\08\09\0",
        )?;

        self.update_current_desktop()?;
        self.update_client_list()?;
        Ok(())
    }

    fn update_current_desktop(&self) -> Result<(), Box<dyn Error>> {
        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_current_desktop,
            Atom::from(AtomEnum::CARDINAL),
            &[self.current_ws() as u32],
        )?;
        Ok(())
    }

    fn update_workarea(&self) -> Result<(), Box<dyn Error>> {
        let mut data = Vec::with_capacity(NUM_WORKSPACES * 4);
        let fallback = self.monitors[0].work_area();
        for ws_idx in 0..NUM_WORKSPACES {
            let (wx, wy, ww, wh) = self
                .find_monitor_for_ws(ws_idx)
                .map(|m| self.monitors[m].work_area())
                .unwrap_or(fallback);
            data.push(wx.max(0) as u32);
            data.push(wy.max(0) as u32);
            data.push(ww);
            data.push(wh);
        }
        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_workarea,
            Atom::from(AtomEnum::CARDINAL),
            &data,
        )?;
        Ok(())
    }

    fn update_client_list(&self) -> Result<(), Box<dyn Error>> {
        let all_clients: Vec<Window> = self
            .workspaces
            .iter()
            .flat_map(|ws| ws.clients.iter().copied())
            .chain(self.scratchpad.iter().copied())
            .chain(self.named_scratchpads.values().filter_map(|s| s.win))
            .collect();

        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_client_list,
            Atom::from(AtomEnum::WINDOW),
            &all_clients,
        )?;
        Ok(())
    }

    fn set_window_desktop(&self, win: Window, ws_idx: usize) {
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.net_wm_desktop,
            Atom::from(AtomEnum::CARDINAL),
            &[ws_idx as u32],
        );
    }

    fn is_dock(&self, win: Window) -> bool {
        self.conn
            .get_property(
                false,
                win,
                self.atoms.net_wm_window_type,
                AtomEnum::ATOM,
                0,
                16,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| {
                r.value32()
                    .map(|mut atoms| atoms.any(|a| a == self.atoms.net_wm_window_type_dock))
            })
            .unwrap_or(false)
    }

    fn read_strut(&self, win: Window) -> Strut {
        if let Some(vals) = self
            .conn
            .get_property(
                false,
                win,
                self.atoms.net_wm_strut_partial,
                AtomEnum::CARDINAL,
                0,
                12,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect::<Vec<u32>>()))
        {
            if vals.len() >= 12 {
                return Strut {
                    left: vals[0],
                    right: vals[1],
                    top: vals[2],
                    bottom: vals[3],
                    left_start_y: vals[4],
                    left_end_y: vals[5],
                    right_start_y: vals[6],
                    right_end_y: vals[7],
                    top_start_x: vals[8],
                    top_end_x: vals[9],
                    bottom_start_x: vals[10],
                    bottom_end_x: vals[11],
                };
            }
        }

        if let Some(vals) = self
            .conn
            .get_property(false, win, self.atoms.net_wm_strut, AtomEnum::CARDINAL, 0, 4)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect::<Vec<u32>>()))
        {
            if vals.len() >= 4 {
                let max_x = self.screen_w.saturating_sub(1);
                let max_y = self.screen_h.saturating_sub(1);
                return Strut {
                    left: vals[0],
                    right: vals[1],
                    top: vals[2],
                    bottom: vals[3],
                    left_start_y: 0,
                    left_end_y: max_y,
                    right_start_y: 0,
                    right_end_y: max_y,
                    top_start_x: 0,
                    top_end_x: max_x,
                    bottom_start_x: 0,
                    bottom_end_x: max_x,
                };
            }
        }

        Strut::default()
    }

    fn register_dock(&mut self, win: Window) -> Result<(), Box<dyn Error>> {
        let attrs = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        let _ = self.conn.change_window_attributes(win, &attrs);

        let strut = self.read_strut(win);
        self.docks.insert(win, strut);
        eprintln!(
            "[hexwm] Dock 0x{:x} | strut top={} bottom={} left={} right={}",
            win, strut.top, strut.bottom, strut.left, strut.right
        );

        self.recompute_struts()?;
        self.tile_all()?;
        Ok(())
    }

    fn recompute_struts(&mut self) -> Result<(), Box<dyn Error>> {
        let sw = self.screen_w as i32;
        let sh = self.screen_h as i32;

        for mon in &mut self.monitors {
            mon.pad_left = 0;
            mon.pad_right = 0;
            mon.pad_top = 0;
            mon.pad_bottom = 0;

            let mx = mon.x;
            let my = mon.y;
            let mw = mon.w as i32;
            let mh = mon.h as i32;

            for strut in self.docks.values() {
                if strut.top > 0
                    && (strut.top_end_x as i32) >= mx
                    && (strut.top_start_x as i32) < mx + mw
                {
                    let r = (strut.top as i32 - my).max(0) as u32;
                    if r < mon.h {
                        mon.pad_top = mon.pad_top.max(r);
                    }
                }
                if strut.bottom > 0
                    && (strut.bottom_end_x as i32) >= mx
                    && (strut.bottom_start_x as i32) < mx + mw
                {
                    let r = ((my + mh) - (sh - strut.bottom as i32)).max(0) as u32;
                    if r < mon.h {
                        mon.pad_bottom = mon.pad_bottom.max(r);
                    }
                }
                if strut.left > 0
                    && (strut.left_end_y as i32) >= my
                    && (strut.left_start_y as i32) < my + mh
                {
                    let r = (strut.left as i32 - mx).max(0) as u32;
                    if r < mon.w {
                        mon.pad_left = mon.pad_left.max(r);
                    }
                }
                if strut.right > 0
                    && (strut.right_end_y as i32) >= my
                    && (strut.right_start_y as i32) < my + mh
                {
                    let r = ((mx + mw) - (sw - strut.right as i32)).max(0) as u32;
                    if r < mon.w {
                        mon.pad_right = mon.pad_right.max(r);
                    }
                }
            }
        }

        self.update_workarea()?;
        Ok(())
    }

    fn raise_docks(&self) {
        for &dock in self.docks.keys() {
            let _ = self.conn.configure_window(
                dock,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            );
        }
    }

    fn grab_inputs(&self) -> Result<(), Box<dyn Error>> {
        let mod_mask = self.config.mod_mask();
        let mut bindings = vec![
            (mod_mask, self.keys.enter),
            (mod_mask, self.keys.space),
            (mod_mask, self.keys.comma),
            (mod_mask, self.keys.minus),
            (mod_mask, self.keys.period),
            (mod_mask, self.keys.d),
            (mod_mask, self.keys.q),
            (mod_mask, self.keys.t),
            (mod_mask, self.keys.h),
            (mod_mask, self.keys.j),
            (mod_mask, self.keys.k),
            (mod_mask, self.keys.l),
            (mod_mask, self.keys.m),
            (mod_mask, self.keys.f),
            (mod_mask | ModMask::SHIFT, self.keys.comma),
            (mod_mask | ModMask::SHIFT, self.keys.minus),
            (mod_mask | ModMask::SHIFT, self.keys.period),
            (mod_mask | ModMask::SHIFT, self.keys.e),
            (mod_mask | ModMask::SHIFT, self.keys.r),
        ];

        for &kc in &self.keys.ws {
            bindings.push((mod_mask, kc));
            bindings.push((mod_mask | ModMask::SHIFT, kc));
        }

        for bind in &self.custom_binds {
            bindings.push((bind.mods, bind.keycode));
        }

        for bind in &self.scratchpad_binds {
            bindings.push((bind.mods, bind.keycode));
        }

        let ignored = [
            ModMask::from(0u16),
            ModMask::LOCK,
            ModMask::M2,
            ModMask::LOCK | ModMask::M2,
        ];

        for &(mods, keycode) in &bindings {
            for &extra in &ignored {
                self.conn.grab_key(
                    false,
                    self.root,
                    mods | extra,
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?;
            }
        }

        let pointer_mask =
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        for button in [ButtonIndex::M1, ButtonIndex::M3] {
            for &extra in &ignored {
                self.conn.grab_button(
                    false,
                    self.root,
                    pointer_mask,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    NONE,
                    NONE,
                    button,
                    mod_mask | extra,
                )?;
            }
        }
        Ok(())
    }

    fn reload_monitors(&mut self) -> Result<(), Box<dyn Error>> {
        if let Ok(geom) = self.conn.get_geometry(self.root)?.reply() {
            self.screen_w = u32::from(geom.width);
            self.screen_h = u32::from(geom.height);
        }

        let new_rects = detect_monitors(&self.conn, self.root, self.screen_w, self.screen_h);
        let same = new_rects.len() == self.monitors.len()
            && new_rects
                .iter()
                .zip(&self.monitors)
                .all(|(&(x, y, w, h), m)| m.x == x && m.y == y && m.w == w && m.h == h);
        if same {
            return Ok(());
        }

        let old_visible: HashSet<usize> = self.monitors.iter().map(|m| m.current_ws).collect();
        let mut used_ws: HashSet<usize> = HashSet::new();
        let mut new_monitors = Vec::with_capacity(new_rects.len());

        for (i, (x, y, w, h)) in new_rects.into_iter().enumerate() {
            let ws = self
                .monitors
                .get(i)
                .map(|m| m.current_ws)
                .filter(|ws| !used_ws.contains(ws))
                .unwrap_or_else(|| {
                    (0..NUM_WORKSPACES)
                        .find(|ws| !used_ws.contains(ws))
                        .unwrap_or(0)
                });
            used_ws.insert(ws);
            new_monitors.push(Monitor {
                x,
                y,
                w,
                h,
                pad_left: 0,
                pad_right: 0,
                pad_top: 0,
                pad_bottom: 0,
                current_ws: ws,
            });
        }

        for &ws_idx in &old_visible {
            if !used_ws.contains(&ws_idx) {
                for &win in &self.workspaces[ws_idx].clients {
                    *self.ignore_unmap.entry(win).or_insert(0) += 1;
                    let _ = self.conn.unmap_window(win);
                }
            }
        }

        for &ws_idx in &used_ws {
            if !old_visible.contains(&ws_idx) {
                for &win in &self.workspaces[ws_idx].clients {
                    let _ = self.conn.map_window(win);
                }
            }
        }

        self.monitors = new_monitors;
        if self.focused_mon >= self.monitors.len() {
            self.focused_mon = self.monitors.len().saturating_sub(1);
        }

        eprintln!("[hexwm] Detected monitors ({}):", self.monitors.len());
        for (i, m) in self.monitors.iter().enumerate() {
            eprintln!(
                "  [{}] {}x{}+{}+{} (workspace {})",
                i,
                m.w,
                m.h,
                m.x,
                m.y,
                m.current_ws + 1
            );
        }

        self.recompute_struts()?;
        self.update_current_desktop()?;
        self.tile_all()?;
        let cur_ws = self.current_ws();
        let next_focus = self.workspaces[cur_ws]
            .focused
            .or_else(|| self.workspaces[cur_ws].clients.first().copied());
        self.focus(next_focus)?;
        Ok(())
    }

    fn reload_config(&mut self) -> Result<(), Box<dyn Error>> {
        let new_config = match Config::try_load() {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("[hexwm] Config reload failed (keeping active config): {}", err);
                notify_error("hexwm config error", &err);
                return Err(err.into());
            }
        };
        self.config = new_config;
        self.custom_binds = resolve_custom_binds(&self.conn, &self.config);
        self.scratchpad_binds = resolve_scratchpad_binds(&self.conn, &self.config);

        self.conn.ungrab_key(0, self.root, ModMask::ANY)?;
        self.conn
            .ungrab_button(ButtonIndex::ANY, self.root, ModMask::ANY)?;
        self.grab_inputs()?;

        self.reload_monitors()?;
        self.recompute_struts()?;
        self.tile_all()?;
        let cur_focus = self
            .scratchpad_focused
            .or(self.workspaces[self.current_ws()].focused);
        self.focus(cur_focus)?;
        eprintln!(
            "[hexwm] Reloaded config.toml (custom binds: {}, rules: {})",
            self.custom_binds.len(),
            self.config.rules.len()
        );
        Ok(())
    }

    fn save_restart_state(&self) -> Result<(), Box<dyn Error>> {
        let mut lines = Vec::new();
        lines.push(format!("focused_mon {}", self.focused_mon));
        for (i, mon) in self.monitors.iter().enumerate() {
            lines.push(format!("mon {} {}", i, mon.current_ws));
        }
        for (i, ws) in self.workspaces.iter().enumerate() {
            let clients = ws
                .clients
                .iter()
                .map(|w| w.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let home = ws
                .home_mon
                .map(|m| m.to_string())
                .unwrap_or_else(|| "-".into());
            let focused = ws
                .focused
                .map(|w| w.to_string())
                .unwrap_or_else(|| "-".into());
            let fs = ws
                .fullscreen
                .map(|w| w.to_string())
                .unwrap_or_else(|| "-".into());
            lines.push(format!(
                "ws {} {} {} {} {} {} {}",
                i,
                ws.layout.as_str(),
                ws.master_ratio,
                home,
                focused,
                fs,
                if clients.is_empty() { "-" } else { &clients }
            ));
        }
        let floating = self
            .floating
            .iter()
            .map(|w| w.to_string())
            .collect::<Vec<_>>()
            .join(",");
        lines.push(format!(
            "floating {}",
            if floating.is_empty() { "-" } else { &floating }
        ));
        for (name, st) in &self.named_scratchpads {
            if let Some(win) = st.win {
                lines.push(format!(
                    "named_sp {} {} {}",
                    if st.visible { 1 } else { 0 },
                    win,
                    name
                ));
            }
        }
        let sp_clients = self
            .scratchpad
            .iter()
            .map(|w| w.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let sp_focus = self
            .scratchpad_focused
            .map(|w| w.to_string())
            .unwrap_or_else(|| "-".into());
        lines.push(format!(
            "scratchpad {} {} {}",
            if self.scratchpad_visible { 1 } else { 0 },
            sp_focus,
            if sp_clients.is_empty() { "-" } else { &sp_clients }
        ));

        let payload = lines.join("\n");
        self.conn.change_property8(
            PropMode::REPLACE,
            self.root,
            self.atoms.hexwm_restart_state,
            self.atoms.utf8_string,
            payload.as_bytes(),
        )?;
        Ok(())
    }

    fn restore_or_adopt_windows(&mut self) -> Result<(), Box<dyn Error>> {
        let tree = self.conn.query_tree(self.root)?.reply()?;
        let alive: HashSet<Window> = tree.children.iter().copied().collect();
        let mut adopted: HashSet<Window> = HashSet::new();

        let state_text = self
            .conn
            .get_property(
                true,
                self.root,
                self.atoms.hexwm_restart_state,
                self.atoms.utf8_string,
                0,
                65536,
            )?
            .reply()
            .ok()
            .filter(|r| !r.value.is_empty())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned());

        if let Some(text) = state_text {
            for ws in &mut self.workspaces {
                ws.home_mon = None;
            }
            for line in text.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                match parts.as_slice() {
                    ["focused_mon", n] => {
                        if let Ok(idx) = n.parse::<usize>() {
                            if idx < self.monitors.len() {
                                self.focused_mon = idx;
                            }
                        }
                    }
                    ["mon", idx_s, ws_s] => {
                        if let (Ok(idx), Ok(ws_idx)) = (idx_s.parse::<usize>(), ws_s.parse::<usize>()) {
                            if idx < self.monitors.len() && ws_idx < NUM_WORKSPACES {
                                self.monitors[idx].current_ws = ws_idx;
                            }
                        }
                    }
                    ["ws", idx_s, layout_s, ratio_s, home_s, foc_s, fs_s, clients_s] => {
                        if let Ok(ws_idx) = idx_s.parse::<usize>() {
                            if ws_idx < NUM_WORKSPACES {
                                let ws = &mut self.workspaces[ws_idx];
                                ws.layout = match *layout_s {
                                    "monocle" => Layout::Monocle,
                                    "floating" => Layout::Floating,
                                    _ => Layout::Tiling,
                                };
                                if let Ok(r) = ratio_s.parse::<f32>() {
                                    ws.master_ratio = r.clamp(0.2, 0.8);
                                }
                                if *home_s != "-" {
                                    if let Ok(hm) = home_s.parse::<usize>() {
                                        if hm < self.monitors.len() {
                                            ws.home_mon = Some(hm);
                                        }
                                    }
                                }
                                let mut restored = Vec::new();
                                if *clients_s != "-" {
                                    for w_s in clients_s.split(',') {
                                        if let Ok(win) = w_s.parse::<Window>() {
                                            if alive.contains(&win) && adopted.insert(win) {
                                                restored.push(win);
                                            }
                                        }
                                    }
                                }
                                ws.clients = restored;
                                if *foc_s != "-" {
                                    if let Ok(w) = foc_s.parse::<Window>() {
                                        if ws.clients.contains(&w) {
                                            ws.focused = Some(w);
                                        }
                                    }
                                }
                                if *fs_s != "-" {
                                    if let Ok(w) = fs_s.parse::<Window>() {
                                        if ws.clients.contains(&w) {
                                            ws.fullscreen = Some(w);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ["floating", wins_s] if *wins_s != "-" => {
                        for w_s in wins_s.split(',') {
                            if let Ok(win) = w_s.parse::<Window>() {
                                if adopted.contains(&win) {
                                    self.floating.insert(win);
                                }
                            }
                        }
                    }
                    ["scratchpad", vis_s, foc_s, wins_s] => {
                        self.scratchpad_visible = *vis_s == "1";
                        if *wins_s != "-" {
                            for w_s in wins_s.split(',') {
                                if let Ok(win) = w_s.parse::<Window>() {
                                    if alive.contains(&win) && adopted.insert(win) {
                                        self.scratchpad.push(win);
                                    }
                                }
                            }
                        }
                        if *foc_s != "-" {
                            if let Ok(w) = foc_s.parse::<Window>() {
                                if self.is_any_scratchpad(w) {
                                    self.scratchpad_focused = Some(w);
                                }
                            }
                        }
                    }
                    _ => {
                        if let Some(rest) = line.strip_prefix("named_sp ") {
                            let mut sp_parts = rest.splitn(3, ' ');
                            if let (Some(vis_s), Some(win_s), Some(name)) =
                                (sp_parts.next(), sp_parts.next(), sp_parts.next())
                            {
                                if let Ok(win) = win_s.parse::<Window>() {
                                    if alive.contains(&win) && adopted.insert(win) {
                                        self.named_scratchpads.insert(
                                            name.to_string(),
                                            NamedScratchpadState {
                                                win: Some(win),
                                                visible: vis_s == "1",
                                                spawning_since: None,
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let enter_attrs = ChangeWindowAttributesAux::new().event_mask(EventMask::ENTER_WINDOW | EventMask::PROPERTY_CHANGE);
            for ws_idx in 0..NUM_WORKSPACES {
                let wins = self.workspaces[ws_idx].clients.clone();
                for win in wins {
                    let _ = self.conn.change_window_attributes(win, &enter_attrs);
                    self.set_window_desktop(win, ws_idx);
                }
            }
            for &win in &self.scratchpad {
                let _ = self.conn.change_window_attributes(win, &enter_attrs);
            }
            let named_wins: Vec<Window> = self
                .named_scratchpads
                .values()
                .filter_map(|s| s.win)
                .collect();
            for win in named_wins {
                let _ = self.conn.change_window_attributes(win, &enter_attrs);
            }
            eprintln!("[hexwm] Restored {} window(s) after restart", adopted.len());
        }

        let enter_attrs = ChangeWindowAttributesAux::new().event_mask(EventMask::ENTER_WINDOW | EventMask::PROPERTY_CHANGE);
        for &win in &tree.children {
            if win == self.wm_check_win || adopted.contains(&win) {
                continue;
            }
            let Ok(attrs) = self.conn.get_window_attributes(win)?.reply() else {
                continue;
            };
            if attrs.override_redirect
                || attrs.map_state != x11rb::protocol::xproto::MapState::VIEWABLE
            {
                continue;
            }
            if self.is_dock(win) {
                self.register_dock(win)?;
            } else {
                let cur_ws = self.current_ws();
                self.workspaces[cur_ws].clients.push(win);
                self.set_window_desktop(win, cur_ws);
                let _ = self.conn.change_window_attributes(win, &enter_attrs);
                if self.should_auto_float(win) {
                    self.floating.insert(win);
                }
                adopted.insert(win);
            }
        }

        if !adopted.is_empty() || !self.docks.is_empty() {
            self.recompute_struts()?;
            self.update_client_list()?;
            self.update_current_desktop()?;
            self.tile_all()?;
            self.raise_docks();
            let cur_ws = self.current_ws();
            let cur_focus = self
                .scratchpad_focused
                .or(self.workspaces[cur_ws].focused)
                .or_else(|| self.workspaces[cur_ws].clients.first().copied());
            self.focus(cur_focus)?;
        }

        Ok(())
    }

    fn run(&mut self) -> Result<bool, Box<dyn Error>> {
        while self.running {
            let event = self.conn.wait_for_event()?;
            match event {
                Event::MapRequest(ev) => self.on_map_request(ev)?,
                Event::MapNotify(ev) => self.on_map_notify(ev)?,
                Event::PropertyNotify(ev) => self.on_property_notify(ev)?,
                Event::ConfigureRequest(ev) => self.on_configure_request(ev)?,
                Event::ClientMessage(ev) => self.on_client_message(ev)?,
                Event::UnmapNotify(ev) => self.on_unmap_notify(ev)?,
                Event::DestroyNotify(ev) => self.remove_client(ev.window)?,
                Event::EnterNotify(ev) => {
                    if self.drag.is_none() && ev.mode == NotifyMode::NORMAL {
                        if let Some(ws_idx) = self.find_client_ws(ev.event) {
                            if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                                if mon_idx != self.focused_mon {
                                    self.focused_mon = mon_idx;
                                    self.update_current_desktop()?;
                                }
                                self.focus(Some(ev.event))?;
                            }
                        } else if self.is_any_visible_scratchpad(ev.event) {
                            self.focus(Some(ev.event))?;
                        }
                    }
                }
                Event::KeyPress(ev) => self.on_key_press(ev)?,
                Event::ButtonPress(ev) => self.on_button_press(ev)?,
                Event::MotionNotify(ev) => self.on_motion_notify(ev)?,
                Event::ButtonRelease(ev) => self.on_button_release(ev)?,
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                    self.reload_monitors()?;
                }
                Event::Error(err) => {
                    eprintln!("X11 error: {:?}", err);
                }
                _ => {}
            }
            self.notify_bar();
            self.conn.flush()?;
        }

        if self.restart_requested {
            if let Err(err) = self.save_restart_state() {
                eprintln!("[hexwm] Failed to save restart state: {}", err);
            }
        }
        if let Ok(mut subs) = self.ipc_subscribers.lock() {
            subs.clear();
        }
        let _ = std::fs::remove_file(&self.ipc_path);
        let _ = self.conn.destroy_window(self.wm_check_win);
        self.conn.flush()?;
        Ok(self.restart_requested)
    }

    fn find_client_ws(&self, win: Window) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|ws| ws.clients.contains(&win))
    }

    fn get_window_class(&self, win: Window) -> (String, String) {
        let reply = self
            .conn
            .get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()
            .and_then(|c| c.reply().ok());
        let Some(r) = reply else {
            return (String::new(), String::new());
        };
        let mut parts = r.value.split(|&b| b == 0);
        let instance = parts
            .next()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        let class = parts
            .next()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        (instance, class)
    }

    fn get_window_title(&self, win: Window) -> String {
        for atom in [self.atoms.net_wm_name, Atom::from(AtomEnum::WM_NAME)] {
            if let Some(r) = self
                .conn
                .get_property(false, win, atom, NONE, 0, 256)
                .ok()
                .and_then(|c| c.reply().ok())
            {
                if !r.value.is_empty() {
                    return String::from_utf8_lossy(&r.value).into_owned();
                }
            }
        }
        String::new()
    }

    fn match_rules(&self, win: Window) -> MatchedRule {
        let mut matched = MatchedRule::default();
        if self.config.rules.is_empty() {
            return matched;
        }

        let (instance, class) = self.get_window_class(win);
        let title = self.get_window_title(win);
        let inst_l = instance.to_lowercase();
        let class_l = class.to_lowercase();
        let title_l = title.to_lowercase();

        for rule in &self.config.rules {
            if rule.class.is_none() && rule.title.is_none() {
                continue;
            }
            if let Some(ref c) = rule.class {
                let needle = c.to_lowercase();
                if !inst_l.contains(&needle) && !class_l.contains(&needle) {
                    continue;
                }
            }
            if let Some(ref t) = rule.title {
                let needle = t.to_lowercase();
                if !title_l.contains(&needle) {
                    continue;
                }
            }
            if rule.floating.is_some() {
                matched.floating = rule.floating;
            }
            if let Some(ws) = rule.workspace {
                if (1..=NUM_WORKSPACES).contains(&ws) {
                    matched.workspace = Some(ws - 1);
                }
            }
            if rule.fullscreen.is_some() {
                matched.fullscreen = rule.fullscreen;
            }
        }
        matched
    }

    fn should_auto_float(&self, win: Window) -> bool {
        let is_transient = self
            .conn
            .get_property(
                false,
                win,
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                0,
                1,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut it| it.next()))
            .is_some();

        if is_transient {
            return true;
        }

        self.conn
            .get_property(
                false,
                win,
                self.atoms.net_wm_window_type,
                AtomEnum::ATOM,
                0,
                16,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| {
                r.value32()
                    .map(|mut atoms| atoms.any(|a| a == self.atoms.net_wm_window_type_dialog))
            })
            .unwrap_or(false)
    }

    fn center_floating_window(&self, mon_idx: usize, win: Window, keep_size: bool, cascade: i32) {
        let (wx, wy, ww, wh) = self.monitors[mon_idx].work_area();
        let gap = self.config.gap;
        let border = self.config.border_width;
        let default_w = (ww * 3 / 5)
            .max(320)
            .min(ww.saturating_sub(2 * gap + 2 * border));
        let default_h = (wh * 3 / 5)
            .max(240)
            .min(wh.saturating_sub(2 * gap + 2 * border));

        let (w, h) = if keep_size {
            match self.conn.get_geometry(win).ok().and_then(|c| c.reply().ok()) {
                Some(g) if g.width > 1 && g.height > 1 => (
                    u32::from(g.width).min(ww.saturating_sub(2 * gap + 2 * border)),
                    u32::from(g.height).min(wh.saturating_sub(2 * gap + 2 * border)),
                ),
                _ => (default_w, default_h),
            }
        } else {
            (default_w, default_h)
        };

        let base_x = wx + (ww.saturating_sub(w + 2 * border) / 2) as i32;
        let base_y = wy + (wh.saturating_sub(h + 2 * border) / 2) as i32;
        let x = (base_x + cascade).max(wx + gap as i32);
        let y = (base_y + cascade).max(wy + gap as i32);

        let aux = ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(w.max(80))
            .height(h.max(60))
            .border_width(border)
            .stack_mode(StackMode::ABOVE);
        let _ = self.conn.configure_window(win, &aux);
    }

    fn on_map_request(&mut self, ev: MapRequestEvent) -> Result<(), Box<dyn Error>> {
        if let Ok(reply) = self.conn.get_window_attributes(ev.window)?.reply() {
            if reply.override_redirect {
                return Ok(());
            }
        }

        if self.is_dock(ev.window) {
            let _ = self.conn.configure_window(
                ev.window,
                &ConfigureWindowAux::new()
                    .border_width(0)
                    .stack_mode(StackMode::ABOVE),
            );
            self.conn.map_window(ev.window)?;
            self.register_dock(ev.window)?;
            return Ok(());
        }

        if self.scratchpad.contains(&ev.window) {
            if !self.scratchpad_visible {
                self.toggle_scratchpad()?;
            }
            self.focus(Some(ev.window))?;
            return Ok(());
        }

        if let Some(sp_name) = self.find_named_scratchpad_by_win(ev.window) {
            let (wf, hf) = self
                .config
                .scratchpads
                .iter()
                .find(|s| s.name == sp_name)
                .map(|s| (s.width, s.height))
                .unwrap_or((0.65, 0.65));
            self.place_named_scratchpad(self.focused_mon, ev.window, wf, hf);
            if let Some(st) = self.named_scratchpads.get_mut(&sp_name) {
                st.visible = true;
            }
            self.conn.map_window(ev.window)?;
            self.focus(Some(ev.window))?;
            return Ok(());
        }

        if let Some(sp_name) = self.match_named_scratchpad(ev.window) {
            let (wf, hf) = self
                .config
                .scratchpads
                .iter()
                .find(|s| s.name == sp_name)
                .map(|s| (s.width, s.height))
                .unwrap_or((0.65, 0.65));
            self.named_scratchpads.insert(
                sp_name.clone(),
                NamedScratchpadState {
                    win: Some(ev.window),
                    visible: true,
                    spawning_since: None,
                },
            );
            let attrs = ChangeWindowAttributesAux::new()
                .event_mask(EventMask::ENTER_WINDOW | EventMask::PROPERTY_CHANGE);
            let _ = self.conn.change_window_attributes(ev.window, &attrs);
            self.set_window_desktop(ev.window, 0xFFFF_FFFF);
            self.place_named_scratchpad(self.focused_mon, ev.window, wf, hf);
            self.update_client_list()?;
            self.conn.map_window(ev.window)?;
            self.focus(Some(ev.window))?;
            eprintln!("[hexwm] Attached 0x{:x} to scratchpad '{}'", ev.window, sp_name);
            return Ok(());
        }

        if let Some(ws_idx) = self.find_client_ws(ev.window) {
            if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                self.conn.map_window(ev.window)?;
                self.tile_monitor(mon_idx)?;
                if mon_idx == self.focused_mon {
                    self.focus(Some(ev.window))?;
                }
            }
            return Ok(());
        }

        let rule = self.match_rules(ev.window);
        let target_ws = rule.workspace.unwrap_or_else(|| self.current_ws());
        let target_mon = self.find_monitor_for_ws(target_ws);

        if let Some(prev_fs) = self.workspaces[target_ws].fullscreen {
            if prev_fs != ev.window {
                self.set_fullscreen(prev_fs, false)?;
            }
        }

        self.workspaces[target_ws].clients.push(ev.window);
        self.set_window_desktop(ev.window, target_ws);

        let attrs = ChangeWindowAttributesAux::new().event_mask(EventMask::ENTER_WINDOW | EventMask::PROPERTY_CHANGE);
        let _ = self.conn.change_window_attributes(ev.window, &attrs);

        let ws_is_floating = self.workspaces[target_ws].layout == Layout::Floating;
        let auto_float = rule
            .floating
            .unwrap_or_else(|| self.should_auto_float(ev.window));
        if auto_float {
            self.floating.insert(ev.window);
        }
        if ws_is_floating || auto_float {
            let idx = self.workspaces[target_ws].clients.len().saturating_sub(1) as i32;
            let mon_for_center = target_mon
                .or(self.workspaces[target_ws].home_mon)
                .filter(|&m| m < self.monitors.len())
                .unwrap_or(self.focused_mon);
            self.center_floating_window(mon_for_center, ev.window, auto_float, (idx % 5) * 28);
        }

        let ewmh_fullscreen = self
            .conn
            .get_property(
                false,
                ev.window,
                self.atoms.net_wm_state,
                AtomEnum::ATOM,
                0,
                32,
            )?
            .reply()
            .ok()
            .and_then(|reply| {
                reply
                    .value32()
                    .map(|mut atoms| atoms.any(|a| a == self.atoms.net_wm_state_fullscreen))
            })
            .unwrap_or(false);
        let wants_fullscreen = rule.fullscreen.unwrap_or(ewmh_fullscreen);

        self.update_client_list()?;

        if let Some(mon_idx) = target_mon {
            self.conn.map_window(ev.window)?;
            if wants_fullscreen {
                self.set_fullscreen(ev.window, true)?;
            } else {
                self.tile_monitor(mon_idx)?;
            }
            if mon_idx == self.focused_mon {
                self.focus(Some(ev.window))?;
            } else {
                self.workspaces[target_ws].focused = Some(ev.window);
            }
        } else {
            self.workspaces[target_ws].focused = Some(ev.window);
            if wants_fullscreen {
                self.set_fullscreen(ev.window, true)?;
            }
        }
        Ok(())
    }

    fn on_map_notify(&mut self, ev: MapNotifyEvent) -> Result<(), Box<dyn Error>> {
        if !self.docks.contains_key(&ev.window)
            && self.find_client_ws(ev.window).is_none()
            && self.is_dock(ev.window)
        {
            self.register_dock(ev.window)?;
        }
        Ok(())
    }

    fn is_focused_win(&self, win: Window) -> bool {
        if let Some(sp) = self.scratchpad_focused {
            sp == win
        } else {
            self.workspaces[self.current_ws()].focused == Some(win)
        }
    }

    fn has_urgency_hint(&self, win: Window) -> bool {
        self.conn
            .get_property(false, win, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, 0, 9)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut it| it.next()))
            .is_some_and(|flags| (flags & (1 << 8)) != 0)
    }

    fn clear_urgency_hint(&self, win: Window) {
        if let Ok(cookie) = self.conn.get_property(
            false,
            win,
            AtomEnum::WM_HINTS,
            AtomEnum::WM_HINTS,
            0,
            9,
        ) {
            if let Ok(reply) = cookie.reply() {
                if let Some(vals) = reply.value32() {
                    let mut data: Vec<u32> = vals.collect();
                    if let Some(flags) = data.first_mut() {
                        if (*flags & (1 << 8)) != 0 {
                            *flags &= !(1 << 8);
                            let _ = self.conn.change_property32(
                                PropMode::REPLACE,
                                win,
                                Atom::from(AtomEnum::WM_HINTS),
                                Atom::from(AtomEnum::WM_HINTS),
                                &data,
                            );
                        }
                    }
                }
            }
        }
    }

    fn set_demands_attention(&self, win: Window, enable: bool) {
        let mut states: Vec<Atom> = self
            .conn
            .get_property(
                false,
                win,
                self.atoms.net_wm_state,
                AtomEnum::ATOM,
                0,
                32,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect()))
            .unwrap_or_default();

        let atom = self.atoms.net_wm_state_demands_attention;
        let has = states.contains(&atom);
        if enable && !has {
            states.push(atom);
        } else if !enable && has {
            states.retain(|&a| a != atom);
        } else {
            return;
        }

        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.net_wm_state,
            Atom::from(AtomEnum::ATOM),
            &states,
        );
    }

    fn set_urgent(&mut self, win: Window, urgent: bool) -> Result<(), Box<dyn Error>> {
        if urgent {
            if self.is_focused_win(win) {
                self.clear_urgency_hint(win);
                self.set_demands_attention(win, false);
                return Ok(());
            }
            let inserted = self.urgent.insert(win);
            self.set_demands_attention(win, true);
            let _ = self.conn.change_window_attributes(
                win,
                &ChangeWindowAttributesAux::new().border_pixel(self.config.urgent_color()),
            );
            if inserted && self.config.smart_borders {
                if let Some(ws_idx) = self.find_client_ws(win) {
                    if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                        self.tile_monitor(mon_idx)?;
                    }
                }
            }
        } else if self.urgent.remove(&win) {
            self.clear_urgency_hint(win);
            self.set_demands_attention(win, false);
            let color = if self.is_focused_win(win) {
                let cur_ws = self.current_ws();
                if self.scratchpad_focused == Some(win) || self.is_floating_on(cur_ws, win) {
                    self.config.float_active_color()
                } else {
                    self.config.active_color()
                }
            } else {
                self.config.inactive_color()
            };
            let _ = self.conn.change_window_attributes(
                win,
                &ChangeWindowAttributesAux::new().border_pixel(color),
            );
            if self.config.smart_borders {
                if let Some(ws_idx) = self.find_client_ws(win) {
                    if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                        self.tile_monitor(mon_idx)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn on_property_notify(&mut self, ev: PropertyNotifyEvent) -> Result<(), Box<dyn Error>> {
        if self.docks.contains_key(&ev.window)
            && (ev.atom == self.atoms.net_wm_strut_partial || ev.atom == self.atoms.net_wm_strut)
        {
            let strut = self.read_strut(ev.window);
            self.docks.insert(ev.window, strut);
            self.recompute_struts()?;
            self.tile_all()?;
        } else if ev.atom == Atom::from(AtomEnum::WM_HINTS)
            && (self.find_client_ws(ev.window).is_some() || self.is_any_scratchpad(ev.window))
        {
            let urgent = self.has_urgency_hint(ev.window);
            self.set_urgent(ev.window, urgent)?;
        }
        Ok(())
    }

    fn on_configure_request(&mut self, ev: ConfigureRequestEvent) -> Result<(), Box<dyn Error>> {
        if let Some(ws_idx) = self.find_client_ws(ev.window) {
            if !self.is_floating_on(ws_idx, ev.window) {
                if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                    self.tile_monitor(mon_idx)?;
                }
                return Ok(());
            }
        }

        let mut aux = ConfigureWindowAux::new();
        let mask = u16::from(ev.value_mask);
        if mask & u16::from(ConfigWindow::X) != 0 {
            aux = aux.x(i32::from(ev.x));
        }
        if mask & u16::from(ConfigWindow::Y) != 0 {
            aux = aux.y(i32::from(ev.y));
        }
        if mask & u16::from(ConfigWindow::WIDTH) != 0 {
            aux = aux.width(u32::from(ev.width));
        }
        if mask & u16::from(ConfigWindow::HEIGHT) != 0 {
            aux = aux.height(u32::from(ev.height));
        }
        if mask & u16::from(ConfigWindow::BORDER_WIDTH) != 0 {
            let is_managed =
                self.find_client_ws(ev.window).is_some() || self.is_any_scratchpad(ev.window);
            let bw = if is_managed {
                self.config.border_width
            } else {
                u32::from(ev.border_width)
            };
            aux = aux.border_width(bw);
        }
        if mask & u16::from(ConfigWindow::SIBLING) != 0 {
            aux = aux.sibling(ev.sibling);
        }
        if mask & u16::from(ConfigWindow::STACK_MODE) != 0 {
            aux = aux.stack_mode(ev.stack_mode);
        }
        self.conn.configure_window(ev.window, &aux)?;
        Ok(())
    }

    fn on_client_message(&mut self, ev: ClientMessageEvent) -> Result<(), Box<dyn Error>> {
        if ev.type_ == self.atoms.hexwm_ipc_wake {
            self.process_ipc()?;
            return Ok(());
        }

        if ev.type_ == self.atoms.net_wm_state {
            let data = ev.data.as_data32();
            let action = data[0];
            let prop1 = data[1];
            let prop2 = data[2];

            if prop1 == self.atoms.net_wm_state_fullscreen
                || prop2 == self.atoms.net_wm_state_fullscreen
            {
                if let Some(ws_idx) = self.find_client_ws(ev.window) {
                    let is_fs = self.workspaces[ws_idx].fullscreen == Some(ev.window);
                    let enable = match action {
                        0 => false,
                        1 => true,
                        2 => !is_fs,
                        _ => return Ok(()),
                    };
                    self.set_fullscreen(ev.window, enable)?;
                }
            }
            if prop1 == self.atoms.net_wm_state_demands_attention
                || prop2 == self.atoms.net_wm_state_demands_attention
            {
                if self.find_client_ws(ev.window).is_some() || self.is_any_scratchpad(ev.window)
                {
                    let is_urg = self.urgent.contains(&ev.window);
                    let enable = match action {
                        0 => false,
                        1 => true,
                        2 => !is_urg,
                        _ => return Ok(()),
                    };
                    self.set_urgent(ev.window, enable)?;
                }
            }
        } else if ev.type_ == self.atoms.net_current_desktop {
            let target = ev.data.as_data32()[0] as usize;
            if target < NUM_WORKSPACES {
                self.switch_workspace(target)?;
            }
        }
        Ok(())
    }

    fn on_unmap_notify(&mut self, ev: UnmapNotifyEvent) -> Result<(), Box<dyn Error>> {
        if ev.from_configure {
            return Ok(());
        }
        if let Some(count) = self.ignore_unmap.get_mut(&ev.window) {
            if *count > 0 {
                *count -= 1;
                if *count == 0 {
                    self.ignore_unmap.remove(&ev.window);
                }
                return Ok(());
            }
        }
        self.remove_client(ev.window)
    }

    fn on_button_press(&mut self, ev: ButtonPressEvent) -> Result<(), Box<dyn Error>> {
        let win = ev.child;
        if win == NONE {
            return Ok(());
        }

        if self.is_any_visible_scratchpad(win) {
            let mode = if ev.detail == u8::from(ButtonIndex::M1) {
                DragMode::Move
            } else if ev.detail == u8::from(ButtonIndex::M3) {
                DragMode::Resize
            } else {
                self.focus(Some(win))?;
                return Ok(());
            };
            self.focus(Some(win))?;
            if let Ok(geom) = self.conn.get_geometry(win)?.reply() {
                self.drag = Some(DragState {
                    win,
                    mode,
                    start_root_x: i32::from(ev.root_x),
                    start_root_y: i32::from(ev.root_y),
                    start_win_x: i32::from(geom.x),
                    start_win_y: i32::from(geom.y),
                    start_win_w: i32::from(geom.width),
                    start_win_h: i32::from(geom.height),
                });
            }
            return Ok(());
        }

        let Some(ws_idx) = self.find_client_ws(win) else {
            return Ok(());
        };
        let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) else {
            return Ok(());
        };

        if mon_idx != self.focused_mon {
            self.focused_mon = mon_idx;
            self.update_current_desktop()?;
        }

        let is_float = self.is_floating_on(ws_idx, win);
        let mode = if ev.detail == u8::from(ButtonIndex::M1) {
            if is_float {
                DragMode::Move
            } else {
                DragMode::TileMove
            }
        } else if ev.detail == u8::from(ButtonIndex::M3) && is_float {
            DragMode::Resize
        } else {
            self.focus(Some(win))?;
            return Ok(());
        };

        if self.workspaces[ws_idx].fullscreen == Some(win) {
            self.set_fullscreen(win, false)?;
        }

        self.focus(Some(win))?;

        if matches!(mode, DragMode::TileMove) {
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            );
        }

        if let Ok(geom) = self.conn.get_geometry(win)?.reply() {
            self.drag = Some(DragState {
                win,
                mode,
                start_root_x: i32::from(ev.root_x),
                start_root_y: i32::from(ev.root_y),
                start_win_x: i32::from(geom.x),
                start_win_y: i32::from(geom.y),
                start_win_w: i32::from(geom.width),
                start_win_h: i32::from(geom.height),
            });
        }
        Ok(())
    }

    fn on_motion_notify(&mut self, ev: MotionNotifyEvent) -> Result<(), Box<dyn Error>> {
        let Some(drag) = &self.drag else {
            return Ok(());
        };

        let dx = i32::from(ev.root_x) - drag.start_root_x;
        let dy = i32::from(ev.root_y) - drag.start_root_y;

        let aux = match drag.mode {
            DragMode::Move | DragMode::TileMove => ConfigureWindowAux::new()
                .x(drag.start_win_x + dx)
                .y(drag.start_win_y + dy),
            DragMode::Resize => ConfigureWindowAux::new()
                .width((drag.start_win_w + dx).max(80) as u32)
                .height((drag.start_win_h + dy).max(60) as u32),
        };

        let _ = self.conn.configure_window(drag.win, &aux);
        Ok(())
    }

    fn monitor_at_point(&self, px: i32, py: i32) -> usize {
        self.monitors
            .iter()
            .position(|m| {
                px >= m.x
                    && px < m.x + m.w as i32
                    && py >= m.y
                    && py < m.y + m.h as i32
            })
            .unwrap_or(self.focused_mon)
    }

    fn reassign_window_to_monitor(
        &mut self,
        win: Window,
        dst_mon: usize,
    ) -> Result<(), Box<dyn Error>> {
        let Some(src_ws) = self.find_client_ws(win) else {
            return Ok(());
        };
        let target_ws = self.monitors[dst_mon].current_ws;
        if src_ws == target_ws {
            return Ok(());
        }

        let src_mon = self.find_monitor_for_ws(src_ws);
        if let Some(pos) = self.workspaces[src_ws]
            .clients
            .iter()
            .position(|&w| w == win)
        {
            let cur = &mut self.workspaces[src_ws];
            cur.clients.remove(pos);
            let was_fs = cur.fullscreen == Some(win);
            if was_fs {
                cur.fullscreen = None;
            }
            if cur.focused == Some(win) {
                cur.focused = if cur.clients.is_empty() {
                    None
                } else {
                    Some(cur.clients[pos.min(cur.clients.len() - 1)])
                };
            }

            let dst = &mut self.workspaces[target_ws];
            dst.home_mon = Some(dst_mon);
            dst.clients.push(win);
            dst.focused = Some(win);
            if was_fs {
                dst.fullscreen = Some(win);
            }
        }

        self.focused_mon = dst_mon;
        self.set_window_desktop(win, target_ws);
        self.update_current_desktop()?;
        self.update_client_list()?;
        if let Some(sm) = src_mon {
            self.tile_monitor(sm)?;
        }
        self.tile_monitor(dst_mon)?;
        self.focus(Some(win))?;
        Ok(())
    }

    fn find_tiled_window_at(
        &self,
        mon_idx: usize,
        px: i32,
        py: i32,
        exclude: Window,
    ) -> Option<Window> {
        let ws = &self.workspaces[self.monitors[mon_idx].current_ws];
        let bw = self.config.border_width as i32;
        for &w in &ws.clients {
            if w == exclude || self.floating.contains(&w) {
                continue;
            }
            if let Some(g) = self.conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) {
                let x = i32::from(g.x);
                let y = i32::from(g.y);
                let rw = i32::from(g.width) + 2 * bw;
                let rh = i32::from(g.height) + 2 * bw;
                if px >= x && px < x + rw && py >= y && py < y + rh {
                    return Some(w);
                }
            }
        }
        None
    }

    fn on_button_release(&mut self, ev: ButtonReleaseEvent) -> Result<(), Box<dyn Error>> {
        let Some(drag) = self.drag.take() else {
            return Ok(());
        };
        let px = i32::from(ev.root_x);
        let py = i32::from(ev.root_y);
        let dst_mon = self.monitor_at_point(px, py);

        match drag.mode {
            DragMode::Move => {
                self.reassign_window_to_monitor(drag.win, dst_mon)?;
            }
            DragMode::TileMove => {
                let Some(src_ws) = self.find_client_ws(drag.win) else {
                    return Ok(());
                };
                let target_ws = self.monitors[dst_mon].current_ws;
                if src_ws != target_ws {
                    self.reassign_window_to_monitor(drag.win, dst_mon)?;
                } else {
                    let moved = (px - drag.start_root_x).abs() > 10
                        || (py - drag.start_root_y).abs() > 10;
                    if moved && self.workspaces[src_ws].layout == Layout::Tiling {
                        if let Some(other) = self.find_tiled_window_at(dst_mon, px, py, drag.win) {
                            let clients = &mut self.workspaces[src_ws].clients;
                            if let (Some(a), Some(b)) = (
                                clients.iter().position(|&w| w == drag.win),
                                clients.iter().position(|&w| w == other),
                            ) {
                                clients.swap(a, b);
                                self.update_client_list()?;
                            }
                        }
                    }
                    self.tile_monitor(dst_mon)?;
                    self.focus(Some(drag.win))?;
                }
                self.raise_docks();
            }
            DragMode::Resize => {}
        }
        Ok(())
    }

    fn on_key_press(&mut self, ev: KeyPressEvent) -> Result<(), Box<dyn Error>> {
        let clean_state =
            u16::from(ev.state) & !(u16::from(KeyButMask::LOCK) | u16::from(KeyButMask::MOD2));

        for bind in &self.custom_binds {
            if ev.detail == bind.keycode && clean_state == u16::from(bind.mods) {
                spawn_shell(&bind.exec);
                return Ok(());
            }
        }

        if let Some(name) = self
            .scratchpad_binds
            .iter()
            .find(|b| ev.detail == b.keycode && clean_state == u16::from(b.mods))
            .map(|b| b.name.clone())
        {
            if let Err(err) = self.toggle_named_scratchpad(&name) {
                eprintln!("[hexwm] Scratchpad '{}' failed: {}", name, err);
            }
            return Ok(());
        }

        let mod_mask = self.config.mod_mask();
        let mod_only = u16::from(mod_mask);
        let mod_shift = u16::from(mod_mask | ModMask::SHIFT);
        let ws_keys = self.keys.ws;

        if clean_state == mod_only {
            if ev.detail == self.keys.enter {
                spawn_shell(&self.config.terminal);
            } else if ev.detail == self.keys.d {
                spawn_shell(&self.config.launcher);
            } else if ev.detail == self.keys.t {
                self.toggle_layout()?;
            } else if ev.detail == self.keys.space {
                self.toggle_floating()?;
            } else if ev.detail == self.keys.q {
                self.close_focused()?;
            } else if ev.detail == self.keys.h {
                self.adjust_master_ratio(-self.config.master_step)?;
            } else if ev.detail == self.keys.l {
                self.adjust_master_ratio(self.config.master_step)?;
            } else if ev.detail == self.keys.j {
                self.cycle_focus(1)?;
            } else if ev.detail == self.keys.k {
                self.cycle_focus(-1)?;
            } else if ev.detail == self.keys.m {
                self.promote_to_master()?;
            } else if ev.detail == self.keys.comma {
                self.focus_monitor(-1)?;
            } else if ev.detail == self.keys.period {
                self.focus_monitor(1)?;
            } else if ev.detail == self.keys.minus {
                self.toggle_scratchpad()?;
            } else if ev.detail == self.keys.f {
                if self.scratchpad_focused.is_none() {
                    let cur_ws = self.current_ws();
                    if let Some(win) = self.workspaces[cur_ws].focused {
                        let enable = self.workspaces[cur_ws].fullscreen != Some(win);
                        self.set_fullscreen(win, enable)?;
                    }
                }
            } else if let Some(ws_idx) = ws_keys.iter().position(|&kc| kc == ev.detail) {
                self.switch_workspace(ws_idx)?;
            }
        } else if clean_state == mod_shift {
            if ev.detail == self.keys.e {
                self.running = false;
            } else if ev.detail == self.keys.r {
                if let Err(err) = self.reload_config() {
                    eprintln!("[hexwm] Reload failed: {}", err);
                }
            } else if ev.detail == self.keys.minus {
                self.move_to_scratchpad()?;
            } else if ev.detail == self.keys.comma {
                self.move_focused_to_monitor(-1)?;
            } else if ev.detail == self.keys.period {
                self.move_focused_to_monitor(1)?;
            } else if let Some(ws_idx) = ws_keys.iter().position(|&kc| kc == ev.detail) {
                self.move_focused_to_workspace(ws_idx)?;
            }
        }
        Ok(())
    }

    fn warp_pointer_to(&self, mon_idx: usize, win: Option<Window>) {
        if let Some(w) = win {
            if let Some(geom) = self.conn.get_geometry(w).ok().and_then(|c| c.reply().ok()) {
                let cx = (i32::from(geom.x) + i32::from(geom.width) / 2) as i16;
                let cy = (i32::from(geom.y) + i32::from(geom.height) / 2) as i16;
                let _ = self.conn.warp_pointer(NONE, self.root, 0, 0, 0, 0, cx, cy);
                return;
            }
        }
        let mon = &self.monitors[mon_idx];
        let cx = (mon.x + (mon.w / 2) as i32) as i16;
        let cy = (mon.y + (mon.h / 2) as i32) as i16;
        let _ = self.conn.warp_pointer(NONE, self.root, 0, 0, 0, 0, cx, cy);
    }

    fn focus_monitor(&mut self, dir: isize) -> Result<(), Box<dyn Error>> {
        if self.monitors.len() < 2 {
            return Ok(());
        }
        let len = self.monitors.len() as isize;
        self.focused_mon = (self.focused_mon as isize + dir).rem_euclid(len) as usize;
        let cur_ws = self.current_ws();
        let next_focus = self.workspaces[cur_ws]
            .focused
            .or_else(|| self.workspaces[cur_ws].clients.first().copied());

        self.update_current_desktop()?;
        self.focus(next_focus)?;
        self.warp_pointer_to(self.focused_mon, next_focus);
        eprintln!(
            "[hexwm] Focused monitor [{}] (workspace {})",
            self.focused_mon,
            cur_ws + 1
        );
        Ok(())
    }

    fn move_focused_to_monitor(&mut self, dir: isize) -> Result<(), Box<dyn Error>> {
        if self.monitors.len() < 2 {
            return Ok(());
        }
        let len = self.monitors.len() as isize;
        let dst_mon = (self.focused_mon as isize + dir).rem_euclid(len) as usize;
        let target_ws = self.monitors[dst_mon].current_ws;
        let moved = self.workspaces[self.current_ws()].focused;
        self.move_focused_to_workspace(target_ws)?;
        if let Some(win) = moved {
            self.focused_mon = dst_mon;
            self.update_current_desktop()?;
            self.focus(Some(win))?;
            self.warp_pointer_to(dst_mon, Some(win));
        }
        Ok(())
    }

    fn set_layout(&mut self, new_layout: Layout) -> Result<(), Box<dyn Error>> {
        let cur_ws = self.current_ws();
        if self.workspaces[cur_ws].layout == new_layout {
            return Ok(());
        }
        self.workspaces[cur_ws].layout = new_layout;

        match new_layout {
            Layout::Floating => {
                let clients = self.workspaces[cur_ws].clients.clone();
                for (i, win) in clients.into_iter().enumerate() {
                    self.center_floating_window(self.focused_mon, win, false, ((i as i32) % 5) * 28);
                }
                eprintln!("[hexwm] Workspace {} -> FLOATING", cur_ws + 1);
            }
            Layout::Tiling => {
                for &win in &self.workspaces[cur_ws].clients {
                    self.floating.remove(&win);
                }
                eprintln!("[hexwm] Workspace {} -> TILING", cur_ws + 1);
            }
            Layout::Monocle => {
                eprintln!("[hexwm] Workspace {} -> MONOCLE", cur_ws + 1);
            }
        }

        self.tile_monitor(self.focused_mon)?;
        let cur_focus = self.workspaces[cur_ws].focused;
        self.focus(cur_focus)?;
        Ok(())
    }

    fn toggle_layout(&mut self) -> Result<(), Box<dyn Error>> {
        let cur_ws = self.current_ws();
        let next = match self.workspaces[cur_ws].layout {
            Layout::Tiling => Layout::Monocle,
            Layout::Monocle => Layout::Floating,
            Layout::Floating => Layout::Tiling,
        };
        self.set_layout(next)
    }

    fn find_named_scratchpad_by_win(&self, win: Window) -> Option<String> {
        self.named_scratchpads
            .iter()
            .find(|(_, st)| st.win == Some(win))
            .map(|(name, _)| name.clone())
    }

    fn is_named_scratchpad_visible(&self, win: Window) -> bool {
        self.named_scratchpads
            .values()
            .any(|st| st.visible && st.win == Some(win))
    }

    fn is_any_scratchpad(&self, win: Window) -> bool {
        self.scratchpad.contains(&win) || self.find_named_scratchpad_by_win(win).is_some()
    }

    fn is_any_visible_scratchpad(&self, win: Window) -> bool {
        (self.scratchpad_visible && self.scratchpad.contains(&win))
            || self.is_named_scratchpad_visible(win)
    }

    fn visible_scratchpad_windows(&self) -> Vec<Window> {
        let mut wins = Vec::new();
        if self.scratchpad_visible {
            wins.extend(self.scratchpad.iter().copied());
        }
        for st in self.named_scratchpads.values() {
            if st.visible {
                if let Some(w) = st.win {
                    wins.push(w);
                }
            }
        }
        wins
    }

    fn match_named_scratchpad(&self, win: Window) -> Option<String> {
        if self.config.scratchpads.is_empty() {
            return None;
        }
        let (instance, class) = self.get_window_class(win);
        let title = self.get_window_title(win);
        let inst_l = instance.to_lowercase();
        let class_l = class.to_lowercase();
        let title_l = title.to_lowercase();

        for sp in &self.config.scratchpads {
            if self
                .named_scratchpads
                .get(&sp.name)
                .is_some_and(|st| st.win.is_some())
            {
                continue;
            }
            if sp.class.is_none() && sp.title.is_none() {
                let recently_spawned = self
                    .named_scratchpads
                    .get(&sp.name)
                    .and_then(|st| st.spawning_since)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(5));
                if recently_spawned {
                    return Some(sp.name.clone());
                }
                continue;
            }
            if let Some(ref c) = sp.class {
                let needle = c.to_lowercase();
                if !inst_l.contains(&needle) && !class_l.contains(&needle) {
                    continue;
                }
            }
            if let Some(ref t) = sp.title {
                let needle = t.to_lowercase();
                if !title_l.contains(&needle) {
                    continue;
                }
            }
            return Some(sp.name.clone());
        }
        None
    }

    fn place_named_scratchpad(
        &self,
        mon_idx: usize,
        win: Window,
        width_frac: f32,
        height_frac: f32,
    ) {
        let (wx, wy, ww, wh) = self.monitors[mon_idx].work_area();
        let gap = self.config.gap;
        let border = self.config.border_width;
        let max_w = ww.saturating_sub(2 * gap + 2 * border).max(80);
        let max_h = wh.saturating_sub(2 * gap + 2 * border).max(60);
        let w = (((ww as f32) * width_frac.clamp(0.15, 0.98)) as u32)
            .clamp(240.min(max_w), max_w);
        let h = (((wh as f32) * height_frac.clamp(0.15, 0.98)) as u32)
            .clamp(180.min(max_h), max_h);
        let x = wx + (ww.saturating_sub(w + 2 * border) / 2) as i32;
        let y = wy + (wh.saturating_sub(h + 2 * border) / 2) as i32;

        let aux = ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(w)
            .height(h)
            .border_width(border)
            .stack_mode(StackMode::ABOVE);
        let _ = self.conn.configure_window(win, &aux);
    }

    fn toggle_named_scratchpad(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        let Some(sp_cfg) = self
            .config
            .scratchpads
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .cloned()
        else {
            return Err(format!("unknown scratchpad '{}'", name).into());
        };

        let existing = self
            .named_scratchpads
            .get(&sp_cfg.name)
            .and_then(|st| st.win.map(|w| (w, st.visible)));

        if let Some((win, visible)) = existing {
            if visible {
                *self.ignore_unmap.entry(win).or_insert(0) += 1;
                let _ = self.conn.unmap_window(win);
                if let Some(st) = self.named_scratchpads.get_mut(&sp_cfg.name) {
                    st.visible = false;
                }
                if self.scratchpad_focused == Some(win) {
                    self.scratchpad_focused = None;
                    let cur_ws = self.current_ws();
                    let next = self
                        .visible_scratchpad_windows()
                        .last()
                        .copied()
                        .or(self.workspaces[cur_ws].focused)
                        .or_else(|| self.workspaces[cur_ws].clients.first().copied());
                    self.focus(next)?;
                }
            } else {
                self.place_named_scratchpad(self.focused_mon, win, sp_cfg.width, sp_cfg.height);
                let _ = self.conn.map_window(win);
                if let Some(st) = self.named_scratchpads.get_mut(&sp_cfg.name) {
                    st.visible = true;
                }
                self.focus(Some(win))?;
            }
            return Ok(());
        }

        let recently_spawned = self
            .named_scratchpads
            .get(&sp_cfg.name)
            .and_then(|st| st.spawning_since)
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        if recently_spawned {
            return Ok(());
        }

        if sp_cfg.cmd.trim().is_empty() {
            return Err(format!("scratchpad '{}' has empty cmd", sp_cfg.name).into());
        }

        self.named_scratchpads.insert(
            sp_cfg.name.clone(),
            NamedScratchpadState {
                win: None,
                visible: false,
                spawning_since: Some(std::time::Instant::now()),
            },
        );
        spawn_shell(&sp_cfg.cmd);
        eprintln!("[hexwm] Spawning scratchpad '{}': {}", sp_cfg.name, sp_cfg.cmd);
        Ok(())
    }

    fn toggle_scratchpad(&mut self) -> Result<(), Box<dyn Error>> {
        if self.scratchpad.is_empty() {
            return Ok(());
        }

        if self.scratchpad_visible {
            for &win in &self.scratchpad {
                *self.ignore_unmap.entry(win).or_insert(0) += 1;
                let _ = self.conn.unmap_window(win);
            }
            self.scratchpad_visible = false;
            self.scratchpad_focused = None;
            let cur_ws = self.current_ws();
            let next = self.workspaces[cur_ws]
                .focused
                .or_else(|| self.workspaces[cur_ws].clients.first().copied());
            self.focus(next)?;
        } else {
            self.scratchpad_visible = true;
            for (i, &win) in self.scratchpad.iter().enumerate() {
                self.center_floating_window(self.focused_mon, win, true, ((i as i32) % 5) * 24);
                let _ = self.conn.map_window(win);
            }
            let target = self.scratchpad.last().copied();
            self.focus(target)?;
        }
        Ok(())
    }

    fn move_to_scratchpad(&mut self) -> Result<(), Box<dyn Error>> {
        if let Some(win) = self.scratchpad_focused {
            self.scratchpad.retain(|&w| w != win);
            if let Some(sp_name) = self.find_named_scratchpad_by_win(win) {
                if let Some(st) = self.named_scratchpads.get_mut(&sp_name) {
                    st.win = None;
                    st.visible = false;
                    st.spawning_since = None;
                }
            }
            self.scratchpad_focused = None;
            if self.scratchpad.is_empty() {
                self.scratchpad_visible = false;
            }
            let cur_ws = self.current_ws();
            self.floating.remove(&win);
            self.workspaces[cur_ws].clients.push(win);
            self.set_window_desktop(win, cur_ws);
            self.update_client_list()?;
            self.tile_monitor(self.focused_mon)?;
            self.focus(Some(win))?;
            eprintln!("[hexwm] Restored 0x{:x} from scratchpad", win);
            return Ok(());
        }

        let cur_ws = self.current_ws();
        let Some(win) = self.workspaces[cur_ws].focused else {
            return Ok(());
        };
        if self.workspaces[cur_ws].fullscreen == Some(win) {
            self.set_fullscreen(win, false)?;
        }
        let Some(pos) = self.workspaces[cur_ws]
            .clients
            .iter()
            .position(|&w| w == win)
        else {
            return Ok(());
        };

        if self.drag.as_ref().is_some_and(|d| d.win == win) {
            self.drag = None;
        }
        self.floating.remove(&win);

        let cur = &mut self.workspaces[cur_ws];
        cur.clients.remove(pos);
        let next_focus = if cur.clients.is_empty() {
            None
        } else {
            Some(cur.clients[pos.min(cur.clients.len() - 1)])
        };

        if self.scratchpad_visible {
            for &sp in &self.scratchpad {
                *self.ignore_unmap.entry(sp).or_insert(0) += 1;
                let _ = self.conn.unmap_window(sp);
            }
            self.scratchpad_visible = false;
        }

        self.center_floating_window(self.focused_mon, win, false, 0);
        *self.ignore_unmap.entry(win).or_insert(0) += 1;
        let _ = self.conn.unmap_window(win);

        self.scratchpad.push(win);
        self.set_window_desktop(win, 0xFFFF_FFFF);
        self.update_client_list()?;
        self.tile_monitor(self.focused_mon)?;
        self.focus(next_focus)?;
        eprintln!(
            "[hexwm] Sent 0x{:x} to scratchpad (total: {})",
            win,
            self.scratchpad.len()
        );
        Ok(())
    }

    fn toggle_floating(&mut self) -> Result<(), Box<dyn Error>> {
        if self.scratchpad_focused.is_some() {
            return Ok(());
        }
        let cur_ws = self.current_ws();
        if self.workspaces[cur_ws].layout == Layout::Floating {
            return self.set_layout(Layout::Tiling);
        }

        let Some(win) = self.workspaces[cur_ws].focused else {
            return Ok(());
        };

        if self.workspaces[cur_ws].fullscreen == Some(win) {
            self.set_fullscreen(win, false)?;
        }

        if self.floating.remove(&win) {
            if let Some(geom) = self.conn.get_geometry(win).ok().and_then(|c| c.reply().ok()) {
                let cx = i32::from(geom.x) + i32::from(geom.width) / 2;
                let cy = i32::from(geom.y) + i32::from(geom.height) / 2;
                let dst_mon = self.monitor_at_point(cx, cy);
                self.reassign_window_to_monitor(win, dst_mon)?;
            }
            self.tile_monitor(self.focused_mon)?;
            self.focus(Some(win))?;
        } else {
            self.floating.insert(win);
            self.center_floating_window(self.focused_mon, win, false, 0);
            self.tile_monitor(self.focused_mon)?;
            self.focus(Some(win))?;
        }
        Ok(())
    }

    fn adjust_master_ratio(&mut self, delta: f32) -> Result<(), Box<dyn Error>> {
        let cur_ws = self.current_ws();
        let ws = &mut self.workspaces[cur_ws];
        if ws.layout != Layout::Tiling {
            return Ok(());
        }
        ws.master_ratio = (ws.master_ratio + delta).clamp(0.2, 0.8);
        self.tile_monitor(self.focused_mon)
    }

    fn switch_workspace(&mut self, target: usize) -> Result<(), Box<dyn Error>> {
        if target >= NUM_WORKSPACES {
            return Ok(());
        }

        if let Some(mon_idx) = self.find_monitor_for_ws(target) {
            if mon_idx == self.focused_mon {
                return Ok(());
            }
            self.drag = None;
            self.focused_mon = mon_idx;
            let next_focus = self.workspaces[target]
                .focused
                .or_else(|| self.workspaces[target].clients.first().copied());
            self.update_current_desktop()?;
            self.focus(next_focus)?;
            self.warp_pointer_to(mon_idx, next_focus);
            return Ok(());
        }

        self.drag = None;
        let target_mon = if !self.workspaces[target].clients.is_empty() {
            self.workspaces[target]
                .home_mon
                .filter(|&m| m < self.monitors.len())
                .unwrap_or(self.focused_mon)
        } else {
            self.focused_mon
        };
        let mon_changed = target_mon != self.focused_mon;
        self.focused_mon = target_mon;
        self.workspaces[target].home_mon = Some(target_mon);

        let old_ws = self.monitors[target_mon].current_ws;

        for &win in &self.workspaces[old_ws].clients {
            *self.ignore_unmap.entry(win).or_insert(0) += 1;
            let _ = self.conn.unmap_window(win);
        }

        self.monitors[target_mon].current_ws = target;

        for &win in &self.workspaces[target].clients {
            let _ = self.conn.map_window(win);
        }

        let next_focus = self.workspaces[target]
            .focused
            .or_else(|| self.workspaces[target].clients.first().copied());

        self.update_current_desktop()?;
        self.update_workarea()?;
        self.tile_monitor(target_mon)?;
        self.focus(next_focus)?;
        if mon_changed {
            self.warp_pointer_to(target_mon, next_focus);
        }
        Ok(())
    }

    fn move_focused_to_workspace(&mut self, target: usize) -> Result<(), Box<dyn Error>> {
        let src_ws = self.current_ws();
        if target >= NUM_WORKSPACES || target == src_ws {
            return Ok(());
        }

        let Some(win) = self.workspaces[src_ws].focused else {
            return Ok(());
        };

        let Some(pos) = self.workspaces[src_ws]
            .clients
            .iter()
            .position(|&w| w == win)
        else {
            return Ok(());
        };

        if self.drag.as_ref().is_some_and(|d| d.win == win) {
            self.drag = None;
        }

        let cur = &mut self.workspaces[src_ws];
        cur.clients.remove(pos);
        let was_fs = cur.fullscreen == Some(win);
        if was_fs {
            cur.fullscreen = None;
        }
        let next_focus = if cur.clients.is_empty() {
            None
        } else {
            Some(cur.clients[pos.min(cur.clients.len() - 1)])
        };

        let dst_mon = self.find_monitor_for_ws(target);
        if dst_mon.is_none() {
            *self.ignore_unmap.entry(win).or_insert(0) += 1;
            let _ = self.conn.unmap_window(win);
        }

        let dst = &mut self.workspaces[target];
        if dst.home_mon.is_none() {
            dst.home_mon = dst_mon.or(Some(self.focused_mon));
        }
        dst.clients.push(win);
        dst.focused = Some(win);
        if was_fs {
            dst.fullscreen = Some(win);
        }

        if let Some(dm) = dst_mon {
            if self.is_floating_on(target, win) {
                self.center_floating_window(dm, win, true, 0);
            }
        }

        self.set_window_desktop(win, target);
        self.update_client_list()?;
        self.tile_monitor(self.focused_mon)?;
        if let Some(dm) = dst_mon {
            self.tile_monitor(dm)?;
        }
        self.focus(next_focus)?;
        Ok(())
    }

    fn set_fullscreen(&mut self, win: Window, enable: bool) -> Result<(), Box<dyn Error>> {
        let Some(ws_idx) = self.find_client_ws(win) else {
            return Ok(());
        };

        if enable {
            if let Some(prev) = self.workspaces[ws_idx].fullscreen {
                if prev != win {
                    let _ = self.conn.change_property32(
                        PropMode::REPLACE,
                        prev,
                        self.atoms.net_wm_state,
                        Atom::from(AtomEnum::ATOM),
                        &[],
                    );
                }
            }
            self.workspaces[ws_idx].fullscreen = Some(win);
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                win,
                self.atoms.net_wm_state,
                Atom::from(AtomEnum::ATOM),
                &[self.atoms.net_wm_state_fullscreen],
            );
        } else if self.workspaces[ws_idx].fullscreen == Some(win) {
            self.workspaces[ws_idx].fullscreen = None;
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                win,
                self.atoms.net_wm_state,
                Atom::from(AtomEnum::ATOM),
                &[],
            );
            self.raise_docks();
        }

        if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
            self.tile_monitor(mon_idx)?;
        }
        Ok(())
    }

    fn remove_client(&mut self, win: Window) -> Result<(), Box<dyn Error>> {
        self.ignore_unmap.remove(&win);

        if self.docks.remove(&win).is_some() {
            eprintln!("[hexwm] Removed dock 0x{:x}", win);
            self.recompute_struts()?;
            self.tile_all()?;
            return Ok(());
        }

        self.floating.remove(&win);
        self.urgent.remove(&win);
        if self.drag.as_ref().is_some_and(|d| d.win == win) {
            self.drag = None;
        }

        if let Some(pos) = self.scratchpad.iter().position(|&w| w == win) {
            self.scratchpad.remove(pos);
            if self.scratchpad.is_empty() {
                self.scratchpad_visible = false;
            }
            self.update_client_list()?;
            if self.scratchpad_focused == Some(win) {
                self.scratchpad_focused = None;
                let cur_ws = self.current_ws();
                let next = if self.scratchpad_visible {
                    self.scratchpad.last().copied()
                } else {
                    None
                }
                .or(self.workspaces[cur_ws].focused)
                .or_else(|| self.workspaces[cur_ws].clients.first().copied());
                self.focus(next)?;
            }
            return Ok(());
        }

        if let Some(sp_name) = self.find_named_scratchpad_by_win(win) {
            if let Some(st) = self.named_scratchpads.get_mut(&sp_name) {
                st.win = None;
                st.visible = false;
                st.spawning_since = None;
            }
            self.update_client_list()?;
            if self.scratchpad_focused == Some(win) {
                self.scratchpad_focused = None;
                let cur_ws = self.current_ws();
                let next = self
                    .visible_scratchpad_windows()
                    .last()
                    .copied()
                    .or(self.workspaces[cur_ws].focused)
                    .or_else(|| self.workspaces[cur_ws].clients.first().copied());
                self.focus(next)?;
            }
            return Ok(());
        }

        let Some(ws_idx) = self.find_client_ws(win) else {
            return Ok(());
        };

        let ws = &mut self.workspaces[ws_idx];
        if let Some(pos) = ws.clients.iter().position(|&w| w == win) {
            ws.clients.remove(pos);
            if ws.fullscreen == Some(win) {
                ws.fullscreen = None;
            }
            let next = if ws.focused == Some(win) {
                if ws.clients.is_empty() {
                    None
                } else {
                    Some(ws.clients[pos.min(ws.clients.len() - 1)])
                }
            } else {
                ws.focused
            };
            ws.focused = next;

            self.update_client_list()?;
            if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                self.tile_monitor(mon_idx)?;
                if mon_idx == self.focused_mon {
                    self.focus(next)?;
                }
            }
        }
        Ok(())
    }

    fn focus(&mut self, target: Option<Window>) -> Result<(), Box<dyn Error>> {
        let cur_ws = self.current_ws();
        let is_sp = target.is_some_and(|w| self.is_any_scratchpad(w));
        if is_sp {
            self.scratchpad_focused = target;
        } else {
            self.scratchpad_focused = None;
            self.workspaces[cur_ws].focused = target;
        }

        if let Some(win) = target {
            if self.urgent.remove(&win) {
                self.clear_urgency_hint(win);
                self.set_demands_attention(win, false);
                if self.config.smart_borders {
                    if let Some(ws_idx) = self.find_client_ws(win) {
                        if let Some(mon_idx) = self.find_monitor_for_ws(ws_idx) {
                            self.tile_monitor(mon_idx)?;
                        }
                    }
                }
            }
        }

        let col_active = self.config.active_color();
        let col_float = self.config.float_active_color();
        let col_inactive = self.config.inactive_color();
        let col_urgent = self.config.urgent_color();

        for mon in &self.monitors {
            let ws = &self.workspaces[mon.current_ws];
            let is_ws_float = ws.layout == Layout::Floating;
            for &win in &ws.clients {
                let color = if Some(win) == target {
                    if is_ws_float || self.floating.contains(&win) {
                        col_float
                    } else {
                        col_active
                    }
                } else if self.urgent.contains(&win) {
                    col_urgent
                } else {
                    col_inactive
                };
                let _ = self.conn.change_window_attributes(
                    win,
                    &ChangeWindowAttributesAux::new().border_pixel(color),
                );
            }
        }

        for win in self.visible_scratchpad_windows() {
            let color = if Some(win) == target {
                col_float
            } else if self.urgent.contains(&win) {
                col_urgent
            } else {
                col_inactive
            };
            let _ = self.conn.change_window_attributes(
                win,
                &ChangeWindowAttributesAux::new().border_pixel(color),
            );
        }

        if let Some(win) = target {
            let is_monocle_tiled = self.workspaces[cur_ws].layout == Layout::Monocle
                && !self.floating.contains(&win)
                && !is_sp;
            if is_monocle_tiled && self.workspaces[cur_ws].fullscreen.is_none() {
                let _ = self
                    .conn
                    .configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
                for &fw in &self.workspaces[cur_ws].clients {
                    if self.floating.contains(&fw) {
                        let _ = self.conn.configure_window(
                            fw,
                            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                        );
                    }
                }
                for sp in self.visible_scratchpad_windows() {
                    let _ = self.conn.configure_window(
                        sp,
                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                    );
                }
            } else if is_sp
                || (self.is_floating_on(cur_ws, win)
                    && self.workspaces[cur_ws].fullscreen.is_none())
            {
                let _ = self
                    .conn
                    .configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
            }
        }

        let focus_win = target.unwrap_or(self.root);
        self.conn
            .set_input_focus(InputFocus::POINTER_ROOT, focus_win, CURRENT_TIME)?;

        let active = target.unwrap_or(0);
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.atoms.net_active_window,
            Atom::from(AtomEnum::WINDOW),
            &[active],
        );
        Ok(())
    }

    fn cycle_focus(&mut self, dir: isize) -> Result<(), Box<dyn Error>> {
        if let Some(sp_win) = self.scratchpad_focused {
            let len = self.scratchpad.len();
            if len < 2 {
                return Ok(());
            }
            let current = self
                .scratchpad
                .iter()
                .position(|&w| w == sp_win)
                .unwrap_or(0);
            let next_idx = (current as isize + dir).rem_euclid(len as isize) as usize;
            let next_win = self.scratchpad[next_idx];
            return self.focus(Some(next_win));
        }

        let cur_ws = self.current_ws();
        let len = self.workspaces[cur_ws].clients.len();
        if len < 2 {
            return Ok(());
        }
        if let Some(fs_win) = self.workspaces[cur_ws].fullscreen {
            self.set_fullscreen(fs_win, false)?;
        }
        let ws = &self.workspaces[cur_ws];
        let current = ws
            .focused
            .and_then(|f| ws.clients.iter().position(|&w| w == f))
            .unwrap_or(0);
        let next_idx = (current as isize + dir).rem_euclid(len as isize) as usize;
        let next_win = ws.clients[next_idx];
        self.focus(Some(next_win))
    }

    fn promote_to_master(&mut self) -> Result<(), Box<dyn Error>> {
        let cur_ws = self.current_ws();
        let ws = &mut self.workspaces[cur_ws];
        if ws.layout != Layout::Tiling {
            return Ok(());
        }
        let Some(win) = ws.focused else {
            return Ok(());
        };
        if self.floating.contains(&win) {
            return Ok(());
        }

        let tiled_indices: Vec<usize> = ws
            .clients
            .iter()
            .enumerate()
            .filter(|(_, w)| !self.floating.contains(w))
            .map(|(idx, _)| idx)
            .collect();

        if tiled_indices.len() < 2 {
            return Ok(());
        }

        let Some(pos) = ws.clients.iter().position(|&w| w == win) else {
            return Ok(());
        };

        if pos == tiled_indices[0] {
            ws.clients.swap(tiled_indices[0], tiled_indices[1]);
        } else {
            ws.clients.swap(tiled_indices[0], pos);
        }

        self.update_client_list()?;
        self.tile_monitor(self.focused_mon)?;
        Ok(())
    }

    fn close_focused(&self) -> Result<(), Box<dyn Error>> {
        let Some(win) = self
            .scratchpad_focused
            .or(self.workspaces[self.current_ws()].focused)
        else {
            return Ok(());
        };

        let supports_delete = self
            .conn
            .get_property(false, win, self.atoms.wm_protocols, AtomEnum::ATOM, 0, 32)?
            .reply()
            .ok()
            .and_then(|reply| {
                reply
                    .value32()
                    .map(|mut atoms| atoms.any(|a| a == self.atoms.wm_delete_window))
            })
            .unwrap_or(false);

        if supports_delete {
            let msg = ClientMessageEvent::new(
                32,
                win,
                self.atoms.wm_protocols,
                [self.atoms.wm_delete_window, CURRENT_TIME, 0, 0, 0],
            );
            self.conn
                .send_event(false, win, EventMask::NO_EVENT, msg)?;
        } else {
            self.conn.kill_client(win)?;
        }
        Ok(())
    }

    fn tile_all(&self) -> Result<(), Box<dyn Error>> {
        for i in 0..self.monitors.len() {
            self.tile_monitor(i)?;
        }
        Ok(())
    }

    fn tile_monitor(&self, mon_idx: usize) -> Result<(), Box<dyn Error>> {
        let mon = &self.monitors[mon_idx];
        let (wx, wy, ww, wh) = mon.work_area();
        let ws = &self.workspaces[mon.current_ws];
        let gap = self.config.gap;
        let border = self.config.border_width;

        match ws.layout {
            Layout::Tiling => {
                let tiled: Vec<Window> = ws
                    .clients
                    .iter()
                    .copied()
                    .filter(|w| !self.floating.contains(w))
                    .collect();

                let n = tiled.len();
                if n == 1 {
                    let b = if self.config.smart_borders && !self.urgent.contains(&tiled[0]) {
                        0
                    } else {
                        border
                    };
                    let g = if self.config.smart_gaps { 0 } else { gap };
                    let w = ww.saturating_sub(2 * g + 2 * b).max(1);
                    let h = wh.saturating_sub(2 * g + 2 * b).max(1);
                    self.place_window(tiled[0], wx + g as i32, wy + g as i32, w, h, b)?;
                } else if n > 1 {
                    let master_area_w = ((ww as f32) * ws.master_ratio) as u32;
                    let master_w = master_area_w
                        .saturating_sub(gap + gap / 2 + 2 * border)
                        .max(1);
                    let master_h = wh.saturating_sub(2 * gap + 2 * border).max(1);
                    self.place_window(
                        tiled[0],
                        wx + gap as i32,
                        wy + gap as i32,
                        master_w,
                        master_h,
                        border,
                    )?;

                    let stack_count = (n - 1) as u32;
                    let stack_x = wx + (master_area_w + gap / 2) as i32;
                    let stack_w = ww
                        .saturating_sub(master_area_w + gap + gap / 2 + 2 * border)
                        .max(1);
                    let usable_h = wh.saturating_sub(gap * (stack_count + 1));
                    let cell_h = usable_h / stack_count;

                    for (i, &win) in tiled[1..].iter().enumerate() {
                        let y = wy + (gap + (i as u32) * (cell_h + gap)) as i32;
                        let h = cell_h.saturating_sub(2 * border).max(1);
                        self.place_window(win, stack_x, y, stack_w, h, border)?;
                    }
                }

                for &win in &ws.clients {
                    if self.floating.contains(&win) {
                        let _ = self.conn.configure_window(
                            win,
                            &ConfigureWindowAux::new()
                                .border_width(border)
                                .stack_mode(StackMode::ABOVE),
                        );
                    }
                }
            }
            Layout::Monocle => {
                let tiled: Vec<Window> = ws
                    .clients
                    .iter()
                    .copied()
                    .filter(|w| !self.floating.contains(w))
                    .collect();

                let g = if self.config.smart_gaps { 0 } else { gap };
                for &win in &tiled {
                    let b = if self.config.smart_borders && !self.urgent.contains(&win) {
                        0
                    } else {
                        border
                    };
                    let w = ww.saturating_sub(2 * g + 2 * b).max(1);
                    let h = wh.saturating_sub(2 * g + 2 * b).max(1);
                    self.place_window(win, wx + g as i32, wy + g as i32, w, h, b)?;
                }

                let top_tiled = ws
                    .focused
                    .filter(|f| tiled.contains(f))
                    .or_else(|| tiled.first().copied());
                if let Some(win) = top_tiled {
                    let _ = self.conn.configure_window(
                        win,
                        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                    );
                }

                for &win in &ws.clients {
                    if self.floating.contains(&win) {
                        let _ = self.conn.configure_window(
                            win,
                            &ConfigureWindowAux::new()
                                .border_width(border)
                                .stack_mode(StackMode::ABOVE),
                        );
                    }
                }
            }
            Layout::Floating => {
                for &win in &ws.clients {
                    let _ = self.conn.configure_window(
                        win,
                        &ConfigureWindowAux::new().border_width(border),
                    );
                }
            }
        }

        for win in self.visible_scratchpad_windows() {
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .border_width(border)
                    .stack_mode(StackMode::ABOVE),
            );
        }

        if let Some(fs_win) = ws.fullscreen {
            if ws.clients.contains(&fs_win) {
                let aux = ConfigureWindowAux::new()
                    .x(mon.x)
                    .y(mon.y)
                    .width(mon.w)
                    .height(mon.h)
                    .border_width(0)
                    .stack_mode(StackMode::ABOVE);
                let _ = self.conn.configure_window(fs_win, &aux);
            }
        }

        Ok(())
    }

    fn place_window(
        &self,
        win: Window,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        border_width: u32,
    ) -> Result<(), Box<dyn Error>> {
        let aux = ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(w)
            .height(h)
            .border_width(border_width);
        let _ = self.conn.configure_window(win, &aux);
        Ok(())
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn parse_window_id(s: &str) -> Option<Window> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u32>().ok()
    }
}

fn ipc_socket_path() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("hexwm.sock");
        }
    }
    PathBuf::from("/tmp/hexwm.sock")
}

fn start_ipc_server(
    path: PathBuf,
    wake_win: Window,
    wake_atom: Atom,
    subscribers: std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>,
) -> Result<Receiver<(String, mpsc::Sender<String>)>, Box<dyn Error>> {
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let (tx, rx) = mpsc::channel::<(String, mpsc::Sender<String>)>();

    std::thread::spawn(move || {
        let wake_conn = RustConnection::connect(None).ok().map(|(c, _)| c);
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            let read_ok = {
                let mut reader = BufReader::new(&stream);
                reader.read_line(&mut line).is_ok()
            };
            if !read_ok {
                continue;
            }
            let cmd = line.trim().to_string();
            if cmd.is_empty() {
                continue;
            }

            let is_subscribe = cmd == "subscribe" || cmd.starts_with("subscribe ");
            let dispatch_cmd = if is_subscribe {
                "__subscribe_snapshot".to_string()
            } else {
                cmd
            };

            let (resp_tx, resp_rx) = mpsc::channel();
            if tx.send((dispatch_cmd, resp_tx)).is_err() {
                break;
            }

            if let Some(ref conn) = wake_conn {
                let msg = ClientMessageEvent::new(32, wake_win, wake_atom, [0; 5]);
                let _ = conn.send_event(false, wake_win, EventMask::NO_EVENT, msg);
                let _ = conn.flush();
            }

            let reply = resp_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_else(|_| "err: timeout".into());

            if writeln!(stream, "{}", reply).is_ok() && is_subscribe {
                let _ = stream.set_read_timeout(None);
                let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                if let Ok(mut subs) = subscribers.lock() {
                    subs.push(stream);
                }
            }
        }
    });

    Ok(rx)
}

fn resolve_custom_binds(conn: &RustConnection, config: &Config) -> Vec<CustomBind> {
    let mut resolved = Vec::new();
    for b in &config.binds {
        if b.exec.trim().is_empty() {
            continue;
        }
        let Some(keysym) = parse_keysym(&b.key) else {
            eprintln!("[hexwm] Unknown key '{}' in config.toml, skipping", b.key);
            continue;
        };
        let Some(keycode) = keysym_to_keycode(conn, keysym) else {
            eprintln!(
                "[hexwm] Key '{}' not found in current keymap, skipping",
                b.key
            );
            continue;
        };
        resolved.push(CustomBind {
            mods: config.parse_mods(&b.mods),
            keycode,
            exec: b.exec.clone(),
        });
    }
    resolved
}

fn resolve_scratchpad_binds(conn: &RustConnection, config: &Config) -> Vec<ScratchpadBind> {
    let mut resolved = Vec::new();
    for sp in &config.scratchpads {
        let Some(ref key_name) = sp.key else {
            continue;
        };
        if sp.name.trim().is_empty() || key_name.trim().is_empty() {
            continue;
        }
        let Some(keysym) = parse_keysym(key_name) else {
            eprintln!(
                "[hexwm] Unknown key '{}' for scratchpad '{}', skipping",
                key_name, sp.name
            );
            continue;
        };
        let Some(keycode) = keysym_to_keycode(conn, keysym) else {
            eprintln!(
                "[hexwm] Key '{}' for scratchpad '{}' not found in keymap, skipping",
                key_name, sp.name
            );
            continue;
        };
        resolved.push(ScratchpadBind {
            mods: config.parse_mods(&sp.mods),
            keycode,
            name: sp.name.clone(),
        });
    }
    resolved
}

fn parse_keysym(name: &str) -> Option<Keysym> {
    let s = name.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u32::from_str_radix(hex, 16).ok();
    }
    if s.len() == 1 {
        let b = s.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(u32::from(b.to_ascii_lowercase()));
        }
    }
    match s.to_lowercase().as_str() {
        "return" | "enter" => Some(0xff0d),
        "space" => Some(0x0020),
        "tab" => Some(0xff09),
        "escape" | "esc" => Some(0xff1b),
        "backspace" => Some(0xff08),
        "delete" | "del" => Some(0xffff),
        "insert" => Some(0xff63),
        "home" => Some(0xff50),
        "end" => Some(0xff57),
        "page_up" | "pageup" | "prior" => Some(0xff55),
        "page_down" | "pagedown" | "next" => Some(0xff56),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        "print" | "printscreen" => Some(0xff61),
        "pause" => Some(0xff13),
        "minus" | "-" => Some(0x002d),
        "equal" | "=" => Some(0x003d),
        "bracketleft" | "[" => Some(0x005b),
        "bracketright" | "]" => Some(0x005d),
        "grave" | "`" => Some(0x0060),
        "semicolon" | ";" => Some(0x003b),
        "apostrophe" | "'" => Some(0x0027),
        "comma" | "," => Some(0x002c),
        "period" | "." => Some(0x002e),
        "slash" | "/" => Some(0x002f),
        "backslash" | "\\" => Some(0x005c),
        "f1" => Some(0xffbe),
        "f2" => Some(0xffbf),
        "f3" => Some(0xffc0),
        "f4" => Some(0xffc1),
        "f5" => Some(0xffc2),
        "f6" => Some(0xffc3),
        "f7" => Some(0xffc4),
        "f8" => Some(0xffc5),
        "f9" => Some(0xffc6),
        "f10" => Some(0xffc7),
        "f11" => Some(0xffc8),
        "f12" => Some(0xffc9),
        "xf86audiolowervolume" => Some(0x1008ff11),
        "xf86audiomute" => Some(0x1008ff12),
        "xf86audioraisevolume" => Some(0x1008ff13),
        "xf86audioplay" => Some(0x1008ff14),
        "xf86audiostop" => Some(0x1008ff15),
        "xf86audioprev" => Some(0x1008ff16),
        "xf86audionext" => Some(0x1008ff17),
        "xf86audiomicmute" => Some(0x1008ffb2),
        "xf86monbrightnessup" => Some(0x1008ff02),
        "xf86monbrightnessdown" => Some(0x1008ff03),
        "xf86calculator" => Some(0x1008ff1d),
        _ => None,
    }
}

fn detect_monitors(
    conn: &RustConnection,
    root: Window,
    fallback_w: u32,
    fallback_h: u32,
) -> Vec<(i32, i32, u32, u32)> {
    let mut rects: Vec<(i32, i32, u32, u32)> = randr::get_monitors(conn, root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|reply| {
            reply
                .monitors
                .into_iter()
                .filter(|m| m.width > 0 && m.height > 0)
                .map(|m| {
                    (
                        i32::from(m.x),
                        i32::from(m.y),
                        u32::from(m.width),
                        u32::from(m.height),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    if rects.is_empty() {
        rects.push((0, 0, fallback_w, fallback_h));
    } else {
        rects.sort_by_key(|&(x, y, _, _)| (x, y));
    }
    rects
}

fn keysym_to_keycode(conn: &RustConnection, keysym: Keysym) -> Option<Keycode> {
    let setup = conn.setup();
    let min = setup.min_keycode;
    let max = setup.max_keycode;
    let count = (max - min).saturating_add(1);

    let reply = conn.get_keyboard_mapping(min, count).ok()?.reply().ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 {
        return None;
    }

    for kc in min..=max {
        let idx = (kc - min) as usize * per;
        if reply.keysyms.get(idx) == Some(&keysym) {
            return Some(kc);
        }
    }
    None
}

fn spawn_shell(cmd: &str) {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return;
    }
    if let Ok(mut child) = Command::new("sh").arg("-c").arg(cmd).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn notify_error(summary: &str, body: &str) {
    if let Ok(mut child) = std::process::Command::new("notify-send")
        .args(["-u", "critical", summary, body])
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let is_restart = std::env::args().any(|arg| arg == "--restart");
    let should_restart = {
        let mut wm = Wm::new(is_restart)?;
        wm.run()?
    };

    if should_restart {
        std::thread::sleep(std::time::Duration::from_millis(30));
        use std::os::unix::process::CommandExt;
        let mut exe = std::env::current_exe()?;
        if let Some(s) = exe.to_str() {
            if let Some(stripped) = s.strip_suffix(" (deleted)") {
                exe = PathBuf::from(stripped);
            }
        }
        eprintln!("[hexwm] Restarting in-place: {}", exe.display());
        let err = std::process::Command::new(&exe).arg("--restart").exec();
        return Err(format!("Failed to exec {}: {}", exe.display(), err).into());
    }

    Ok(())
}
